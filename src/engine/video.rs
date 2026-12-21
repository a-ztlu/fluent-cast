//! Native Windows Graphics Capture (WGC) wrapper built on `windows-capture`.
//! Enumerates connected monitors with resolutions and primary-display metadata,
//! and streams BGRA desktop frames with cursor capture into a lock-free
//! `LatestFrame` slot consumed by the encoder pipeline.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Result};
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    /// 1-based monitor index matching `Monitor::from_index`.
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    /// Raw Win32 `HMONITOR` handle value used to match GPUI displays accurately.
    pub hmonitor: isize,
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let primary_hmonitor = Monitor::primary().ok().map(|m| m.as_raw_hmonitor());
    let Ok(monitors) = Monitor::enumerate() else {
        return Vec::new();
    };

    monitors
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let one_based = m.index().unwrap_or(idx + 1);
            let name = m
                .name()
                .ok()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("Display {one_based}"));
            let width = m.width().unwrap_or(1920);
            let height = m.height().unwrap_or(1080);
            let raw_hmonitor = m.as_raw_hmonitor();
            let is_primary = primary_hmonitor == Some(raw_hmonitor);
            MonitorInfo {
                index: idx + 1,
                name,
                width,
                height,
                is_primary,
                hmonitor: raw_hmonitor as isize,
            }
        })
        .collect()
}

pub struct LatestFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub frame_seq: u64,
}

impl LatestFrame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            bgra: vec![0u8; (width * height * 4) as usize],
            frame_seq: 0,
        }
    }
}

pub struct ScreenCaptureHandle {
    control: CaptureControl<CaptureHandler, Box<dyn std::error::Error + Send + Sync>>,
}

impl ScreenCaptureHandle {
    pub fn start(
        monitor_index_1based: usize,
        fps: u32,
        shared_frame: Arc<Mutex<LatestFrame>>,
    ) -> Result<Self> {
        let monitor = Monitor::from_index(monitor_index_1based)
            .or_else(|_| Monitor::primary())
            .map_err(|e| anyhow!("Failed to locate monitor: {e}"))?;

        let min_interval = if fps > 0 {
            MinimumUpdateIntervalSettings::Custom(Duration::from_micros(
                1_000_000u64 / u64::from(fps),
            ))
        } else {
            MinimumUpdateIntervalSettings::Default
        };

        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            min_interval,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            shared_frame,
        );

        let control = CaptureHandler::start_free_threaded(settings)
            .map_err(|e| anyhow!("Failed to start Windows Graphics Capture: {e}"))?;

        Ok(Self { control })
    }

    pub fn stop(self) {
        let _ = self.control.stop();
    }
}

struct CaptureHandler {
    shared_frame: Arc<Mutex<LatestFrame>>,
    scratch_nopad: Vec<u8>,
}

impl GraphicsCaptureApiHandler for CaptureHandler {
    type Flags = Arc<Mutex<LatestFrame>>;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            shared_frame: ctx.flags,
            scratch_nopad: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let frame_buffer = frame.buffer()?;
        let width = frame_buffer.width();
        let height = frame_buffer.height();
        let bytes = frame_buffer.as_nopadding_buffer(&mut self.scratch_nopad);
        let expected_len = (width * height * 4) as usize;

        if bytes.len() >= expected_len {
            if let Ok(mut guard) = self.shared_frame.lock() {
                if guard.bgra.len() != expected_len {
                    guard.bgra.resize(expected_len, 0);
                }
                guard.width = width;
                guard.height = height;
                guard.bgra.copy_from_slice(&bytes[..expected_len]);
                guard.frame_seq = guard.frame_seq.wrapping_add(1);
            }
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}
