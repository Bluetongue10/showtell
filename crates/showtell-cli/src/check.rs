//! `showtell check <recording>@<mark>`: whether the area a drawing or mark points at still looks as
//! it did in the recording. It takes a fresh still of the same display or window, cuts out the area
//! that the request's close-up shows, and compares it with the screen from just before the drawing.
//! The pictures go to a folder outside the bundle, which stays as it was recorded.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;

use showtell_core::check::{compare, from_rgb, region, CannotCheck, Look, Pixmap, Reason, MIN_CHANGED};
use showtell_core::library::{library_dir, Library, QueryError, Recording};
use showtell_core::picture::size_within;
use showtell_core::timecode::format_time;
use showtell_core::{BBox, Ms, SourceKind};
use showtell_media::check::{still_of, Fresh};
use showtell_media::ffmpeg;

use crate::query::usage;

/// The exit status when the area looks as it did. A change is 0.
pub const UNCHANGED: u8 = 4;
/// The exit status when the area cannot be checked. `--json` says why in `reason`.
pub const CANNOT_CHECK: u8 = 5;

#[derive(Args)]
pub struct CheckArgs {
    /// A drawing or mark in a recording, such as `latest@a1`.
    #[arg(value_name = "RECORDING@MARK")]
    at: String,
    /// The folder to write the pictures to. A new one in the temporary folder unless given.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Print one JSON object. When the area cannot be checked, `reason` says why.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
enum Answer {
    Changed(Compared),
    Unchanged(Compared),
    CannotCheck(Unable),
}

#[derive(Serialize)]
struct Compared {
    recording: String,
    mark: String,
    /// What was compared, `[x, y, w, h]` in video pixels.
    area: BBox,
    pixels: u32,
    changed_pixels: u32,
    /// `changed_pixels` of `pixels`, from 0 to 1.
    changed_share: f64,
    /// Fewer changed pixels than this are not a change.
    min_changed: u32,
    /// Around the changed pixels, `[x, y, w, h]` in video pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    changes: Option<BBox>,
    /// Left out: a spot the size of the mouse pointer that the recording showed only for a moment.
    passing_pixels: u32,
    /// Not compared: drawings covered them in the recording.
    covered_pixels: u32,
    /// The time of the recording's picture.
    before_ms: Ms,
    source: Seen,
    /// The area as the recording showed it, as it looks now, and the two beside the changes.
    before: PathBuf,
    now: PathBuf,
    picture: PathBuf,
}

/// The display or window the still was taken of.
#[derive(Serialize)]
struct Seen {
    kind: SourceKind,
    name: String,
    id: String,
}

#[derive(Serialize)]
struct Unable {
    recording: String,
    mark: String,
    reason: Reason,
    message: String,
}

pub fn run(a: CheckArgs) -> Result<ExitCode> {
    let answer = match check(&a) {
        Ok(answer) => answer,
        Err(e) => return Ok(crate::query::failed(e)),
    };
    let code = match &answer {
        Answer::Changed(_) => ExitCode::SUCCESS,
        Answer::Unchanged(_) => ExitCode::from(UNCHANGED),
        Answer::CannotCheck(_) => ExitCode::from(CANNOT_CHECK),
    };
    print!("{}", if a.json { serde_json::to_string(&answer)? + "\n" } else { text(&answer) });
    Ok(code)
}

fn check(a: &CheckArgs) -> Result<Answer> {
    let named = Library::open(&library_dir()).resolve(&a.at)?;
    for e in &named.skipped {
        eprintln!("warning: skipped a recording: {e}");
    }
    let rec = named.rec;
    let Some(ann) = named.at.as_ref().and_then(|at| rec.annotation(at)) else {
        return Err(usage("check needs a drawing or mark after the @, such as latest@a1"));
    };
    let m = &rec.manifest;
    let unable = |e: CannotCheck| Answer::CannotCheck(Unable { recording: m.id.clone(), mark: ann.id().to_owned(), reason: e.reason, message: e.message });
    let region = match region(m, ann) {
        Ok(r) => r,
        Err(e) => return Ok(unable(e)),
    };
    let source_px = m.source.as_ref().map(|s| (s.width_px, s.height_px));
    if source_px.is_some_and(|(w, h)| m.video.width > w || m.video.height > h) {
        let (w, h) = source_px.unwrap_or_default();
        return Err(QueryError::Invalid(format!("the video is {}x{}, larger than the {w}x{h} it recorded", m.video.width, m.video.height)).into());
    }
    let Fresh { still, target } = match still_of(m.source.as_ref(), (m.video.width, m.video.height), region.area) {
        Ok(fresh) => fresh,
        Err(e) => return Ok(unable(e)),
    };
    let out = out_dir(a.out.as_deref(), &rec)?;
    let frame = recorded_frame(&rec, region.before_file.as_deref(), region.before_ms, &out)?;
    let before = region.seen(m, &frame, region.before_ms).context("the recording's picture is smaller than its video")?;
    // A second look, which tells a passing pointer from a change. Without ffmpeg there is none, and the check goes on.
    let earlier = region.earlier_ms.and_then(|t| region.seen(m, &recorded_frame(&rec, None, t, &out).ok()?, t));
    let whole = from_rgb(still.width, still.height, &still.rgb).context("the still has the wrong number of pixels")?;
    let now = region.cut(&whole).context("the still is smaller than the recording's video")?;
    let diff = compare(&before, &now, earlier.as_ref());
    if diff.too_covered() {
        let why = format!("drawings that were still on the screen at {} cover most of the area in the recording's picture of it", format_time(region.before_ms));
        return Ok(unable(CannotCheck::new(Reason::NoPicture, why)));
    }

    let name = file_name(ann.id());
    let (before_png, now_png, picture_png) = (out.join(format!("{name}-before.png")), out.join(format!("{name}-now.png")), out.join(format!("{name}-check.png")));
    let picture = diff.picture(&before.picture, &now).context("the side-by-side picture is too large")?;
    for (pixmap, path) in [(&before.picture, &before_png), (&now, &now_png), (&picture, &picture_png)] {
        pixmap.save_png(path).with_context(|| format!("writing {}", path.display()))?;
    }
    let compared = Compared {
        recording: m.id.clone(),
        mark: ann.id().to_owned(),
        area: region.area,
        pixels: diff.pixels(),
        changed_pixels: diff.count(Look::Changed),
        changed_share: (f64::from(diff.count(Look::Changed)) / f64::from(diff.pixels().max(1)) * 1e4).round() / 1e4,
        min_changed: MIN_CHANGED,
        changes: diff.changes().map(|[x, y, w, h]| [region.area[0] + x, region.area[1] + y, w, h]),
        passing_pixels: diff.count(Look::Passing),
        covered_pixels: diff.count(Look::Covered),
        before_ms: region.before_ms,
        source: Seen { kind: target.kind(), name: target.name(), id: target.id().to_owned() },
        before: before_png,
        now: now_png,
        picture: picture_png,
    };
    Ok(if diff.changed() { Answer::Changed(compared) } else { Answer::Unchanged(compared) })
}

/// The whole screen at `t` as the recording shows it: the bundle's file when it has one, or else
/// taken from the video into `out`.
fn recorded_frame(rec: &Recording, file: Option<&str>, t: Ms, out: &Path) -> Result<Pixmap> {
    let path = match file {
        Some(file) => rec.dir.join(file),
        None => {
            let path = out.join(format!(".frame-{t}.png"));
            let video = rec.dir.join(&rec.manifest.video.file);
            ffmpeg::extract_frame(&video, t, &path).map_err(|e| match e.downcast_ref::<std::io::Error>() {
                Some(io) if io.kind() == std::io::ErrorKind::NotFound => anyhow::anyhow!("the picture from {} has to come from the video, which needs ffmpeg, and ffmpeg is not on PATH", format_time(t)),
                _ => e,
            })?;
            path
        }
    };
    // The size is read from the file's header first: a small file can claim to be a picture too large to hold.
    let (w, h) = (rec.manifest.video.width, rec.manifest.video.height);
    let frame = match size_within(&path, u32::MAX) {
        Ok((_, size)) if size == [w, h] => Pixmap::load_png(&path).map_err(|e| format!("{}: {e}", path.display())),
        Ok((_, [fw, fh])) => Err(format!("{} is {fw}x{fh}, not the video's {w}x{h}", path.display())),
        Err(e) => Err(format!("{e:#}")),
    };
    if file.is_none() {
        let _ = std::fs::remove_file(&path);
    }
    Ok(frame.map_err(QueryError::Invalid)?)
}

/// `--out`, or a new folder in the temporary folder. Never inside the recording, which stays as it
/// was recorded.
fn out_dir(asked: Option<&Path>, rec: &Recording) -> Result<PathBuf> {
    let dir = match asked {
        Some(dir) => std::path::absolute(dir)?,
        None => {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
            std::env::temp_dir().join(format!("showtell-check-{}-{stamp}", std::process::id()))
        }
    };
    let inside = |dir: &Path| dir.starts_with(&rec.dir) || dir.canonicalize().is_ok_and(|d| rec.dir.canonicalize().is_ok_and(|r| d.starts_with(r)));
    if inside(&dir) {
        return Err(usage("--out is inside the recording's folder, which check leaves as it was recorded; give another folder"));
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    if inside(&dir) {
        return Err(usage("--out leads into the recording's folder, which check leaves as it was recorded; give another folder"));
    }
    Ok(dir)
}

/// An annotation id comes from the manifest, so only its plain characters go into a file name.
fn file_name(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

fn text(answer: &Answer) -> String {
    let c = match answer {
        Answer::CannotCheck(u) => return format!("cannot check {}: {}\n", u.mark, u.message),
        Answer::Changed(c) | Answer::Unchanged(c) => c,
    };
    let share = c.changed_share * 100.0;
    let mut out = match (answer, c.changes) {
        (Answer::Changed(_), Some([x, y, w, h])) => {
            format!("changed: {} of the {} pixels around {} ({share:.1}%) differ from the recording, within {w}x{h} at ({x}, {y})\n", c.changed_pixels, c.pixels, c.mark)
        }
        _ => format!("unchanged: the area around {} looks as it did in the recording ({} of {} pixels differ, {} would be a change)\n", c.mark, c.changed_pixels, c.pixels, c.min_changed),
    };
    let [x, y, w, h] = c.area;
    let what = if c.source.kind == SourceKind::Window { "window" } else { "display" };
    let _ = writeln!(out, "Compared {w}x{h} at ({x}, {y}) with {what} \"{}\" now, and the recording at {}", c.source.name, format_time(c.before_ms));
    if c.passing_pixels > 0 {
        let _ = writeln!(out, "Left out {} pixels the size of the mouse pointer that the recording showed only for a moment (amber)", c.passing_pixels);
    }
    if c.covered_pixels > 0 {
        let _ = writeln!(out, "Not compared: {} pixels that drawings covered in the recording (grey)", c.covered_pixels);
    }
    let _ = writeln!(out, "Before | now | changes in red: {}", c.picture.display());
    let _ = writeln!(out, "Now: {}", c.now.display());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_id_cannot_name_another_folder() {
        assert_eq!(file_name("a1"), "a1");
        assert_eq!(file_name("../../x"), "______x");
        assert_eq!(file_name("m-2_b"), "m-2_b");
    }
}
