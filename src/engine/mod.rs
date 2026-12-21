//! Core recording and Instant Replay orchestration (`RecorderEngine`).
//! Manages a single shared WGC + WASAPI + FFmpeg encoding session that fans out
//! simultaneously to a crash-safe MPEG-TS recording file sink and a GOP-aligned
//! RAM ring buffer, exposes thread-safe snapshots (`EngineSnapshot`) to the UI,
//! and persists user preferences.

pub mod audio;
pub mod encoder;
pub mod hotkeys;
pub mod mpegts;
pub mod remux;
pub mod ring_buffer;
pub mod settings;
pub mod video;

use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use directories::{ProjectDirs, UserDirs};

use audio::{AudioCaptureService, AudioSource};
use encoder::{probe_best_encoder, EncoderConfig, FfmpegPipeline, HardwareEncoder};
use hotkeys::{HotkeyBinding, HotkeyConfig, HotkeySlot};
use mpegts::{has_random_access_indicator, TsDemuxer, TS_PACKET_SIZE, TS_SYNC_BYTE};
use remux::{extract_mp4_thumbnail, remux_ts_bytes_to_mp4, remux_ts_file_to_mp4};
use ring_buffer::ReplayRingBuffer;
use settings::{AppSettings, Language, ThemeMode};
use video::{enumerate_monitors, LatestFrame, MonitorInfo, ScreenCaptureHandle};

pub const MAX_RECENT_CLIPS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    Recording,
    Replay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedClip {
    pub path: PathBuf,
    pub filename: String,
    pub kind: ClipKind,
    pub size_bytes: u64,
    pub saved_at: String,
    pub thumbnail: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipSavedEvent {
    pub kind: ClipKind,
    pub filename: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub hmonitor: Option<isize>,
}

struct ActiveFileSink {
    writer: BufWriter<File>,
    ts_path: PathBuf,
    mp4_path: PathBuf,
    bytes_written: u64,
    waiting_for_keyframe: bool,
    started_at: Instant,
}

struct CaptureSession {
    stop_flag: Arc<AtomicBool>,
    audio_pipe_path: String,
    capture_handle: Option<ScreenCaptureHandle>,
    video_thread: Option<JoinHandle<()>>,
    audio_thread: Option<JoinHandle<()>>,
    demux_thread: Option<JoinHandle<()>>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

impl CaptureSession {
    fn stop(mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        encoder::unblock_pipe(&self.audio_pipe_path);

        // Stop WGC capture first.
        if let Some(cap) = self.capture_handle.take() {
            cap.stop();
        }

        // Video and audio threads see stop_flag and close stdin/pipe so FFmpeg flushes EOF cleanly.
        if let Some(h) = self.video_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.audio_thread.take() {
            let _ = h.join();
        }

        // Wait briefly for FFmpeg to finalize and close stdout, then kill if still lingering.
        let wait_deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let finished = if let Ok(mut guard) = self.child.lock() {
                if let Some(child) = guard.as_mut() {
                    matches!(child.try_wait(), Ok(Some(_)))
                } else {
                    true
                }
            } else {
                true
            };
            if finished || Instant::now() >= wait_deadline {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }

        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }

        if let Some(h) = self.demux_thread.take() {
            let _ = h.join();
        }
    }
}

#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub is_recording: bool,
    pub recording_elapsed_secs: f32,
    pub is_replay_armed: bool,
    pub replay_duration_secs: u64,
    pub replay_buffered_secs: f32,
    pub audio_source: AudioSource,
    pub system_level: f32,
    pub mic_level: f32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub monitors: Arc<[MonitorInfo]>,
    pub monitor_index: usize,
    pub output_dir: Arc<PathBuf>,
    pub theme_mode: ThemeMode,
    pub language: Language,
    pub show_save_banner: bool,
    pub hotkeys: HotkeyConfig,
    pub encoder_label: &'static str,
    pub recent_clips: Arc<[SavedClip]>,
    pub status_message: Arc<str>,
}

fn thumbnail_cache_dir() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("", "", "Fluent Cast") {
        return proj.cache_dir().join("thumbnails");
    }
    std::env::temp_dir().join("fluent-cast-thumbs")
}

fn thumbnail_path_for(mp4_path: &Path, size_bytes: u64, modified: SystemTime) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    mp4_path.to_string_lossy().hash(&mut hasher);
    size_bytes.hash(&mut hasher);
    let secs = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    secs.hash(&mut hasher);
    thumbnail_cache_dir().join(format!("{:016x}.jpg", hasher.finish()))
}

fn ensure_thumbnail_for_file(mp4_path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(mp4_path).ok()?;
    let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let thumb = thumbnail_path_for(mp4_path, meta.len(), modified);
    if thumb.is_file() && std::fs::metadata(&thumb).is_ok_and(|m| m.len() > 0) {
        return Some(thumb);
    }
    extract_mp4_thumbnail(mp4_path, &thumb).ok()?;
    Some(thumb)
}

/// Removes stale `.jpg` thumbnails from `cache_dir`, keeping all active clip
/// thumbnails in `keep` plus up to `max_inactive` newest inactive ones.
fn prune_thumbnail_cache(cache_dir: &Path, keep: &[PathBuf], max_inactive: usize) {
    let keep_names: std::collections::HashSet<String> = keep
        .iter()
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .collect();
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    let mut inactive: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_jpg = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("jpg"));
        if !is_jpg {
            continue;
        }
        let name_lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if keep_names.contains(&name_lower) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        inactive.push((modified, path));
    }
    if inactive.len() <= max_inactive {
        return;
    }
    inactive.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in inactive.into_iter().skip(max_inactive) {
        let _ = std::fs::remove_file(path);
    }
}

/// Scans `Recordings/` and `Replays/` for non-empty `.mp4` files, newest first.
pub(crate) fn scan_recent_clips(output_dir: &Path, limit: usize) -> Vec<SavedClip> {
    let mut found: Vec<(SystemTime, SavedClip)> = Vec::new();
    let today = Local::now().date_naive();

    for (subdir, kind) in [
        ("Recordings", ClipKind::Recording),
        ("Replays", ClipKind::Replay),
    ] {
        let Ok(entries) = std::fs::read_dir(output_dir.join(subdir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_mp4 = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
            if !is_mp4 {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let local_dt = DateTime::<Local>::from(modified);
            let saved_at = if local_dt.date_naive() == today {
                local_dt.format("%H:%M:%S").to_string()
            } else {
                local_dt.format("%m-%d %H:%M").to_string()
            };
            let filename = entry.file_name().to_string_lossy().to_string();
            let thumb_path = thumbnail_path_for(&path, meta.len(), modified);
            let thumbnail = if thumb_path.is_file() {
                Some(thumb_path)
            } else {
                None
            };
            found.push((
                modified,
                SavedClip {
                    path,
                    filename,
                    kind,
                    size_bytes: meta.len(),
                    saved_at,
                    thumbnail,
                },
            ));
        }
    }

    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.truncate(limit);
    found.into_iter().map(|(_, clip)| clip).collect()
}

enum SessionState {
    Stopped,
    Starting {
        generation: u64,
        cancel: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    },
    Running {
        session: CaptureSession,
    },
}

struct SharedEngineData {
    ring_buffer: Mutex<ReplayRingBuffer>,
    file_sink: Mutex<Option<ActiveFileSink>>,
    replay_armed: AtomicBool,
    session_start_failed: AtomicBool,
    recent_clips: Mutex<Arc<[SavedClip]>>,
    saved_events: Mutex<Vec<ClipSavedEvent>>,
    clip_scan_in_flight: AtomicBool,
    status_message: Mutex<Arc<str>>,
    cached_headers: Mutex<Option<Vec<u8>>>,
    revision: AtomicU64,
}

impl SharedEngineData {
    fn set_status(&self, msg: impl Into<String>) {
        if let Ok(mut guard) = self.status_message.lock() {
            *guard = Arc::from(msg.into());
        }
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn replace_clips(&self, clips: Vec<SavedClip>) -> bool {
        let changed = if let Ok(mut guard) = self.recent_clips.lock() {
            if guard.as_ref() == clips.as_slice() {
                false
            } else {
                *guard = Arc::from(clips);
                true
            }
        } else {
            false
        };
        if changed {
            self.revision.fetch_add(1, Ordering::Release);
        }
        changed
    }

    fn push_saved_event(&self, event: ClipSavedEvent) {
        if let Ok(mut guard) = self.saved_events.lock() {
            guard.push(event);
        }
        self.revision.fetch_add(1, Ordering::Release);
    }
}

pub struct RecorderEngine {
    shared: Arc<SharedEngineData>,
    audio: AudioCaptureService,
    session_state: Arc<Mutex<SessionState>>,
    session_gen: u64,
    detected_encoder: Option<HardwareEncoder>,
    monitors: Arc<[MonitorInfo]>,
    saved_monitor_name: Option<String>,
    saved_monitor_index: usize,
    monitor_index: usize,
    active_capture_hmonitor: Option<isize>,
    fps: u32,
    bitrate_mbps: u32,
    replay_duration_secs: u64,
    audio_source: AudioSource,
    theme_mode: ThemeMode,
    language: Language,
    show_save_banner: bool,
    output_dir: Arc<PathBuf>,
    hotkeys: HotkeyConfig,
    is_recording: bool,
    is_replay_armed: bool,
    pending_remux: Vec<JoinHandle<()>>,
    pending_stops: Vec<JoinHandle<()>>,
    shut_down: bool,
}

impl RecorderEngine {
    /// Creates the engine without blocking the UI thread on FFmpeg encoder
    /// probing or monitor enumeration. Call `probe_hardware_blocking()` on a
    /// background executor and pass the result to `apply_hardware_probe()`.
    pub fn new() -> Self {
        let saved = AppSettings::load();
        let output_dir = Arc::new(saved.output_dir.unwrap_or_else(default_output_dir));
        let _ = std::fs::create_dir_all(output_dir.join("Recordings"));
        let _ = std::fs::create_dir_all(output_dir.join("Replays"));
        let initial_clips: Arc<[SavedClip]> =
            Arc::from(scan_recent_clips(&output_dir, MAX_RECENT_CLIPS));

        let audio_source = saved.audio_source;
        let audio = AudioCaptureService::start(audio_source);
        let initial_replay_secs = saved.replay_duration_secs;

        let initial_status: Arc<str> = if saved.language == Language::SimplifiedChinese {
            Arc::from("就绪")
        } else {
            Arc::from("Ready")
        };

        let shared = Arc::new(SharedEngineData {
            ring_buffer: Mutex::new(ReplayRingBuffer::new(Duration::from_secs(
                initial_replay_secs,
            ))),
            file_sink: Mutex::new(None),
            replay_armed: AtomicBool::new(false),
            session_start_failed: AtomicBool::new(false),
            recent_clips: Mutex::new(initial_clips),
            saved_events: Mutex::new(Vec::new()),
            clip_scan_in_flight: AtomicBool::new(false),
            status_message: Mutex::new(initial_status),
            cached_headers: Mutex::new(None),
            revision: AtomicU64::new(0),
        });

        Self {
            shared,
            audio,
            session_state: Arc::new(Mutex::new(SessionState::Stopped)),
            session_gen: 0,
            detected_encoder: saved.cached_encoder,
            monitors: Arc::from([]),
            saved_monitor_name: saved.monitor_name,
            saved_monitor_index: saved.monitor_index,
            monitor_index: 0,
            active_capture_hmonitor: None,
            fps: saved.fps,
            bitrate_mbps: saved.bitrate_mbps,
            replay_duration_secs: initial_replay_secs,
            audio_source,
            theme_mode: saved.theme_mode,
            language: saved.language,
            show_save_banner: saved.show_save_banner,
            output_dir,
            hotkeys: saved.hotkeys,
            is_recording: false,
            is_replay_armed: false,
            pending_remux: Vec::new(),
            pending_stops: Vec::new(),
            shut_down: false,
        }
    }

    pub fn cached_encoder(&self) -> Option<HardwareEncoder> {
        self.detected_encoder
    }

    pub fn probe_hardware_blocking(
        cached_encoder: Option<HardwareEncoder>,
    ) -> (HardwareEncoder, Vec<MonitorInfo>) {
        let monitors = enumerate_monitors();
        let encoder = cached_encoder.unwrap_or_else(probe_best_encoder);
        (encoder, monitors)
    }

    pub fn apply_hardware_probe(&mut self, encoder: HardwareEncoder, monitors: Vec<MonitorInfo>) {
        let monitor_index = self
            .saved_monitor_name
            .as_deref()
            .and_then(|name| monitors.iter().position(|m| m.name == name))
            .or_else(|| {
                if self.saved_monitor_index < monitors.len() {
                    Some(self.saved_monitor_index)
                } else {
                    None
                }
            })
            .or_else(|| monitors.iter().position(|m| m.is_primary))
            .unwrap_or(0);

        let encoder_changed = self.detected_encoder != Some(encoder);
        self.detected_encoder = Some(encoder);
        self.monitors = Arc::from(monitors);
        self.monitor_index = monitor_index;
        if encoder_changed {
            self.save_settings();
        }

        let update_ready = self
            .shared
            .status_message
            .lock()
            .ok()
            .is_some_and(|s| s.starts_with("Ready") || s.starts_with("就绪"));
        if update_ready {
            let msg = if self.language == Language::SimplifiedChinese {
                format!("就绪 • 编码器：{}", encoder.display_label())
            } else {
                format!("Ready • Detected encoder: {}", encoder.display_label())
            };
            self.shared.set_status(msg);
        } else {
            self.shared.revision.fetch_add(1, Ordering::Release);
        }
    }

    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }

    pub fn poll_audio_warning(&self) -> bool {
        if let Some(warning) = self.audio.take_warning() {
            self.shared.set_status(warning);
            true
        } else {
            false
        }
    }

    pub fn is_capturing(&self) -> bool {
        self.is_recording || self.is_replay_armed
    }

    pub fn is_replay_armed(&self) -> bool {
        self.is_replay_armed
    }

    pub fn show_save_banner(&self) -> bool {
        self.show_save_banner
    }

    pub fn take_saved_events(&self) -> Vec<ClipSavedEvent> {
        self.shared
            .saved_events
            .lock()
            .ok()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default()
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        self.poll_audio_warning();

        let recording_elapsed_secs = self
            .shared
            .file_sink
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|sink| sink.started_at.elapsed().as_secs_f32()))
            .unwrap_or(0.0);

        let replay_buffered_secs = self
            .shared
            .ring_buffer
            .lock()
            .ok()
            .map(|rb| {
                if self.is_replay_armed {
                    rb.buffered_duration().as_secs_f32()
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);

        let recent_clips = self
            .shared
            .recent_clips
            .lock()
            .ok()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|| Arc::from([]));

        let status_message = self
            .shared
            .status_message
            .lock()
            .ok()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|| Arc::from(""));

        let encoder_label = match self.detected_encoder {
            Some(enc) => enc.display_label(),
            None if self.language == Language::SimplifiedChinese => "检测中...",
            None => "Detecting...",
        };

        EngineSnapshot {
            is_recording: self.is_recording,
            recording_elapsed_secs,
            is_replay_armed: self.is_replay_armed,
            replay_duration_secs: self.replay_duration_secs,
            replay_buffered_secs,
            audio_source: self.audio_source,
            system_level: self.audio.system_level(),
            mic_level: self.audio.mic_level(),
            fps: self.fps,
            bitrate_mbps: self.bitrate_mbps,
            monitors: Arc::clone(&self.monitors),
            monitor_index: self.monitor_index,
            output_dir: Arc::clone(&self.output_dir),
            theme_mode: self.theme_mode,
            language: self.language,
            show_save_banner: self.show_save_banner,
            hotkeys: self.hotkeys.clone(),
            encoder_label,
            recent_clips,
            status_message,
        }
    }

    pub fn toggle_recording(&mut self) {
        let zh = self.language == Language::SimplifiedChinese;
        if self.is_recording {
            self.stop_recording();
        } else if let Err(err) = self.start_recording() {
            let msg = if zh {
                format!("无法开始录制：{err}")
            } else {
                format!("Failed to start recording: {err}")
            };
            self.shared.set_status(msg);
        }
    }

    pub fn start_recording(&mut self) -> Result<()> {
        if self.is_recording {
            return Ok(());
        }

        let joining_live_stream = self.has_active_or_starting_session();
        let rec_dir = self.output_dir.join("Recordings");
        std::fs::create_dir_all(&rec_dir)?;
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        let ts_path = rec_dir.join(format!("rec_{stamp}.ts.tmp"));
        let mp4_path = rec_dir.join(format!("rec_{stamp}.mp4"));
        let file = File::create(&ts_path)
            .with_context(|| format!("Failed to create {}", ts_path.display()))?;

        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        let mut bytes_written = 0u64;

        // If joining an already-running replay stream, prepend cached PAT/PMT and align on next IDR keyframe.
        if joining_live_stream {
            if let Ok(guard) = self.shared.cached_headers.lock() {
                if let Some(headers) = guard.as_ref() {
                    let _ = writer.write_all(headers);
                    bytes_written += headers.len() as u64;
                }
            }
        }

        if let Ok(mut sink_guard) = self.shared.file_sink.lock() {
            *sink_guard = Some(ActiveFileSink {
                writer,
                ts_path,
                mp4_path,
                bytes_written,
                waiting_for_keyframe: joining_live_stream,
                started_at: Instant::now(),
            });
        }

        if let Err(err) = self.ensure_session_running() {
            if let Ok(mut sink_guard) = self.shared.file_sink.lock() {
                if let Some(sink) = sink_guard.take() {
                    let _ = std::fs::remove_file(&sink.ts_path);
                }
            }
            return Err(err);
        }

        self.is_recording = true;
        let msg = if self.language == Language::SimplifiedChinese {
            "正在录制（MPEG-TS 防崩溃，停止时自动封装为 MP4）"
        } else {
            "Recording started (crash-safe MPEG-TS → MP4 on stop)"
        };
        self.shared.set_status(msg);
        Ok(())
    }

    fn selected_monitor_hmonitor(&self) -> Option<isize> {
        self.monitors
            .get(self.monitor_index)
            .map(|m| m.hmonitor)
            .filter(|&h| h != 0)
    }

    pub fn stop_recording(&mut self) {
        if !self.is_recording {
            return;
        }
        self.is_recording = false;
        let zh = self.language == Language::SimplifiedChinese;
        let captured_hmonitor = self
            .active_capture_hmonitor
            .or_else(|| self.selected_monitor_hmonitor());

        // Flush and detach the active file sink before deciding whether to stop the shared session.
        let sink = self.shared.file_sink.lock().ok().and_then(|mut g| g.take());
        self.maybe_stop_session();

        if let Some(mut sink) = sink {
            let _ = sink.writer.flush();
            drop(sink.writer);

            if sink.bytes_written == 0 {
                let _ = std::fs::remove_file(&sink.ts_path);
                let msg = if zh {
                    "录制已停止（未捕获到数据）"
                } else {
                    "Recording stopped (no data captured)"
                };
                self.shared.set_status(msg);
                return;
            }

            let shared = Arc::clone(&self.shared);
            let output_dir = self.output_dir.clone();
            let ts_path = sink.ts_path;
            let mp4_path = sink.mp4_path;
            shared.set_status(if zh {
                "正在封装录制文件为 MP4..."
            } else {
                "Finalizing recording to MP4..."
            });

            self.pending_remux.retain(|h| !h.is_finished());
            if let Ok(handle) = thread::Builder::new()
                .name("replay-remux-rec".into())
                .spawn(move || {
                    let start = Instant::now();
                    match remux_ts_file_to_mp4(&ts_path, &mp4_path) {
                        Ok(()) => {
                            let elapsed_ms = start.elapsed().as_millis();
                            let size_bytes = std::fs::metadata(&mp4_path)
                                .map(|m| m.len())
                                .unwrap_or(0);
                            let filename = mp4_path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| "recording.mp4".into());
                            let _ = ensure_thumbnail_for_file(&mp4_path);
                            shared.replace_clips(scan_recent_clips(&output_dir, MAX_RECENT_CLIPS));
                            shared.push_saved_event(ClipSavedEvent {
                                kind: ClipKind::Recording,
                                filename: filename.clone(),
                                path: mp4_path.clone(),
                                size_bytes,
                                hmonitor: captured_hmonitor,
                            });
                            let msg = if zh {
                                format!(
                                    "已保存 {filename}（{}，用时 {elapsed_ms} ms）",
                                    format_bytes(size_bytes)
                                )
                            } else {
                                format!(
                                    "Saved {filename} ({}) in {elapsed_ms} ms",
                                    format_bytes(size_bytes)
                                )
                            };
                            shared.set_status(msg);
                        }
                        Err(err) => {
                            let msg = if zh {
                                format!("封装录制文件失败：{err}")
                            } else {
                                format!("Failed to finalize recording: {err}")
                            };
                            shared.set_status(msg);
                        }
                    }
                })
            {
                self.pending_remux.push(handle);
            }
        }
    }

    pub fn toggle_replay(&mut self) {
        let zh = self.language == Language::SimplifiedChinese;
        if self.is_replay_armed {
            self.disarm_replay();
        } else if let Err(err) = self.arm_replay() {
            let msg = if zh {
                format!("无法开启即时回放：{err}")
            } else {
                format!("Failed to enable Instant Replay: {err}")
            };
            self.shared.set_status(msg);
        }
    }

    pub fn arm_replay(&mut self) -> Result<()> {
        if self.is_replay_armed {
            return Ok(());
        }

        if let Ok(mut rb) = self.shared.ring_buffer.lock() {
            rb.clear();
            rb.set_max_duration(Duration::from_secs(self.replay_duration_secs));
        }
        self.shared.replay_armed.store(true, Ordering::SeqCst);

        if let Err(err) = self.ensure_session_running() {
            self.shared.replay_armed.store(false, Ordering::SeqCst);
            return Err(err);
        }

        self.is_replay_armed = true;
        let msg = if self.language == Language::SimplifiedChinese {
            format!("即时回放已开启 • 内存缓存最近 {} 秒", self.replay_duration_secs)
        } else {
            format!(
                "Instant Replay armed • Buffering last {}s in RAM",
                self.replay_duration_secs
            )
        };
        self.shared.set_status(msg);
        Ok(())
    }

    pub fn disarm_replay(&mut self) {
        if !self.is_replay_armed {
            return;
        }
        self.is_replay_armed = false;
        self.shared.replay_armed.store(false, Ordering::SeqCst);
        self.maybe_stop_session();

        if let Ok(mut rb) = self.shared.ring_buffer.lock() {
            rb.clear();
        }
        let msg = if self.language == Language::SimplifiedChinese {
            "即时回放已关闭"
        } else {
            "Instant Replay disabled"
        };
        self.shared.set_status(msg);
    }

    pub fn save_replay(&mut self) {
        let zh = self.language == Language::SimplifiedChinese;
        if !self.is_replay_armed {
            let msg = if zh {
                format!(
                    "即时回放未开启 — 请先按 {} 开启",
                    self.hotkeys.toggle_replay.display_label()
                )
            } else {
                format!(
                    "Instant Replay is disabled — enable it first ({})",
                    self.hotkeys.toggle_replay.display_label()
                )
            };
            self.shared.set_status(msg);
            return;
        }

        let snapshot = self
            .shared
            .ring_buffer
            .lock()
            .ok()
            .and_then(|rb| rb.snapshot());

        let Some(ts_bytes) = snapshot else {
            let msg = if zh {
                "回放缓存仍在建立中 — 请等待 1–2 秒"
            } else {
                "Replay buffer is still filling — wait 1-2 seconds"
            };
            self.shared.set_status(msg);
            return;
        };

        let output_dir = self.output_dir.clone();
        let replay_dir = output_dir.join("Replays");
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        let mp4_path = replay_dir.join(format!("replay_{stamp}.mp4"));
        let shared = Arc::clone(&self.shared);
        let captured_hmonitor = self
            .active_capture_hmonitor
            .or_else(|| self.selected_monitor_hmonitor());
        shared.set_status(if zh {
            "正在保存即时回放..."
        } else {
            "Saving replay snapshot..."
        });

        self.pending_remux.retain(|h| !h.is_finished());
        if let Ok(handle) = thread::Builder::new()
            .name("replay-remux-clip".into())
            .spawn(move || {
                let start = Instant::now();
                match remux_ts_bytes_to_mp4(&ts_bytes, &mp4_path) {
                    Ok(()) => {
                        let elapsed_ms = start.elapsed().as_millis();
                        let size_bytes = std::fs::metadata(&mp4_path)
                            .map(|m| m.len())
                            .unwrap_or(0);
                        let filename = mp4_path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "replay.mp4".into());
                        let _ = ensure_thumbnail_for_file(&mp4_path);
                        shared.replace_clips(scan_recent_clips(&output_dir, MAX_RECENT_CLIPS));
                        shared.push_saved_event(ClipSavedEvent {
                            kind: ClipKind::Replay,
                            filename: filename.clone(),
                            path: mp4_path.clone(),
                            size_bytes,
                            hmonitor: captured_hmonitor,
                        });
                        let msg = if zh {
                            format!(
                                "已保存 {filename}（{}，用时 {elapsed_ms} ms）",
                                format_bytes(size_bytes)
                            )
                        } else {
                            format!(
                                "Saved {filename} ({}) in {elapsed_ms} ms",
                                format_bytes(size_bytes)
                            )
                        };
                        shared.set_status(msg);
                    }
                    Err(err) => {
                        let msg = if zh {
                            format!("保存回放失败：{err}")
                        } else {
                            format!("Failed to save replay: {err}")
                        };
                        shared.set_status(msg);
                    }
                }
            })
        {
            self.pending_remux.push(handle);
        }
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
        self.save_settings();
        let msg = match language {
            Language::English => "Language set to: English",
            Language::SimplifiedChinese => "界面语言已切换为：简体中文",
        };
        self.shared.set_status(msg);
    }

    pub fn set_show_save_banner(&mut self, enabled: bool) {
        self.show_save_banner = enabled;
        self.save_settings();
        let msg = if self.language == Language::SimplifiedChinese {
            if enabled {
                "后台保存提示横幅已开启"
            } else {
                "后台保存提示横幅已关闭"
            }
        } else if enabled {
            "Save notification banner enabled"
        } else {
            "Save notification banner disabled"
        };
        self.shared.set_status(msg);
    }

    pub fn toggle_show_save_banner(&mut self) {
        self.set_show_save_banner(!self.show_save_banner);
    }

    pub fn set_audio_source(&mut self, source: AudioSource) {
        self.audio_source = source;
        self.audio.set_source(source);
        self.save_settings();
        let msg = if self.language == Language::SimplifiedChinese {
            let label = match source {
                AudioSource::SystemOnly => "仅系统声音",
                AudioSource::MicOnly => "仅麦克风",
                AudioSource::Both => "系统声音 + 麦克风",
                AudioSource::None => "无",
            };
            format!("音频源已设为：{label}")
        } else {
            format!("Audio source set to: {}", source.label())
        };
        self.shared.set_status(msg);
    }

    pub fn toggle_system_audio(&mut self) {
        let sys = !self.audio_source.includes_system();
        let mic = self.audio_source.includes_mic();
        let next = match (sys, mic) {
            (true, true) => AudioSource::Both,
            (true, false) => AudioSource::SystemOnly,
            (false, true) => AudioSource::MicOnly,
            (false, false) => AudioSource::None,
        };
        self.set_audio_source(next);
    }

    pub fn toggle_mic_audio(&mut self) {
        let sys = self.audio_source.includes_system();
        let mic = !self.audio_source.includes_mic();
        let next = match (sys, mic) {
            (true, true) => AudioSource::Both,
            (true, false) => AudioSource::SystemOnly,
            (false, true) => AudioSource::MicOnly,
            (false, false) => AudioSource::None,
        };
        self.set_audio_source(next);
    }

    pub fn set_replay_duration(&mut self, secs: u64) {
        self.replay_duration_secs = secs;
        if let Ok(mut rb) = self.shared.ring_buffer.lock() {
            rb.set_max_duration(Duration::from_secs(secs));
        }
        self.save_settings();
        let msg = if self.language == Language::SimplifiedChinese {
            format!("即时回放缓存时长已设为 {secs} 秒")
        } else {
            format!("Instant Replay buffer window set to {secs}s")
        };
        self.shared.set_status(msg);
    }

    pub fn set_fps(&mut self, fps: u32) {
        self.fps = fps;
        self.save_settings();
        let session_active = self.has_active_or_starting_session();
        let msg = if self.language == Language::SimplifiedChinese {
            if session_active {
                format!("帧率已设为 {fps} FPS（下次捕获时生效）")
            } else {
                format!("帧率已设为 {fps} FPS")
            }
        } else if session_active {
            format!("FPS set to {fps} (applies on next capture session)")
        } else {
            format!("FPS set to {fps}")
        };
        self.shared.set_status(msg);
    }

    pub fn set_bitrate(&mut self, mbps: u32) {
        self.bitrate_mbps = mbps;
        self.save_settings();
        let session_active = self.has_active_or_starting_session();
        let msg = if self.language == Language::SimplifiedChinese {
            if session_active {
                format!("码率已设为 {mbps} Mbps（下次捕获时生效）")
            } else {
                format!("码率已设为 {mbps} Mbps")
            }
        } else if session_active {
            format!("Bitrate set to {mbps} Mbps (applies on next capture session)")
        } else {
            format!("Bitrate set to {mbps} Mbps")
        };
        self.shared.set_status(msg);
    }

    pub fn set_monitor_index(&mut self, index: usize) {
        if self.monitors.is_empty() {
            self.monitors = Arc::from(enumerate_monitors());
        }
        if index >= self.monitors.len() {
            return;
        }
        self.monitor_index = index;
        self.saved_monitor_index = index;
        self.saved_monitor_name = Some(self.monitors[index].name.clone());
        self.save_settings();
        let m = &self.monitors[self.monitor_index];
        let session_active = self.has_active_or_starting_session();
        let msg = if self.language == Language::SimplifiedChinese {
            let note = if session_active {
                "（下次捕获时生效）"
            } else {
                ""
            };
            format!("目标显示器：{} ({}x{}){note}", m.name, m.width, m.height)
        } else {
            let note = if session_active {
                " (applies on next capture session)"
            } else {
                ""
            };
            format!(
                "Target monitor: {} ({}x{}){note}",
                m.name, m.width, m.height
            )
        };
        self.shared.set_status(msg);
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.theme_mode = mode;
        self.save_settings();
        let msg = if self.language == Language::SimplifiedChinese {
            let label = match self.theme_mode {
                ThemeMode::System => "跟随系统",
                ThemeMode::Dark => "深色",
                ThemeMode::Light => "浅色",
            };
            format!("主题已切换为：{label}")
        } else {
            format!("Theme set to: {}", self.theme_mode.label())
        };
        self.shared.set_status(msg);
    }

    pub fn set_output_dir(&mut self, dir: PathBuf) {
        let zh = self.language == Language::SimplifiedChinese;
        if let Err(err) = std::fs::create_dir_all(dir.join("Recordings"))
            .and_then(|_| std::fs::create_dir_all(dir.join("Replays")))
        {
            let msg = if zh {
                format!("无法准备保存目录：{err}")
            } else {
                format!("Failed to prepare output folder: {err}")
            };
            self.shared.set_status(msg);
            return;
        }
        self.output_dir = Arc::new(dir);
        self.save_settings();
        self.refresh_recent_clips();
        let msg = if zh {
            format!("保存目录已设为：{}", self.output_dir.display())
        } else {
            format!("Output folder set to: {}", self.output_dir.display())
        };
        self.shared.set_status(msg);
    }

    pub fn refresh_recent_clips(&self) {
        if self
            .shared
            .clip_scan_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let dir = self.output_dir.clone();
        let spawned = thread::Builder::new()
            .name("replay-scan-clips".into())
            .spawn(move || {
                let clips = scan_recent_clips(&dir, MAX_RECENT_CLIPS);
                let mut generated = false;
                let missing: Vec<PathBuf> = clips
                    .iter()
                    .filter(|c| c.thumbnail.is_none())
                    .map(|c| c.path.clone())
                    .collect();
                let mut keep_thumbs: Vec<PathBuf> = clips
                    .iter()
                    .filter_map(|c| c.thumbnail.clone())
                    .collect();
                let mut changed = shared.replace_clips(clips);
                for path in missing {
                    if ensure_thumbnail_for_file(&path).is_some() {
                        generated = true;
                    }
                }
                if generated {
                    let updated = scan_recent_clips(&dir, MAX_RECENT_CLIPS);
                    keep_thumbs = updated
                        .iter()
                        .filter_map(|c| c.thumbnail.clone())
                        .collect();
                    changed |= shared.replace_clips(updated);
                }
                if changed {
                    prune_thumbnail_cache(&thumbnail_cache_dir(), &keep_thumbs, 24);
                }
                shared.clip_scan_in_flight.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.shared
                .clip_scan_in_flight
                .store(false, Ordering::SeqCst);
        }
    }

    pub fn ensure_recent_thumbnails_async(&self) {
        let missing: Vec<PathBuf> = self
            .shared
            .recent_clips
            .lock()
            .ok()
            .map(|clips| {
                clips
                    .iter()
                    .take(MAX_RECENT_CLIPS)
                    .filter(|c| c.thumbnail.is_none())
                    .map(|c| c.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        if missing.is_empty() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let dir = Arc::clone(&self.output_dir);
        let _ = thread::Builder::new()
            .name("replay-thumbs".into())
            .spawn(move || {
                let mut generated = false;
                for path in missing {
                    if ensure_thumbnail_for_file(&path).is_some() {
                        generated = true;
                    }
                }
                if generated {
                    shared.replace_clips(scan_recent_clips(&dir, MAX_RECENT_CLIPS));
                }
            });
    }

    pub fn set_hotkey(
        &mut self,
        slot: HotkeySlot,
        binding: HotkeyBinding,
    ) -> std::result::Result<HotkeyConfig, String> {
        let zh = self.language == Language::SimplifiedChinese;
        let slot_label = |s: HotkeySlot| -> &'static str {
            if zh {
                match s {
                    HotkeySlot::OpenApp => "显示 / 隐藏窗口",
                    HotkeySlot::ToggleReplay => "即时回放",
                    HotkeySlot::ToggleRecording => "开始 / 停止录制",
                    HotkeySlot::SaveReplay => "保存回放",
                }
            } else {
                s.label()
            }
        };
        if let Some(conflict) = self.hotkeys.find_conflict(slot, binding) {
            let msg = if zh {
                format!(
                    "{} 已被「{}」占用",
                    binding.display_label(),
                    slot_label(conflict)
                )
            } else {
                format!(
                    "{} is already bound to {}",
                    binding.display_label(),
                    conflict.label()
                )
            };
            self.shared.set_status(msg.clone());
            return Err(msg);
        }
        self.hotkeys.set(slot, binding);
        self.save_settings();
        let msg = if zh {
            format!("{} 快捷键已设为 {}", slot_label(slot), binding.display_label())
        } else {
            format!(
                "{} hotkey set to {}",
                slot.label(),
                binding.display_label()
            )
        };
        self.shared.set_status(msg);
        Ok(self.hotkeys.clone())
    }

    pub fn reset_hotkeys(&mut self) -> HotkeyConfig {
        self.hotkeys = HotkeyConfig::default();
        self.save_settings();
        let msg = if self.language == Language::SimplifiedChinese {
            "快捷键已恢复默认"
        } else {
            "Hotkeys reset to defaults"
        };
        self.shared.set_status(msg);
        self.hotkeys.clone()
    }

    pub fn set_status_message(&self, msg: impl Into<String>) {
        self.shared.set_status(msg);
    }

    pub fn current_settings(&self) -> AppSettings {
        let monitor_name = self.monitors.get(self.monitor_index).map(|m| m.name.clone());
        AppSettings {
            fps: self.fps,
            bitrate_mbps: self.bitrate_mbps,
            replay_duration_secs: self.replay_duration_secs,
            audio_source: self.audio_source,
            monitor_index: self.monitor_index,
            monitor_name,
            theme_mode: self.theme_mode,
            language: self.language,
            show_save_banner: self.show_save_banner,
            output_dir: Some((*self.output_dir).clone()),
            hotkeys: self.hotkeys.clone(),
            cached_encoder: self.detected_encoder,
        }
    }

    pub fn save_settings(&self) {
        if let Err(err) = self.current_settings().save() {
            self.shared
                .set_status(format!("Failed to save settings: {err}"));
        }
    }

    pub fn poll_session_failure(&mut self) -> bool {
        if !self.shared.session_start_failed.swap(false, Ordering::AcqRel) {
            return false;
        }
        self.is_recording = false;
        self.is_replay_armed = false;
        self.shared.replay_armed.store(false, Ordering::SeqCst);
        if let Ok(mut sink_guard) = self.shared.file_sink.lock() {
            if let Some(sink) = sink_guard.take() {
                let _ = std::fs::remove_file(&sink.ts_path);
            }
        }
        true
    }

    fn has_active_or_starting_session(&self) -> bool {
        self.session_state
            .lock()
            .ok()
            .is_some_and(|guard| !matches!(*guard, SessionState::Stopped))
    }

    /// Stops active capture/replay sessions and returns any in-flight MP4 remux
    /// and session stop/cancel thread handles so callers (`on_app_quit`,
    /// `on_window_should_close`, `Drop`) can await clean finalization before exit.
    pub fn shutdown(&mut self) -> Vec<JoinHandle<()>> {
        if self.shut_down {
            return Vec::new();
        }
        self.shut_down = true;
        self.save_settings();
        if self.is_recording {
            self.stop_recording();
        }
        if self.is_replay_armed {
            self.disarm_replay();
        }
        self.maybe_stop_session();
        let mut handles = std::mem::take(&mut self.pending_remux);
        handles.extend(std::mem::take(&mut self.pending_stops));
        handles
    }

    pub fn shutdown_and_wait(&mut self) {
        for handle in self.shutdown() {
            let _ = handle.join();
        }
    }

    fn ensure_session_running(&mut self) -> Result<()> {
        if self.has_active_or_starting_session() {
            return Ok(());
        }

        let monitor = self
            .monitors
            .get(self.monitor_index)
            .cloned()
            .unwrap_or(MonitorInfo {
                index: 1,
                name: "Primary Display".into(),
                width: 1920,
                height: 1080,
                is_primary: true,
                hmonitor: 0,
            });
        self.active_capture_hmonitor = (monitor.hmonitor != 0).then_some(monitor.hmonitor);

        let width = monitor.width.max(2) & !1;
        let height = monitor.height.max(2) & !1;
        let fps = self.fps.max(15);
        let bitrate_mbps = self.bitrate_mbps;
        let cached_encoder = self.detected_encoder;
        let audio_mixer = self.audio.mixer_handle();
        let shared = Arc::clone(&self.shared);
        let session_state = Arc::clone(&self.session_state);
        let zh = self.language == Language::SimplifiedChinese;

        self.session_gen = self.session_gen.wrapping_add(1);
        let generation = self.session_gen;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        shared.session_start_failed.store(false, Ordering::Release);
        self.audio.clear_queues();

        let handle = thread::Builder::new()
            .name("replay-session-start".into())
            .spawn(move || {
                let reset_state_if_gen = |state: &Arc<Mutex<SessionState>>| {
                    if let Ok(mut guard) = state.lock() {
                        if matches!(
                            &*guard,
                            SessionState::Starting { generation: g, .. } if *g == generation
                        ) {
                            *guard = SessionState::Stopped;
                        }
                    }
                };

                let report_failure = |err: anyhow::Error| {
                    if cancel_bg.load(Ordering::Acquire) {
                        reset_state_if_gen(&session_state);
                        return;
                    }
                    if let Ok(mut sink_guard) = shared.file_sink.lock() {
                        if let Some(sink) = sink_guard.take() {
                            let _ = std::fs::remove_file(&sink.ts_path);
                        }
                    }
                    shared.replay_armed.store(false, Ordering::SeqCst);
                    let msg = if zh {
                        format!("无法启动捕获会话：{err}")
                    } else {
                        format!("Failed to start capture session: {err}")
                    };
                    shared.set_status(msg);
                    shared.session_start_failed.store(true, Ordering::Release);
                    reset_state_if_gen(&session_state);
                };

                let detected_encoder = cached_encoder.unwrap_or_else(probe_best_encoder);
                if cancel_bg.load(Ordering::Acquire) {
                    reset_state_if_gen(&session_state);
                    return;
                }

                // Allocate the full BGRA frame buffer off the UI thread.
                let shared_frame = Arc::new(Mutex::new(LatestFrame::new(width, height)));
                let capture_handle = match ScreenCaptureHandle::start(
                    monitor.index,
                    fps,
                    Arc::clone(&shared_frame),
                ) {
                    Ok(cap) => cap,
                    Err(err) => {
                        report_failure(err);
                        return;
                    }
                };
                if cancel_bg.load(Ordering::Acquire) {
                    capture_handle.stop();
                    reset_state_if_gen(&session_state);
                    return;
                }

                let encoder_cfg = EncoderConfig {
                    width,
                    height,
                    fps,
                    bitrate_mbps,
                    encoder: detected_encoder,
                };
                let mut pipeline = match FfmpegPipeline::start(&encoder_cfg) {
                    Ok(p) => p,
                    Err(err) => {
                        capture_handle.stop();
                        report_failure(err);
                        return;
                    }
                };
                if cancel_bg.load(Ordering::Acquire) {
                    capture_handle.stop();
                    encoder::unblock_pipe(&pipeline.audio_pipe_path);
                    drop(pipeline.video_stdin);
                    drop(pipeline.audio_pipe);
                    let _ = pipeline.child.kill();
                    let _ = pipeline.child.wait();
                    reset_state_if_gen(&session_state);
                    return;
                }

                let stop_flag = Arc::new(AtomicBool::new(false));
                let child_arc = Arc::new(Mutex::new(Some(pipeline.child)));

                // 1. Video feeder thread (constant FPS pacing from latest WGC BGRA frame).
                let mut video_stdin = pipeline.video_stdin;
                let video_stop = Arc::clone(&stop_flag);
                let video_frame_ref = Arc::clone(&shared_frame);
                let video_thread = thread::Builder::new()
                    .name("replay-video-feed".into())
                    .spawn(move || {
                        let frame_interval = Duration::from_nanos(1_000_000_000u64 / u64::from(fps));
                        let target_len = (width * height * 4) as usize;
                        let mut local_bgra = vec![0u8; target_len];
                        let mut next_tick = Instant::now();

                        while !video_stop.load(Ordering::Relaxed) {
                            if let Ok(guard) = video_frame_ref.lock() {
                                if guard.width == width
                                    && guard.height == height
                                    && guard.bgra.len() == target_len
                                {
                                    local_bgra.copy_from_slice(&guard.bgra);
                                }
                            }

                            if video_stdin.write_all(&local_bgra).is_err() {
                                break;
                            }

                            next_tick += frame_interval;
                            let now = Instant::now();
                            if next_tick > now {
                                thread::sleep(next_tick - now);
                            } else if now.saturating_duration_since(next_tick) > frame_interval * 4 {
                                next_tick = now;
                            }
                        }
                        drop(video_stdin);
                    })
                    .ok();

                // 2. Audio feeder thread (20 ms paced stereo s16le over Windows Named Pipe).
                let audio_pipe = pipeline.audio_pipe;
                let audio_pipe_path = pipeline.audio_pipe_path;
                let audio_stop = Arc::clone(&stop_flag);
                let audio_thread = thread::Builder::new()
                    .name("replay-audio-feed".into())
                    .spawn(move || {
                        let Ok(mut pipe_file) = audio_pipe.wait_for_client() else {
                            return;
                        };
                        if audio_stop.load(Ordering::Relaxed) {
                            return;
                        }

                        let chunk_interval = Duration::from_millis(20);
                        let mut pcm = Vec::with_capacity(audio::CHUNK_SAMPLES_20MS * 2);
                        let mut next_tick = Instant::now();

                        while !audio_stop.load(Ordering::Relaxed) {
                            audio_mixer.pull_20ms_s16le(&mut pcm);
                            if pipe_file.write_all(&pcm).is_err() {
                                break;
                            }
                            next_tick += chunk_interval;
                            let now = Instant::now();
                            if next_tick > now {
                                thread::sleep(next_tick - now);
                            } else if now.saturating_duration_since(next_tick) > chunk_interval * 5 {
                                next_tick = now;
                            }
                        }
                        drop(pipe_file);
                    })
                    .ok();

                // 3. MPEG-TS stdout fan-out thread → FileWriterSink + ReplayRingBuffer.
                let mut ts_stdout = pipeline.ts_stdout;
                let demux_shared = Arc::clone(&shared);
                let demux_stop = Arc::clone(&stop_flag);
                let last_stderr = pipeline.last_stderr;
                let demux_thread = thread::Builder::new()
                    .name("replay-ts-fanout".into())
                    .spawn(move || {
                        let mut demux = TsDemuxer::new();
                        let mut read_buf = vec![0u8; 64 * 1024];
                        let mut write_leftover = Vec::<u8>::with_capacity(TS_PACKET_SIZE * 4);
                        let mut total_read = 0u64;

                        loop {
                            match ts_stdout.read(&mut read_buf) {
                                Ok(0) => break,
                                Ok(n) => {
                                    total_read += n as u64;
                                    let chunk = &read_buf[..n];

                                    // Update TS demuxer & ring buffer.
                                    let gops = demux.push(chunk);
                                    if let Some(headers) = demux.headers() {
                                        if let Ok(mut hdr) = demux_shared.cached_headers.lock() {
                                            *hdr = Some(headers);
                                        }
                                    }

                                    if demux_shared.replay_armed.load(Ordering::Relaxed) {
                                        if let Ok(mut rb) = demux_shared.ring_buffer.lock() {
                                            rb.set_headers(demux.pat, demux.pmt);
                                            for seg in gops {
                                                rb.push_segment(seg);
                                            }
                                        }
                                    } else if !gops.is_empty() {
                                        // Discard GOPs cleanly while replay isn't armed.
                                    }

                                    // Fan-out to active Regular Recording sink (aligned on TS packets).
                                    write_leftover.extend_from_slice(chunk);
                                    let mut off = 0usize;
                                    let video_pid = demux.video_pid;
                                    if let Ok(mut sink_guard) = demux_shared.file_sink.lock() {
                                        if let Some(sink) = sink_guard.as_mut() {
                                            while write_leftover.len().saturating_sub(off)
                                                >= TS_PACKET_SIZE
                                            {
                                                if write_leftover[off] != TS_SYNC_BYTE {
                                                    off += 1;
                                                    continue;
                                                }
                                                let pkt: &[u8; TS_PACKET_SIZE] = write_leftover
                                                    [off..off + TS_PACKET_SIZE]
                                                    .try_into()
                                                    .expect("slice len checked");
                                                off += TS_PACKET_SIZE;

                                                if sink.waiting_for_keyframe {
                                                    let pid = (((pkt[1] & 0x1F) as u16) << 8)
                                                        | (pkt[2] as u16);
                                                    if pid == video_pid
                                                        && has_random_access_indicator(pkt)
                                                    {
                                                        sink.waiting_for_keyframe = false;
                                                    } else {
                                                        continue;
                                                    }
                                                }

                                                if sink.writer.write_all(pkt).is_ok() {
                                                    sink.bytes_written += TS_PACKET_SIZE as u64;
                                                }
                                            }
                                        } else {
                                            // No active file sink; drop buffered slice immediately.
                                            off = write_leftover.len();
                                        }
                                    }
                                    if off > 0 {
                                        write_leftover.drain(0..off);
                                    }
                                }
                                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
                                    continue
                                }
                                Err(_) => break,
                            }
                        }

                        if let Some(last) = demux.flush() {
                            if demux_shared.replay_armed.load(Ordering::Relaxed) {
                                if let Ok(mut rb) = demux_shared.ring_buffer.lock() {
                                    rb.push_segment(last);
                                }
                            }
                        }

                        if total_read == 0 && !demux_stop.load(Ordering::Relaxed) {
                            let err_msg = last_stderr
                                .lock()
                                .ok()
                                .and_then(|g| g.clone())
                                .unwrap_or_else(|| "FFmpeg exited with no output".into());
                            demux_shared.set_status(format!("Encoder error: {err_msg}"));
                        }
                    })
                    .ok();

                let session = CaptureSession {
                    stop_flag,
                    audio_pipe_path,
                    capture_handle: Some(capture_handle),
                    video_thread,
                    audio_thread,
                    demux_thread,
                    child: child_arc,
                };

                let installed = if let Ok(mut guard) = session_state.lock() {
                    let matches_active = matches!(
                        &*guard,
                        SessionState::Starting { generation: g, .. } if *g == generation
                    );
                    if matches_active && !cancel_bg.load(Ordering::Acquire) {
                        *guard = SessionState::Running { session };
                        return;
                    }
                    false
                } else {
                    false
                };

                if !installed {
                    session.stop();
                }
            })
            .context("Failed to spawn capture startup thread")?;

        if let Ok(mut guard) = self.session_state.lock() {
            *guard = SessionState::Starting {
                generation,
                cancel,
                handle: Some(handle),
            };
        }

        Ok(())
    }

    fn maybe_stop_session(&mut self) {
        if !self.is_recording && !self.is_replay_armed {
            self.active_capture_hmonitor = None;
            self.pending_stops.retain(|h| !h.is_finished());
            let prev = self
                .session_state
                .lock()
                .ok()
                .map(|mut guard| std::mem::replace(&mut *guard, SessionState::Stopped))
                .unwrap_or(SessionState::Stopped);

            match prev {
                SessionState::Stopped => {}
                SessionState::Starting {
                    cancel, handle, ..
                } => {
                    cancel.store(true, Ordering::SeqCst);
                    if let Some(h) = handle {
                        self.pending_stops.push(h);
                    }
                }
                SessionState::Running { session, .. } => {
                    if let Ok(h) = thread::Builder::new()
                        .name("replay-session-stop".into())
                        .spawn(move || session.stop())
                    {
                        self.pending_stops.push(h);
                    }
                }
            }
            if let Ok(mut hdr) = self.shared.cached_headers.lock() {
                *hdr = None;
            }
        }
    }
}

impl Drop for RecorderEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn default_output_dir() -> PathBuf {
    if let Some(user_dirs) = UserDirs::new() {
        if let Some(videos) = user_dirs.video_dir() {
            return videos.join("Fluent Cast");
        }
        return user_dirs.home_dir().join("Videos").join("Fluent Cast");
    }
    PathBuf::from("FluentCastOutput")
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_duration(secs: f32) -> String {
    let total = secs.max(0.0) as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn test_full_encode_ringbuffer_and_recording_pipeline() {
        let width = 320u32;
        let height = 180u32;
        let fps = 30u32;
        let total_frames = 75u32; // 2.5 seconds
        let encoder = probe_best_encoder();

        let pipeline = FfmpegPipeline::start(&EncoderConfig {
            width,
            height,
            fps,
            bitrate_mbps: 4,
            encoder,
        })
        .expect("FfmpegPipeline should start");

        let temp_dir = std::env::temp_dir().join(format!(
            "fluent_cast_e2e_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).expect("create temp dir");
        let rec_ts_path = temp_dir.join("rec.ts");
        let rec_mp4_path = temp_dir.join("rec.mp4");
        let replay_mp4_path = temp_dir.join("replay.mp4");

        // Feed synthetic animated BGRA video frames.
        let mut video_stdin = pipeline.video_stdin;
        let video_thread = thread::spawn(move || {
            let mut frame = vec![0u8; (width * height * 4) as usize];
            for f in 0..total_frames {
                let r = ((f * 7) % 255) as u8;
                let g = ((f * 13) % 255) as u8;
                let b = ((f * 17) % 255) as u8;
                for px in frame.chunks_exact_mut(4) {
                    px[0] = b;
                    px[1] = g;
                    px[2] = r;
                    px[3] = 255;
                }
                if video_stdin.write_all(&frame).is_err() {
                    break;
                }
            }
            drop(video_stdin);
        });

        // Feed 2.5s of 440 Hz stereo s16le PCM over Windows Named Pipe.
        let audio_pipe = pipeline.audio_pipe;
        let audio_pipe_path = pipeline.audio_pipe_path;
        let audio_thread = thread::spawn(move || {
            let Ok(mut pipe_file) = audio_pipe.wait_for_client() else {
                return;
            };
            let total_samples = (48_000.0 * 2.5) as usize;
            let mut pcm = Vec::with_capacity(total_samples * 4);
            for i in 0..total_samples {
                let t = i as f64 / 48_000.0;
                let sample = ((t * 440.0 * std::f64::consts::TAU).sin() * 0.4 * i16::MAX as f64)
                    as i16;
                pcm.extend_from_slice(&sample.to_le_bytes());
                pcm.extend_from_slice(&sample.to_le_bytes());
            }
            let _ = pipe_file.write_all(&pcm);
            drop(pipe_file);
        });

        // Fan-out MPEG-TS into BOTH a recording .ts file and a ReplayRingBuffer.
        let mut ts_stdout = pipeline.ts_stdout;
        let last_stderr = Arc::clone(&pipeline.last_stderr);
        let mut rec_file = File::create(&rec_ts_path).expect("create rec.ts");
        let mut demux = TsDemuxer::new();
        let mut ring = ReplayRingBuffer::new(Duration::from_secs(10));
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match ts_stdout.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = &buf[..n];
                    rec_file.write_all(chunk).expect("write rec.ts");
                    let gops = demux.push(chunk);
                    ring.set_headers(demux.pat, demux.pmt);
                    for seg in gops {
                        ring.push_segment(seg);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => panic!("stdout read error: {e}"),
            }
        }
        if let Some(last) = demux.flush() {
            ring.push_segment(last);
        }
        drop(rec_file);

        encoder::unblock_pipe(&audio_pipe_path);
        video_thread.join().expect("video thread join");
        audio_thread.join().expect("audio thread join");
        let mut child = pipeline.child;
        let status = child.wait().expect("ffmpeg wait");
        let stderr_line = last_stderr.lock().ok().and_then(|g| g.clone());
        assert!(
            status.success(),
            "ffmpeg ({}) exited with {status}; last stderr: {stderr_line:?}",
            encoder.display_label()
        );

        let replay_ts = ring.snapshot().expect("ring buffer snapshot should exist");
        remux_ts_file_to_mp4(&rec_ts_path, &rec_mp4_path).expect("remux recording mp4");
        remux_ts_bytes_to_mp4(&replay_ts, &replay_mp4_path).expect("remux replay mp4");

        for path in [&rec_mp4_path, &replay_mp4_path] {
            let probe = Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=codec_name,codec_type:format=duration",
                    "-of",
                    "default=noprint_wrappers=1",
                ])
                .arg(path)
                .output()
                .expect("ffprobe should run");
            assert!(probe.status.success(), "ffprobe failed for {}", path.display());
            let out = String::from_utf8_lossy(&probe.stdout);
            assert!(out.contains("codec_name=h264"), "missing h264 in {out}");
            assert!(out.contains("codec_name=aac"), "missing aac in {out}");
            let dur: f64 = out
                .lines()
                .find_map(|l| l.strip_prefix("duration="))
                .and_then(|v| v.parse().ok())
                .expect("duration present");
            assert!(dur >= 1.5, "expected duration >= 1.5s, got {dur} in {out}");
        }

        // Verify preview thumbnail extraction yields a valid JPEG.
        let thumb_path = temp_dir.join("preview.jpg");
        extract_mp4_thumbnail(&rec_mp4_path, &thumb_path).expect("extract thumbnail");
        let thumb_bytes = std::fs::read(&thumb_path).expect("read thumbnail");
        assert!(thumb_bytes.len() > 200, "thumbnail too small: {}", thumb_bytes.len());
        assert_eq!(&thumb_bytes[..2], &[0xFF, 0xD8], "thumbnail is not JPEG");

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn scan_recent_clips_finds_sorts_and_filters_mp4s() {
        let dir = std::env::temp_dir().join(format!("fluent_cast_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rec_dir = dir.join("Recordings");
        let rep_dir = dir.join("Replays");
        std::fs::create_dir_all(&rec_dir).expect("create Recordings");
        std::fs::create_dir_all(&rep_dir).expect("create Replays");

        std::fs::write(rec_dir.join("older.mp4"), b"1234").expect("write older mp4");
        std::fs::write(rec_dir.join("in_progress.ts.tmp"), b"9999").expect("write temp ts");
        std::fs::write(rep_dir.join("empty.mp4"), b"").expect("write empty mp4");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(rep_dir.join("middle.MP4"), b"123456").expect("write middle mp4");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(rec_dir.join("newest.mp4"), b"12345678").expect("write newest mp4");

        let clips = scan_recent_clips(&dir, 2);
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].filename, "newest.mp4");
        assert_eq!(clips[0].kind, ClipKind::Recording);
        assert_eq!(clips[0].size_bytes, 8);
        assert_eq!(clips[1].filename, "middle.MP4");
        assert_eq!(clips[1].kind, ClipKind::Replay);
        assert_eq!(clips[1].size_bytes, 6);

        let all = scan_recent_clips(&dir, MAX_RECENT_CLIPS);
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].filename, "older.mp4");

        assert_eq!(MAX_RECENT_CLIPS, 6);
        for n in 0..5 {
            std::fs::write(rec_dir.join(format!("extra_{n}.mp4")), b"abcd")
                .expect("write extra mp4");
        }
        assert_eq!(scan_recent_clips(&dir, MAX_RECENT_CLIPS).len(), 6);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_clips_skips_revision_bump_when_unchanged() {
        let clip_a = SavedClip {
            path: PathBuf::from("C:\\Clips\\a.mp4"),
            filename: "a.mp4".into(),
            kind: ClipKind::Recording,
            size_bytes: 1024,
            saved_at: "12:00:00".into(),
            thumbnail: None,
        };
        let clip_b = SavedClip {
            path: PathBuf::from("C:\\Clips\\b.mp4"),
            filename: "b.mp4".into(),
            kind: ClipKind::Replay,
            size_bytes: 2048,
            saved_at: "12:01:00".into(),
            thumbnail: Some(PathBuf::from("C:\\Cache\\b.jpg")),
        };
        let shared = SharedEngineData {
            ring_buffer: Mutex::new(ReplayRingBuffer::new(Duration::from_secs(30))),
            file_sink: Mutex::new(None),
            replay_armed: AtomicBool::new(false),
            session_start_failed: AtomicBool::new(false),
            recent_clips: Mutex::new(Arc::from(vec![clip_a.clone(), clip_b.clone()])),
            saved_events: Mutex::new(Vec::new()),
            clip_scan_in_flight: AtomicBool::new(false),
            status_message: Mutex::new(Arc::from("Ready")),
            cached_headers: Mutex::new(None),
            revision: AtomicU64::new(7),
        };

        assert!(!shared.replace_clips(vec![clip_a.clone(), clip_b]));
        assert_eq!(shared.revision.load(Ordering::Acquire), 7);

        assert!(shared.replace_clips(vec![clip_a]));
        assert_eq!(shared.revision.load(Ordering::Acquire), 8);
    }

    #[test]
    fn prune_thumbnail_cache_keeps_active_and_caps_inactive() {
        let dir = std::env::temp_dir().join(format!("fluent_cast_prune_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp cache dir");

        let active = dir.join("Active.JPG");
        let old1 = dir.join("old1.jpg");
        let old2 = dir.join("old2.jpg");
        let newest = dir.join("newest.jpg");
        let keep_other = dir.join("notes.txt");

        std::fs::write(&active, b"a").expect("write active");
        std::fs::write(&keep_other, b"t").expect("write txt");
        std::fs::write(&old1, b"1").expect("write old1");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&old2, b"2").expect("write old2");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&newest, b"3").expect("write newest");

        prune_thumbnail_cache(&dir, &[dir.join("active.jpg")], 1);

        assert!(active.exists(), "active thumbnail should be kept");
        assert!(keep_other.exists(), "non-jpg file should be untouched");
        assert!(newest.exists(), "newest inactive thumbnail should be kept");
        assert!(!old1.exists(), "oldest inactive thumbnail should be pruned");
        assert!(!old2.exists(), "second-oldest inactive thumbnail should be pruned");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
