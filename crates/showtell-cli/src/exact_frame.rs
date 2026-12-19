//! The picture for a moment, taken from the video when no key frame will do.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use showtell_core::crop::crop_area;
use showtell_core::library::{FramePick, FrameRow, Moment, QueryError, Recording};
use showtell_core::timecode::format_time;
use showtell_core::{Annotation, Transcript};
use showtell_media::ffmpeg;

/// How far to step back when the video has no frame at or after the time, as in its last instant.
/// Each step is at most twice the one before, so the frame found is close to the last.
const STEPS_BACK_MS: [u64; 7] = [0, 50, 100, 200, 400, 800, 1600];

/// The key frame for a moment, or the exact frame when none is near or `exact` asks for it.
pub fn frame_at(rec: &Recording, at: &Moment, t: &Transcript, exact: bool) -> Result<FrameRow> {
    let pick = if exact { FramePick::Exact(at.t_ms) } else { rec.frame_at(at) };
    Ok(match pick {
        FramePick::Key(f) => rec.key_frame_row(f, t),
        FramePick::Exact(t_ms) => {
            from_video(rec, t_ms, &rec.exact_frame_path(t_ms), ffmpeg::extract_frame)?;
            rec.exact_frame_row(t_ms, t)
        }
    })
}

/// The frame for a moment, and every key frame within `window` ms of it.
pub fn frames_near(rec: &Recording, at: &Moment, window: u64, t: &Transcript, exact: bool) -> Result<Vec<FrameRow>> {
    let pick = frame_at(rec, at, t, exact)?;
    let near = rec.manifest.frames.iter().filter(|f| f.t.abs_diff(at.t_ms) <= window).map(|f| rec.key_frame_row(f, t));
    let mut rows: Vec<FrameRow> = near.filter(|r| r.path != pick.path).collect();
    rows.push(pick);
    rows.sort_by_key(|r| r.t_ms);
    Ok(rows)
}

/// The area around a drawing or mark, at the moment it was finished and the video's full size.
pub fn crop_at(rec: &Recording, a: &Annotation, t: &Transcript) -> Result<FrameRow> {
    let Some(area) = crop_area(a, &rec.manifest.video) else {
        return Err(QueryError::NotFound(format!("{} {} has no place on the screen, so there is nothing to crop; look at the whole frame", a.kind(), a.id())).into());
    };
    let path = rec.crop_path(a.t(), area);
    let [x, y, w, h] = area;
    // Cropping a yuv420p picture moves odd edges by a pixel, so the colours are converted first.
    let filter = format!("format=rgb24,crop={w}:{h}:{x}:{y}");
    from_video(rec, a.t(), &path, |video, t_ms, out| {
        let at = format!("{:.3}", t_ms as f64 / 1000.0);
        ffmpeg::run(&["-ss", &at, "-i", &video.to_string_lossy(), "-frames:v", "1", "-vf", &filter, "-update", "1", &out.to_string_lossy()])
    })?;
    Ok(FrameRow { path, crop: Some(area), annotations: vec![a.id().to_owned()], ..rec.exact_frame_row(a.t(), t) })
}

/// Has `take(video, time, file)` write the picture to `out` in the bundle's `.cache/`, unless it is
/// already there.
fn from_video(rec: &Recording, t_ms: u64, out: &Path, take: impl Fn(&Path, u64, &Path) -> Result<()>) -> Result<()> {
    if out.is_file() {
        return Ok(());
    }
    let cache = out.parent().context("the frame has no folder")?;
    std::fs::create_dir_all(cache).with_context(|| format!("an extracted frame is kept in {}, which cannot be written", cache.display()))?;
    let video: PathBuf = rec.dir.join(&rec.manifest.video.file);
    // ffmpeg writes to a name of its own, so a run that is cut short leaves no half frame behind.
    let part = out.with_extension(format!("{}.part.png", std::process::id()));
    let start = t_ms.min(rec.manifest.duration_ms);
    for back in STEPS_BACK_MS {
        // ffmpeg succeeds without writing a file when it finds no frame.
        if let Err(e) = take(&video, start.saturating_sub(back), &part) {
            if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == ErrorKind::NotFound) {
                let near = rec.manifest.frames.iter().min_by_key(|f| f.t.abs_diff(t_ms));
                let near = near.map(|f| format!(" The nearest key frame is at {}: {}", format_time(f.t), rec.dir.join(&f.file).display())).unwrap_or_default();
                bail!("the frame at {} has to come from the video, which needs ffmpeg, and ffmpeg is not on PATH.{near}", format_time(t_ms));
            }
            return Err(e);
        }
        if part.is_file() {
            return std::fs::rename(&part, out).with_context(|| format!("writing {}", out.display()));
        }
    }
    bail!("{} has no frame at {}", video.display(), format_time(t_ms))
}
