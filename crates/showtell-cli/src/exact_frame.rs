//! The frame at an exact time, taken from the video when no key frame is close enough.

use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use showtell_core::library::Recording;
use showtell_core::timecode::format_time;
use showtell_media::ffmpeg;

/// How far to step back when the video has no frame at or after the time, as in its last instant.
/// Each step is at most twice the one before, so the frame found is close to the last.
const STEPS_BACK_MS: [u64; 7] = [0, 50, 100, 200, 400, 800, 1600];

/// Writes the frame into the bundle's `.cache/`, or returns the one already there.
pub fn extract(rec: &Recording, t_ms: u64) -> Result<PathBuf> {
    let out = rec.exact_frame_path(t_ms);
    if out.is_file() {
        return Ok(out);
    }
    let cache = out.parent().context("the frame has no folder")?;
    std::fs::create_dir_all(cache).with_context(|| format!("an extracted frame is kept in {}, which cannot be written", cache.display()))?;
    let video = rec.dir.join(&rec.manifest.video.file);
    // ffmpeg writes to a name of its own, so a run that is cut short leaves no half frame behind.
    let part = out.with_extension(format!("{}.part.png", std::process::id()));
    let start = t_ms.min(rec.manifest.duration_ms);
    for back in STEPS_BACK_MS {
        // ffmpeg succeeds without writing a file when it finds no frame.
        if let Err(e) = ffmpeg::extract_frame(&video, start.saturating_sub(back), &part) {
            if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == ErrorKind::NotFound) {
                let near = rec.manifest.frames.iter().min_by_key(|f| f.t.abs_diff(t_ms));
                let near = near.map(|f| format!(" The nearest key frame is at {}: {}", format_time(f.t), rec.dir.join(&f.file).display())).unwrap_or_default();
                bail!("the frame at {} has to come from the video, which needs ffmpeg, and ffmpeg is not on PATH.{near}", format_time(t_ms));
            }
            return Err(e);
        }
        if part.is_file() {
            std::fs::rename(&part, &out).with_context(|| format!("writing {}", out.display()))?;
            return Ok(out);
        }
    }
    bail!("{} has no frame at {}", video.display(), format_time(t_ms))
}
