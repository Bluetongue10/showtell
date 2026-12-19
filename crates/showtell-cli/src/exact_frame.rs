//! The picture for a moment, taken from the video when no key frame will do.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use showtell_core::crop::crop_area;
use showtell_core::library::{FramePick, FrameRow, Moment, QueryError, Recording};
use showtell_core::timecode::format_time;
use showtell_core::{Frame, Overlay, Transcript};
use showtell_media::ffmpeg;

use crate::query::usage;

/// How far to step back when the video has no frame at or after the time, as in its last instant.
/// Each step is at most twice the one before, so the frame found is close to the last.
const STEPS_BACK_MS: [u64; 7] = [0, 50, 100, 200, 400, 800, 1600];

/// The key frame for a moment, or the exact frame when none is near or `exact` asks for it.
pub fn frame_at(rec: &Recording, at: &Moment, t: &Transcript, exact: bool) -> Result<FrameRow> {
    let pick = if exact { FramePick::Exact(rec.picture_ms(at)) } else { rec.frame_at(at) };
    Ok(match pick {
        FramePick::Key(f) => rec.key_frame_row(f, t),
        FramePick::Exact(t_ms) => {
            extract(rec, t_ms, &rec.exact_frame_path(t_ms), ffmpeg::extract_frame)?;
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

/// The frame for a moment without the drawings on it.
pub fn clean_frame_at(rec: &Recording, at: &Moment, t: &Transcript) -> Result<FrameRow> {
    if let FramePick::Key(f @ Frame { clean_file: Some(file), .. }) = rec.frame_at(at) {
        return Ok(FrameRow { path: rec.dir.join(file), clean_path: None, ..rec.key_frame_row(f, t) });
    }
    if rec.manifest.video.overlay == Overlay::Excluded {
        return frame_at(rec, at, t, true);
    }
    let kept: Vec<&str> = rec.manifest.frames.iter().filter(|f| f.clean_file.is_some()).map(|f| f.id.as_str()).collect();
    let kept = if kept.is_empty() { "this recording kept no copy without them".into() } else { format!("only {} have a copy without them", kept.join(", ")) };
    Err(QueryError::NotFound(format!("the drawings are part of the picture at {}, and {kept}", format_time(at.t_ms))).into())
}

/// The area around the drawing or mark that names the moment, at the video's full size. It is the
/// picture when the drawing was finished, or the key frame's copy without drawings for `clean`.
pub fn crop_at(rec: &Recording, at: Option<&Moment>, t: &Transcript, clean: bool) -> Result<FrameRow> {
    let Some((at, a)) = at.and_then(|at| Some((at, rec.annotation(at)?))) else {
        return Err(usage("a crop needs the id of a drawing or mark, such as latest@a1"));
    };
    let Some(area) = crop_area(a, &rec.manifest.video) else {
        return Err(QueryError::NotFound(format!("{} {} has no place on the screen, so there is nothing to crop; look at the whole frame", a.kind(), a.id())).into());
    };
    let [x, y, w, h] = area;
    // Cropping a yuv420p picture moves odd edges by a pixel, so the colours are converted first.
    let filter = format!("format=rgb24,crop={w}:{h}:{x}:{y}");
    let cut = |input: &[&str], out: &Path| ffmpeg::run(&[input, &["-frames:v", "1", "-vf", &filter, "-update", "1", &out.to_string_lossy()]].concat());
    let row = if clean {
        let whole = clean_frame_at(rec, at, t)?;
        let path = rec.crop_path(whole.t_ms, area).with_extension("clean.png");
        extract(rec, whole.t_ms, &path, |_, _, out| {
            cut(&[&ffmpeg::BUNDLE_PNG[..], &["-i", &whole.path.to_string_lossy()]].concat(), out)
        })?;
        FrameRow { path, ..whole }
    } else {
        let t_ms = rec.picture_ms(at);
        let path = rec.crop_path(t_ms, area);
        extract(rec, t_ms, &path, |video, t_ms, out| {
            let from = ["-ss", &format!("{:.3}", t_ms as f64 / 1000.0), "-i", &video.to_string_lossy()];
            cut(&[&ffmpeg::BUNDLE_VIDEO[..], &from].concat(), out)
        })?;
        FrameRow { path, ..rec.exact_frame_row(t_ms, t) }
    };
    Ok(FrameRow { id: None, reason: None, crop: Some(area), annotations: vec![a.id().to_owned()], ..row })
}

/// Has `take(video, time, file)` write the picture to `out` in the bundle's `.cache/`, unless it is
/// already there.
fn extract(rec: &Recording, t_ms: u64, out: &Path, take: impl Fn(&Path, u64, &Path) -> Result<()>) -> Result<()> {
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
