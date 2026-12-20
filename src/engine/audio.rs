//! Live WASAPI audio capture and mixing service (`AudioCaptureService`).
//! Runs `cpal` loopback (system/game sound) and microphone streams on a dedicated
//! thread, resamples inputs to 48 kHz stereo `s16le` PCM in 20 ms chunks with
//! silence padding for A/V sync, supports live source switching (`System`, `Mic`,
//! `Both`, `None`), and publishes lock-free RMS audio levels.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use serde::{Deserialize, Serialize};

pub const TARGET_SAMPLE_RATE: u32 = 48_000;
pub const TARGET_CHANNELS: usize = 2;
/// 20 ms at 48 kHz stereo = 960 frames = 1920 f32 samples = 3840 s16le bytes.
pub const CHUNK_FRAMES_20MS: usize = 960;
pub const CHUNK_SAMPLES_20MS: usize = CHUNK_FRAMES_20MS * TARGET_CHANNELS;
/// Cap each audio queue at ~0.5 s of stereo 48 kHz audio to bound latency.
const MAX_QUEUE_SAMPLES: usize = (TARGET_SAMPLE_RATE as usize) * TARGET_CHANNELS / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioSource {
    None,
    SystemOnly,
    MicOnly,
    Both,
}

impl AudioSource {
    pub fn includes_system(self) -> bool {
        matches!(self, Self::SystemOnly | Self::Both)
    }

    pub fn includes_mic(self) -> bool {
        matches!(self, Self::MicOnly | Self::Both)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SystemOnly => "System Sound",
            Self::MicOnly => "Microphone",
            Self::Both => "Both",
            Self::None => "None",
        }
    }
}

/// Lock-free RMS audio levels (`0.0..=1.0`) shared with the UI thread.
pub struct AudioLevels {
    system_rms: AtomicU32,
    mic_rms: AtomicU32,
}

impl Default for AudioLevels {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioLevels {
    pub fn new() -> Self {
        Self {
            system_rms: AtomicU32::new(0.0f32.to_bits()),
            mic_rms: AtomicU32::new(0.0f32.to_bits()),
        }
    }

    pub fn set_system(&self, rms: f32) {
        self.system_rms
            .store(rms.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_mic(&self, rms: f32) {
        self.mic_rms
            .store(rms.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn system(&self) -> f32 {
        f32::from_bits(self.system_rms.load(Ordering::Relaxed))
    }

    pub fn mic(&self) -> f32 {
        f32::from_bits(self.mic_rms.load(Ordering::Relaxed))
    }
}

enum AudioCmd {
    SetSource(AudioSource),
    Shutdown,
}

struct SharedAudioState {
    system_queue: Mutex<VecDeque<f32>>,
    mic_queue: Mutex<VecDeque<f32>>,
    levels: AudioLevels,
    last_warning: Mutex<Option<String>>,
    active_source: AtomicU32,
}

impl SharedAudioState {
    fn source(&self) -> AudioSource {
        match self.active_source.load(Ordering::Relaxed) {
            1 => AudioSource::SystemOnly,
            2 => AudioSource::MicOnly,
            3 => AudioSource::Both,
            _ => AudioSource::None,
        }
    }

    fn set_source(&self, source: AudioSource) {
        let code = match source {
            AudioSource::None => 0,
            AudioSource::SystemOnly => 1,
            AudioSource::MicOnly => 2,
            AudioSource::Both => 3,
        };
        self.active_source.store(code, Ordering::Relaxed);
    }

    fn set_warning(&self, msg: Option<String>) {
        if let Ok(mut guard) = self.last_warning.lock() {
            *guard = msg;
        }
    }
}

/// Manages live WASAPI loopback (system sound) and microphone capture streams.
///
/// `cpal::Stream` instances live strictly on the dedicated controller thread because
/// they are `!Send` on Windows.
pub struct AudioCaptureService {
    cmd_tx: mpsc::Sender<AudioCmd>,
    shared: Arc<SharedAudioState>,
    handle: Option<JoinHandle<()>>,
}

impl AudioCaptureService {
    pub fn start(initial_source: AudioSource) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let shared = Arc::new(SharedAudioState {
            system_queue: Mutex::new(VecDeque::with_capacity(MAX_QUEUE_SAMPLES)),
            mic_queue: Mutex::new(VecDeque::with_capacity(MAX_QUEUE_SAMPLES)),
            levels: AudioLevels::new(),
            last_warning: Mutex::new(None),
            active_source: AtomicU32::new(0),
        });
        shared.set_source(initial_source);

        let shared_thread = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("replay-audio-ctrl".into())
            .spawn(move || {
                audio_controller_loop(initial_source, cmd_rx, shared_thread);
            })
            .ok();

        Self {
            cmd_tx,
            shared,
            handle,
        }
    }

    pub fn set_source(&self, source: AudioSource) {
        self.shared.set_source(source);
        let _ = self.cmd_tx.send(AudioCmd::SetSource(source));
    }

    pub fn system_level(&self) -> f32 {
        self.shared.levels.system()
    }

    pub fn mic_level(&self) -> f32 {
        self.shared.levels.mic()
    }

    pub fn take_warning(&self) -> Option<String> {
        self.shared.last_warning.lock().ok()?.take()
    }

    /// Returns a clone of the shared handle for pulling 20 ms mixed PCM chunks on the audio feeder thread.
    pub fn mixer_handle(&self) -> AudioMixerHandle {
        AudioMixerHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Clears queued samples so a new encoding session starts with fresh audio.
    pub fn clear_queues(&self) {
        if let Ok(mut q) = self.shared.system_queue.lock() {
            q.clear();
        }
        if let Ok(mut q) = self.shared.mic_queue.lock() {
            q.clear();
        }
    }
}

impl Drop for AudioCaptureService {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(AudioCmd::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone)]
pub struct AudioMixerHandle {
    shared: Arc<SharedAudioState>,
}

impl AudioMixerHandle {
    /// Pulls 20 ms (960 stereo frames) of mixed `s16le` 48 kHz PCM into `out_pcm`.
    /// Never blocks: missing or disabled streams are automatically padded with silence.
    pub fn pull_20ms_s16le(&self, out_pcm: &mut Vec<u8>) {
        let source = self.shared.source();
        let mut sys = [0.0f32; CHUNK_SAMPLES_20MS];
        let mut mic = [0.0f32; CHUNK_SAMPLES_20MS];

        if source.includes_system() {
            drain_queue(&self.shared.system_queue, &mut sys);
        } else {
            drain_all(&self.shared.system_queue);
        }

        if source.includes_mic() {
            drain_queue(&self.shared.mic_queue, &mut mic);
        } else {
            drain_all(&self.shared.mic_queue);
        }

        let sys_rms = if source.includes_system() {
            compute_rms(&sys)
        } else {
            0.0
        };
        let mic_rms = if source.includes_mic() {
            compute_rms(&mic)
        } else {
            0.0
        };
        self.shared.levels.set_system(sys_rms);
        self.shared.levels.set_mic(mic_rms);

        mix_frames_to_s16le(&sys, &mic, out_pcm);
    }
}

fn drain_queue(queue: &Mutex<VecDeque<f32>>, dst: &mut [f32]) {
    let Ok(mut q) = queue.lock() else {
        return;
    };
    let take = q.len().min(dst.len());
    for slot in dst.iter_mut().take(take) {
        if let Some(sample) = q.pop_front() {
            *slot = sample;
        }
    }
}

fn drain_all(queue: &Mutex<VecDeque<f32>>) {
    if let Ok(mut q) = queue.lock() {
        q.clear();
    }
}

fn audio_controller_loop(
    initial_source: AudioSource,
    cmd_rx: mpsc::Receiver<AudioCmd>,
    shared: Arc<SharedAudioState>,
) {
    let mut sys_stream: Option<Stream> = None;
    let mut mic_stream: Option<Stream> = None;

    apply_source(initial_source, &mut sys_stream, &mut mic_stream, &shared);

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            AudioCmd::SetSource(source) => {
                apply_source(source, &mut sys_stream, &mut mic_stream, &shared);
            }
            AudioCmd::Shutdown => break,
        }
    }

    // Drop streams cleanly on the same thread that created them.
    drop(sys_stream);
    drop(mic_stream);
}

fn apply_source(
    source: AudioSource,
    sys_stream: &mut Option<Stream>,
    mic_stream: &mut Option<Stream>,
    shared: &Arc<SharedAudioState>,
) {
    let mut warnings = Vec::new();

    if source.includes_system() {
        if sys_stream.is_none() {
            match open_system_loopback(Arc::clone(shared)) {
                Ok(stream) => *sys_stream = Some(stream),
                Err(err) => warnings.push(format!("System audio unavailable: {err}")),
            }
        }
    } else {
        *sys_stream = None;
        drain_all(&shared.system_queue);
        shared.levels.set_system(0.0);
    }

    if source.includes_mic() {
        if mic_stream.is_none() {
            match open_microphone(Arc::clone(shared)) {
                Ok(stream) => *mic_stream = Some(stream),
                Err(err) => warnings.push(format!("Microphone unavailable: {err}")),
            }
        }
    } else {
        *mic_stream = None;
        drain_all(&shared.mic_queue);
        shared.levels.set_mic(0.0);
    }

    if warnings.is_empty() {
        shared.set_warning(None);
    } else {
        shared.set_warning(Some(warnings.join(" | ")));
    }
}

fn open_system_loopback(shared: Arc<SharedAudioState>) -> anyhow::Result<Stream> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| anyhow::anyhow!("no default output device found"))?;
    let supported = device.default_output_config()?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate.0;

    let stream = build_capture_stream(
        &device,
        &config,
        sample_format,
        channels,
        sample_rate,
        shared,
        true,
    )?;
    stream.play()?;
    Ok(stream)
}

fn open_microphone(shared: Arc<SharedAudioState>) -> anyhow::Result<Stream> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| anyhow::anyhow!("no default input device found"))?;
    let supported = device.default_input_config()?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate.0;

    let stream = build_capture_stream(
        &device,
        &config,
        sample_format,
        channels,
        sample_rate,
        shared,
        false,
    )?;
    stream.play()?;
    Ok(stream)
}

fn build_capture_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    sample_format: SampleFormat,
    channels: usize,
    sample_rate: u32,
    shared: Arc<SharedAudioState>,
    is_system: bool,
) -> anyhow::Result<Stream> {
    let err_label = if is_system { "system audio" } else { "microphone" };
    let err_fn = move |err| {
        eprintln!("Audio stream error ({err_label}): {err}");
    };

    let push_f32 = {
        let shared = Arc::clone(&shared);
        let mut temp_out = Vec::<f32>::new();
        move |samples: &[f32]| {
            temp_out.clear();
            convert_to_stereo_48k(samples, channels, sample_rate, &mut temp_out);
            if temp_out.is_empty() {
                return;
            }
            let rms = compute_rms(&temp_out);
            if is_system {
                shared.levels.set_system(rms);
            } else {
                shared.levels.set_mic(rms);
            }
            let queue = if is_system {
                &shared.system_queue
            } else {
                &shared.mic_queue
            };
            if let Ok(mut q) = queue.lock() {
                for &s in &temp_out {
                    if q.len() >= MAX_QUEUE_SAMPLES {
                        q.pop_front();
                    }
                    q.push_back(s);
                }
            }
        }
    };

    let stream = match sample_format {
        SampleFormat::F32 => {
            let mut push = push_f32;
            device.build_input_stream(config, move |data: &[f32], _| push(data), err_fn, None)?
        }
        SampleFormat::I16 => {
            let mut push = push_f32;
            let mut buf = Vec::<f32>::new();
            device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    buf.clear();
                    buf.reserve(data.len());
                    for &s in data {
                        buf.push(s as f32 / i16::MAX as f32);
                    }
                    push(&buf);
                },
                err_fn,
                None,
            )?
        }
        SampleFormat::U16 => {
            let mut push = push_f32;
            let mut buf = Vec::<f32>::new();
            device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    buf.clear();
                    buf.reserve(data.len());
                    for &s in data {
                        buf.push((s as f32 - 32768.0) / 32768.0);
                    }
                    push(&buf);
                },
                err_fn,
                None,
            )?
        }
        other => anyhow::bail!("unsupported sample format: {other:?}"),
    };

    Ok(stream)
}

/// Converts interleaved input PCM (`channels`, `sample_rate`) into interleaved stereo 48 kHz `f32`.
pub fn convert_to_stereo_48k(input: &[f32], channels: usize, sample_rate: u32, out: &mut Vec<f32>) {
    if channels == 0 || sample_rate == 0 || input.is_empty() {
        return;
    }
    let in_frames = input.len() / channels;
    if in_frames == 0 {
        return;
    }

    let frame_lr = |idx: usize| -> (f32, f32) {
        let base = idx * channels;
        let l = input[base];
        let r = if channels >= 2 { input[base + 1] } else { l };
        (l, r)
    };

    if sample_rate == TARGET_SAMPLE_RATE {
        out.reserve(in_frames * TARGET_CHANNELS);
        for i in 0..in_frames {
            let (l, r) = frame_lr(i);
            out.push(l);
            out.push(r);
        }
        return;
    }

    let ratio = sample_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let out_frames = ((in_frames as f64) / ratio).round().max(1.0) as usize;
    out.reserve(out_frames * TARGET_CHANNELS);
    for i in 0..out_frames {
        let src_pos = (i as f64 * ratio).min((in_frames - 1) as f64);
        let idx0 = src_pos.floor() as usize;
        let idx1 = (idx0 + 1).min(in_frames - 1);
        let frac = (src_pos - idx0 as f64) as f32;
        let (l0, r0) = frame_lr(idx0);
        let (l1, r1) = frame_lr(idx1);
        out.push(l0 + (l1 - l0) * frac);
        out.push(r0 + (r1 - r0) * frac);
    }
}

/// Mixes two equal-length stereo `f32` buffers with clamping into interleaved `s16le` PCM bytes.
pub fn mix_frames_to_s16le(sys: &[f32], mic: &[f32], out_pcm: &mut Vec<u8>) {
    let n = sys.len().min(mic.len());
    out_pcm.clear();
    out_pcm.reserve(n * 2);
    for i in 0..n {
        let mixed = (sys[i] + mic[i]).clamp(-1.0, 1.0);
        let sample = (mixed * i16::MAX as f32).round() as i16;
        out_pcm.extend_from_slice(&sample.to_le_bytes());
    }
}

/// Computes normalized RMS amplitude (`0.0..=1.0`) for a slice of `f32` samples.
pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt().clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_mono_44k_to_stereo_48k() {
        let mono_44k = vec![0.5f32; 441]; // 10 ms at 44.1 kHz
        let mut out = Vec::new();
        convert_to_stereo_48k(&mono_44k, 1, 44_100, &mut out);
        // Expected ~480 stereo frames = 960 floats.
        assert_eq!(out.len(), 960);
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[1] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn mixes_and_clamps_to_s16le() {
        let sys = [0.8f32, -0.8, 0.25, 0.0];
        let mic = [0.6f32, -0.5, 0.25, 0.0];
        let mut pcm = Vec::new();
        mix_frames_to_s16le(&sys, &mic, &mut pcm);
        assert_eq!(pcm.len(), 8);
        let s0 = i16::from_le_bytes([pcm[0], pcm[1]]);
        let s1 = i16::from_le_bytes([pcm[2], pcm[3]]);
        let s2 = i16::from_le_bytes([pcm[4], pcm[5]]);
        let s3 = i16::from_le_bytes([pcm[6], pcm[7]]);
        assert_eq!(s0, i16::MAX);
        assert_eq!(s1, -i16::MAX);
        assert!((s2 - (i16::MAX / 2)).abs() <= 2);
        assert_eq!(s3, 0);
    }

    #[test]
    fn computes_rms_accurately() {
        assert_eq!(compute_rms(&[]), 0.0);
        assert_eq!(compute_rms(&[0.0, 0.0]), 0.0);
        assert!((compute_rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-5);
    }
}
