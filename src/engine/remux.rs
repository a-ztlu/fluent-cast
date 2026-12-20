//! Zero-re-encode MPEG-TS to MP4 remuxer and preview thumbnail extractor.
//! Uses FFmpeg (`-c copy -movflags +faststart`) with `CREATE_NO_WINDOW` to
//! convert both completed recording `.ts.tmp` files and in-memory Instant
//! Replay snapshots into fast-start playable `.mp4` files in milliseconds, and
//! extracts compact JPEG preview frames for the Recent Clips cards.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Remuxes an existing MPEG-TS file into a fast-start MP4 (`-c copy`), then deletes the temp `.ts`.
pub fn remux_ts_file_to_mp4(ts_path: &Path, output_mp4: &Path) -> Result<()> {
    if let Some(parent) = output_mp4.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create output directory {}", parent.display()))?;
    }

    let output = Command::new("ffmpeg")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-fflags",
            "+genpts",
            "-f",
            "mpegts",
            "-i",
        ])
        .arg(ts_path)
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(output_mp4)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("Failed to spawn ffmpeg for remux")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("ffmpeg remux failed ({}): {}", output.status, stderr.trim());
    }

    let _ = std::fs::remove_file(ts_path);
    Ok(())
}

/// Writes an in-memory MPEG-TS snapshot to a temp file next to `output_mp4` and fast-remuxes it.
pub fn remux_ts_bytes_to_mp4(ts_bytes: &[u8], output_mp4: &Path) -> Result<()> {
    if let Some(parent) = output_mp4.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create output directory {}", parent.display()))?;
    }

    let temp_ts = output_mp4.with_extension("ts.tmp");
    std::fs::write(&temp_ts, ts_bytes)
        .with_context(|| format!("Failed to write temp replay snapshot {}", temp_ts.display()))?;

    let result = remux_ts_file_to_mp4(&temp_ts, output_mp4);
    if result.is_err() {
        let _ = std::fs::remove_file(&temp_ts);
    }
    result
}

/// Extracts a compact JPEG preview thumbnail from `mp4_path` into `thumb_path` atomically.
pub fn extract_mp4_thumbnail(mp4_path: &Path, thumb_path: &Path) -> Result<()> {
    if let Some(parent) = thumb_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create thumbnail directory {}", parent.display())
            })?;
        }
    }

    let tmp_path = thumb_path.with_extension("jpg.tmp");
    let output = Command::new("ffmpeg")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(mp4_path)
        .args([
            "-vf",
            "thumbnail=n=12,scale=320:-2:flags=fast_bilinear",
            "-frames:v",
            "1",
            "-c:v",
            "mjpeg",
            "-q:v",
            "4",
            "-f",
            "image2",
        ])
        .arg(&tmp_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("Failed to spawn ffmpeg for thumbnail")?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "ffmpeg thumbnail failed ({}): {}",
            output.status,
            stderr.trim()
        );
    }

    let len = std::fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
    if len == 0 {
        let _ = std::fs::remove_file(&tmp_path);
        bail!("ffmpeg produced empty thumbnail for {}", mp4_path.display());
    }

    if std::fs::rename(&tmp_path, thumb_path).is_err() {
        let bytes = std::fs::read(&tmp_path)
            .with_context(|| format!("Failed to read temp thumbnail {}", tmp_path.display()))?;
        std::fs::write(thumb_path, bytes)
            .with_context(|| format!("Failed to write thumbnail {}", thumb_path.display()))?;
        let _ = std::fs::remove_file(&tmp_path);
    }
    Ok(())
}
