use std::fmt::Write;
use std::path::Path;

use crate::cadence::seconds;
use crate::crop::crop_area;
use crate::model::{Annotation, Frame, FrameReason, Manifest, Transcript};

/// `m:ss`, or `h:mm:ss` from one hour.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn describe_annotation(a: &Annotation) -> String {
    match a {
        Annotation::Box { stroke: s } => {
            let [x, y, w, h] = s.bbox;
            format!("box {} at ({x}, {y}), {w}x{h}", s.id)
        }
        Annotation::Arrow { stroke: s, from, to } => {
            format!("arrow {} from ({}, {}) to ({}, {})", s.id, from[0], from[1], to[0], to[1])
        }
        Annotation::Spotlight { stroke: s, .. } => {
            let [x, y, w, h] = s.bbox;
            format!("spotlight {} around ({x}, {y}), {w}x{h}", s.id)
        }
        Annotation::Ink { stroke: s, style, .. } => {
            let [x, y, w, h] = s.bbox;
            let style = match style {
                crate::model::InkStyle::Pen => "pen",
                crate::model::InkStyle::Highlighter => "highlighter",
            };
            format!("ink {} ({style}) over ({x}, {y}), {w}x{h}", s.id)
        }
        Annotation::Mark { id, label, at, .. } => {
            let mut d = format!("mark {id}");
            if let Some(l) = label {
                let _ = write!(d, " \"{l}\"");
            }
            if let Some([x, y]) = at {
                let _ = write!(d, " at ({x}, {y})");
            }
            d
        }
    }
}

struct Row {
    t: u64,
    who: String,
    said: String,
    drew: Vec<String>,
    frames: Vec<String>,
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

pub fn render_readme(m: &Manifest, t: &Transcript, bundle_dir: &Path) -> String {
    let mut out = String::new();
    let (w, h) = (m.video.width, m.video.height);
    let _ = writeln!(out, "# {}", m.title);
    let date = m.created_at.get(..16).unwrap_or(&m.created_at).replace('T', " ");
    let _ = writeln!(
        out,
        "Recorded {date} UTC, {}, {}, {w}x{h}, {} mode.\n",
        clock(m.duration_ms),
        m.recorder.os,
        serde_json::to_value(m.mode).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
    );

    let sheet = m.contact_sheet.as_deref().filter(|c| bundle_dir.join(c).is_file());
    match sheet {
        Some(c) => {
            let _ = write!(out, "Open {c} first, then the frames in the table below.");
        }
        None if !m.frames.is_empty() => {
            let _ = write!(out, "Open the frames in the table below first.");
        }
        None => {
            let _ = write!(out, "Read the table below first, then {}.", m.video.file);
        }
    }
    let _ = writeln!(
        out,
        " Times are m:ss (and ms) into {}. Coordinates are pixels in the {w}x{h} frame images, origin top left.\n",
        m.video.file
    );

    if let Some(c) = &m.screenshot_cadence {
        let name = serde_json::to_value(c.name).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        let kept = m.frames.iter().filter(|f| f.reason == FrameReason::SceneChange).count();
        let _ = write!(out, "Screenshot cadence: {name}, checked every {} s. ", seconds(c.interval_ms));
        let _ = match (kept, c.changes_found) {
            (_, 0) => writeln!(out, "No scene changes found.\n"),
            (k, n) if k as u32 == n => writeln!(out, "Every scene change found has a frame ({n}).\n"),
            (k, n) => writeln!(out, "{k} of {n} scene changes {} a frame. The others are only in {}.\n", if k == 1 { "has" } else { "have" }, m.video.file),
        };
    }
    if !t.speakers.is_empty() {
        let who: Vec<String> = t.speakers.iter().map(|s| format!("{} (`{}`)", s.label, s.id)).collect();
        let _ = writeln!(out, "Speakers: {}.", who.join(", "));
    }
    for imp in &m.imports {
        let conf = match imp.confidence {
            crate::model::Confidence::High => "high",
            crate::model::Confidence::Low => "low",
        };
        let _ = writeln!(
            out,
            "Imported transcript: {} ({}), offset {:+} ms, {} words matched, {conf} confidence.",
            imp.file, imp.format, imp.offset_ms, imp.matched_words
        );
    }
    if !t.speakers.is_empty() || !m.imports.is_empty() {
        out.push('\n');
    }

    let mut rows: Vec<Row> = t
        .segments
        .iter()
        .map(|s| Row {
            t: s.start_ms,
            who: t.speaker_label(&s.speaker).to_owned(),
            said: format!("\"{}\"", s.text.trim()),
            drew: vec![],
            frames: vec![],
        })
        .collect();
    let seg_of = |at: u64| t.segments.iter().position(|s| s.start_ms <= at && at <= s.end_ms);

    let mut extra: Vec<Row> = vec![];
    for a in &m.annotations {
        let d = describe_annotation(a);
        match seg_of(a.t()) {
            Some(i) => rows[i].drew.push(d),
            None => extra.push(Row { t: a.t(), who: String::new(), said: String::new(), drew: vec![d], frames: vec![] }),
        }
    }
    for f in &m.frames {
        let label = frame_label(f);
        match seg_of(f.t) {
            Some(i) => rows[i].frames.push(label),
            None => match extra.iter_mut().find(|r| r.t == f.t) {
                Some(r) => r.frames.push(label),
                None => extra.push(Row { t: f.t, who: String::new(), said: String::new(), drew: vec![], frames: vec![label] }),
            },
        }
    }
    rows.extend(extra);
    rows.sort_by_key(|r| r.t);

    out.push_str("| Time | Who | Said | Drew | Frame |\n|---|---|---|---|---|\n");
    for r in &rows {
        let _ = writeln!(
            out,
            "| {} ({} ms) | {} | {} | {} | {} |",
            clock(r.t),
            r.t,
            cell(&r.who),
            cell(&r.said),
            cell(&r.drew.join("; ")),
            cell(&r.frames.join(", ")),
        );
    }

    let marks: Vec<&Annotation> = m.annotations.iter().filter(|a| matches!(a, Annotation::Mark { .. })).collect();
    if !marks.is_empty() {
        out.push_str("\n## Marks\n\n");
        for a in marks {
            let _ = writeln!(out, "- {} ({} ms): {}", clock(a.t()), a.t(), describe_annotation(a));
        }
    }

    out.push_str("\nFull transcript: ");
    out.push_str(&m.transcript.file);
    if let Some(c) = &m.captions {
        let _ = write!(out, ". Captions: {c}");
    }
    out.push_str(". Machine-readable record: manifest.json.\n");
    if let Some(a) = m.annotations.iter().find(|a| crop_area(a, &m.video).is_some()) {
        let (rec, id) = (&m.id, a.id());
        let _ = writeln!(
            out,
            "\nIf `showtell` is installed, `showtell marks {rec}` prints each drawing and mark with the words around it, and `showtell frames {rec}@{id} --crop` a picture of only what {id} points at, at full size."
        );
    }
    out
}

fn frame_label(f: &Frame) -> String {
    format!("{} ({} at {}, {} ms)", f.file, f.reason.label(), clock(f.t), f.t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CadenceName, FrameReason, ScreenshotCadence};

    #[test]
    fn scene_changes_are_listed_with_their_time_and_reason() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles/walkthrough.showtell");
        let (mut m, t) = crate::bundle::read_bundle(&dir).unwrap();
        assert!(!render_readme(&m, &t, &dir).contains("scene change"), "a bundle from before the cadence says nothing about it");
        m.frames[2].reason = FrameReason::SceneChange;
        m.frames[2].t = 12_500;
        m.screenshot_cadence = Some(ScreenshotCadence { name: CadenceName::Balanced, interval_ms: 500, changes_found: 7 });
        let readme = render_readme(&m, &t, &dir);
        assert!(readme.contains("frames/f03.png (scene change at 0:12, 12500 ms)"), "{readme}");
        assert!(readme.contains("Screenshot cadence: balanced, checked every 0.5 s. 1 of 7 scene changes has a frame."), "{readme}");
    }

    #[test]
    fn the_readme_names_the_commands_when_something_has_a_place_on_screen() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles/meeting.showtell");
        let (mut m, t) = crate::bundle::read_bundle(&dir).unwrap();
        let readme = render_readme(&m, &t, &dir);
        assert!(readme.contains(&format!("`showtell marks {0}`", m.id)) && readme.contains(&format!("`showtell frames {0}@a1 --crop`", m.id)), "{readme}");
        m.annotations.retain(|a| a.id() == "m1");
        assert_eq!(m.annotations.len(), 1, "a mark set from the keyboard, with no place");
        assert!(!render_readme(&m, &t, &dir).contains("--crop"), "nothing to crop");
    }
}
