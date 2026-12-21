//! Hardware H.264 + AAC encoding pipeline (`FfmpegPipeline`) and outbound
//! Windows Named Pipe audio server (`AudioPipeServer`). Auto-probes available
//! FFmpeg encoders at startup (`h264_nvenc` → `h264_amf` → `h264_qsv` →
//! `h264_mf` → `libx264`), feeds raw BGRA video via stdin and 48 kHz stereo PCM
//! via Named Pipe, and outputs an MPEG-TS stream to stdout.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_OUTBOUND;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
static PIPE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Outbound Windows Named Pipe server used to stream raw `s16le` stereo PCM into FFmpeg
/// without touching TCP sockets (avoids firewall prompts and works in restricted environments).
pub struct AudioPipeServer {
    handle: HANDLE,
    path: String,
}

// Windows HANDLE values can be moved across threads safely when uniquely owned.
unsafe impl Send for AudioPipeServer {}

impl AudioPipeServer {
    pub fn new() -> Result<Self> {
        let seq = PIPE_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = format!(r"\\.\pipe\fluent_cast_audio_{}_{}", std::process::id(), seq);
        let wide: Vec<u16> = OsStr::new(&path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_OUTBOUND,
                PIPE_TYPE_BYTE | PIPE_WAIT,
                1,
                64 * 1024,
                0,
                0,
                std::ptr::null(),
            )
        };

        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            let err = unsafe { GetLastError() };
            bail!("CreateNamedPipeW failed for {path} (Win32 error {err})");
        }

        Ok(Self { handle, path })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Blocks until FFmpeg connects to the named pipe (or `unblock_pipe` opens it),
    /// then transfers ownership of the pipe handle into a standard `std::fs::File`.
    pub fn wait_for_client(mut self) -> Result<File> {
        let connected = unsafe { ConnectNamedPipe(self.handle, std::ptr::null_mut()) };
        if connected == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_PIPE_CONNECTED {
                bail!("ConnectNamedPipe failed (Win32 error {err})");
            }
        }

        let handle = self.handle;
        self.handle = INVALID_HANDLE_VALUE;
        Ok(unsafe { File::from_raw_handle(handle as *mut std::ffi::c_void) })
    }
}

impl Drop for AudioPipeServer {
    fn drop(&mut self) {
        if self.handle != INVALID_HANDLE_VALUE && !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = INVALID_HANDLE_VALUE;
        }
    }
}

/// Briefly opens a named pipe as a client so a waiting `ConnectNamedPipe` call unblocks cleanly.
pub fn unblock_pipe(path: &str) {
    let _ = File::open(path);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HardwareEncoder {
    Nvenc,
    Amf,
    Qsv,
    MediaFoundation,
    X264,
}

impl HardwareEncoder {
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Nvenc => "h264_nvenc",
            Self::Amf => "h264_amf",
            Self::Qsv => "h264_qsv",
            Self::MediaFoundation => "h264_mf",
            Self::X264 => "libx264",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Nvenc => "NVENC H.264",
            Self::Amf => "AMF H.264",
            Self::Qsv => "QSV H.264",
            Self::MediaFoundation => "MF H.264",
            Self::X264 => "x264 (CPU)",
        }
    }

    fn codec_args(self, fps: u32, bitrate_mbps: u32) -> Vec<String> {
        let gop = fps.max(1).to_string();
        let bitrate = format!("{}M", bitrate_mbps.max(1));
        let maxrate = format!("{}M", bitrate_mbps.max(1));
        let bufsize = format!("{}M", (bitrate_mbps.max(1) * 2));

        match self {
            Self::Nvenc => vec![
                "-c:v".into(),
                "h264_nvenc".into(),
                "-preset".into(),
                "p4".into(),
                "-tune".into(),
                "ll".into(),
                "-rc".into(),
                "cbr".into(),
                "-b:v".into(),
                bitrate,
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-g".into(),
                gop,
                "-bf".into(),
                "0".into(),
            ],
            Self::Amf => vec![
                "-c:v".into(),
                "h264_amf".into(),
                "-usage".into(),
                "lowlatency".into(),
                "-rc".into(),
                "cbr".into(),
                "-b:v".into(),
                bitrate,
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-g".into(),
                gop,
                "-bf".into(),
                "0".into(),
            ],
            Self::Qsv => vec![
                "-c:v".into(),
                "h264_qsv".into(),
                "-preset".into(),
                "veryfast".into(),
                "-b:v".into(),
                bitrate,
                "-pix_fmt".into(),
                "nv12".into(),
                "-g".into(),
                gop,
                "-bf".into(),
                "0".into(),
            ],
            Self::MediaFoundation => vec![
                "-c:v".into(),
                "h264_mf".into(),
                "-b:v".into(),
                bitrate,
                "-pix_fmt".into(),
                "nv12".into(),
                "-g".into(),
                gop,
            ],
            Self::X264 => vec![
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "ultrafast".into(),
                "-tune".into(),
                "zerolatency".into(),
                "-b:v".into(),
                bitrate,
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-g".into(),
                gop,
                "-bf".into(),
                "0".into(),
            ],
        }
    }
}

/// Probes available FFmpeg H.264 encoders in priority order (hardware first, CPU fallback).
pub fn probe_best_encoder() -> HardwareEncoder {
    let candidates = [
        HardwareEncoder::Nvenc,
        HardwareEncoder::Amf,
        HardwareEncoder::Qsv,
        HardwareEncoder::MediaFoundation,
        HardwareEncoder::X264,
    ];

    for enc in candidates {
        let status = Command::new("ffmpeg")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=640x360:d=0.1:r=30",
                "-c:v",
                enc.ffmpeg_name(),
                "-f",
                "null",
                "-",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if matches!(status, Ok(s) if s.success()) {
            return enc;
        }
    }

    HardwareEncoder::X264
}

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub encoder: HardwareEncoder,
}

pub struct FfmpegPipeline {
    pub child: Child,
    pub video_stdin: ChildStdin,
    pub audio_pipe: AudioPipeServer,
    pub audio_pipe_path: String,
    pub ts_stdout: ChildStdout,
    pub last_stderr: Arc<Mutex<Option<String>>>,
    _stderr_thread: Option<JoinHandle<()>>,
}

impl FfmpegPipeline {
    pub fn start(cfg: &EncoderConfig) -> Result<Self> {
        let audio_pipe = AudioPipeServer::new()
            .context("Failed to create named pipe for audio stream")?;
        let audio_pipe_path = audio_pipe.path().to_string();

        let width = cfg.width.max(2) & !1;
        let height = cfg.height.max(2) & !1;
        let size_arg = format!("{width}x{height}");
        let fps_arg = cfg.fps.max(1).to_string();

        let mut cmd = Command::new("ffmpeg");
        cmd.creation_flags(CREATE_NO_WINDOW)
            .args([
                "-hide_banner",
                "-loglevel",
                "warning",
                "-fflags",
                "+nobuffer",
                "-probesize",
                "32768",
                "-analyzeduration",
                "0",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "bgra",
                "-s",
                &size_arg,
                "-r",
                &fps_arg,
                "-i",
                "pipe:0",
                "-fflags",
                "+nobuffer",
                "-probesize",
                "32768",
                "-analyzeduration",
                "0",
                "-f",
                "s16le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-i",
                &audio_pipe_path,
            ])
            .args(cfg.encoder.codec_args(cfg.fps, cfg.bitrate_mbps))
            .args([
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-flush_packets",
                "1",
                "-f",
                "mpegts",
                "-mpegts_flags",
                "+resend_headers",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().context("Failed to spawn ffmpeg encoder")?;
        let video_stdin = child
            .stdin
            .take()
            .context("Failed to open ffmpeg video stdin")?;
        let ts_stdout = child
            .stdout
            .take()
            .context("Failed to open ffmpeg MPEG-TS stdout")?;
        let stderr = child
            .stderr
            .take()
            .context("Failed to open ffmpeg stderr")?;

        let last_stderr = Arc::new(Mutex::new(None));
        let last_stderr_clone = Arc::clone(&last_stderr);
        let stderr_thread = thread::Builder::new()
            .name("replay-ffmpeg-stderr".into())
            .spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if !line.trim().is_empty() {
                        if let Ok(mut guard) = last_stderr_clone.lock() {
                            *guard = Some(line);
                        }
                    }
                }
            })
            .ok();

        Ok(Self {
            child,
            video_stdin,
            audio_pipe,
            audio_pipe_path,
            ts_stdout,
            last_stderr,
            _stderr_thread: stderr_thread,
        })
    }
}
