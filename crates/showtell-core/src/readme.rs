use std::fmt::Write;
use std::path::Path;

use crate::cadence::seconds;
use crate::crop::crop_area;
use crate::keyframes::REQUEST_WORDS_MS;
use crate::model::{Annotation, Frame, FrameReason, Manifest, MouseButton, Ms, Step, TrackId, Transcript};
use crate::slice::Line;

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

/// What the recording lacks and why, a sentence each: a device that was not recorded, and a transcript that
/// failed. Its readers then know that silence is not the user saying nothing.
pub fn gaps(m: &Manifest) -> Vec<String> {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').to_owned();
    let mut out: Vec<String> = m
        .audio
        .tracks
        .iter()
        .filter_map(|a| {
            let device = match a.id {
                TrackId::Mic => "mic",
                TrackId::System => "system",
                TrackId::Import => "imported",
            };
            Some(format!("No {device} audio: {}.", one_line(a.missing.as_deref()?)))
        })
        .collect();
    if let Some(why) = &m.transcript.error {
        out.push(format!("No transcript: transcription failed ({}). Processing the recording again fills it in.", one_line(why)));
    }
    out
}

/// Clicks this close together in time and place are one double click, or one run of clicks.
const CLICK_RUN_MS: Ms = 500;
const CLICK_RUN_PX: i32 = 4;

/// The repro steps as lines a reader follows, each with its time: `in front: Firefox, "Login"` and
/// `clicked (1180, 36) in Firefox, "Login"`. Quick clicks on one spot are one line.
pub fn step_lines(steps: &[Step]) -> Vec<(Ms, String)> {
    let mut out: Vec<(Ms, String)> = vec![];
    let mut i = 0;
    while i < steps.len() {
        match &steps[i] {
            Step::Focus { t, app, title } => out.push((*t, format!("in front: {}", window(Some(app), title.as_deref())))),
            Step::Click { t, button, at, app, title } => {
                let mut n = 1;
                while let Some(Step::Click { t: next, button: b, at: a, .. }) = steps.get(i + n) {
                    let last = steps[i + n - 1].t();
                    if b != button || next - last > CLICK_RUN_MS || (a[0] - at[0]).abs() > CLICK_RUN_PX || (a[1] - at[1]).abs() > CLICK_RUN_PX {
                        break;
                    }
                    n += 1;
                }
                let name = match button {
                    MouseButton::Left => "",
                    MouseButton::Middle => "middle-",
                    MouseButton::Right => "right-",
                    MouseButton::Back => "back-button-",
                    MouseButton::Forward => "forward-button-",
                };
                let [x, y] = at;
                let mut line = match n {
                    1 => format!("{name}clicked ({x}, {y})"),
                    2 => format!("{name}double-clicked ({x}, {y})"),
                    n => format!("{name}clicked ({x}, {y}) {n} times"),
                };
                if app.is_some() || title.is_some() {
                    let _ = write!(line, " in {}", window(app.as_deref(), title.as_deref()));
                }
                out.push((*t, line));
                i += n - 1;
            }
        }
        i += 1;
    }
    out
}

/// `Firefox, "Login"`, with what is known of the two.
fn window(app: Option<&str>, title: Option<&str>) -> String {
    let title = title.filter(|t| !t.is_empty()).map(|t| format!("\"{}\"", t.replace('"', "'")));
    [app.filter(|a| !a.is_empty()).map(str::to_owned), title].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// One drawing group with what the speaker said around it and the pictures that show it. A
/// recording made before request pictures were kept has no requests, and its readers get the
/// timeline as before.
pub struct Request<'a> {
    pub frame: &'a Frame,
    pub drawn: Vec<&'a Annotation>,
    /// When the last of it was finished.
    pub t: Ms,
    /// What was said from `REQUEST_WORDS_MS` before the first of it began to as long after the last.
    pub said: Vec<Line>,
}

pub fn requests<'a>(m: &'a Manifest, t: &Transcript) -> Vec<Request<'a>> {
    if !m.frames.iter().any(|f| f.crop_file.is_some() || f.before_file.is_some()) {
        return vec![];
    }
    every_request(m, t)
}

/// Every drawing group as a request, also in a recording made before request pictures were kept, whose
/// requests have only their frame.
pub fn every_request<'a>(m: &'a Manifest, t: &Transcript) -> Vec<Request<'a>> {
    let mut out = vec![];
    for frame in m.frames.iter().filter(|f| !f.annotations.is_empty()) {
        let drawn: Vec<&Annotation> = frame.annotations.iter().filter_map(|id| m.annotations.iter().find(|a| a.id() == id)).collect();
        let begun = drawn.iter().map(|a| a.stroke().map_or(a.t(), |s| s.t_start)).min();
        let (Some(begun), Some(done)) = (begun, drawn.iter().map(|a| a.t()).max()) else { continue };
        let said = t.slice(begun.saturating_sub(REQUEST_WORDS_MS), done + REQUEST_WORDS_MS, &[]).lines();
        out.push(Request { frame, drawn, t: done, said });
    }
    out.sort_by_key(|r| r.t);
    out
}

impl Request<'_> {
    /// The block a reader gets, numbered `n`. `path` turns a file of the bundle into what the reader opens.
    pub fn text(&self, n: usize, t: &Transcript, path: &dyn Fn(&str) -> String) -> String {
        let mut out = format!("### Request {n}, {} ({} ms)\nDrew: {}\n", clock(self.t), self.t, self.drawn.iter().map(|a| describe_annotation(a)).collect::<Vec<_>>().join("; "));
        if self.said.is_empty() {
            out.push_str("Said: nothing within 2 s\n");
        }
        for (i, l) in self.said.iter().enumerate() {
            let _ = writeln!(out, "{} {} {}: \"{}\"", if i == 0 { "Said:" } else { "     " }, clock(l.start_ms), t.speaker_label(&l.speaker), l.text);
        }
        let f = self.frame;
        let mut look: Vec<String> = vec![];
        if let (Some(file), Some([x, y, w, h])) = (&f.crop_file, f.crop) {
            look.push(format!("close-up {} ({w}x{h} at ({x}, {y}) of the frame)", path(file)));
        }
        if let Some(file) = &f.before_file {
            look.push(format!("before it was drawn {}", path(file)));
        }
        look.push(format!("frame {}", path(&f.file)));
        let _ = writeln!(out, "Look at: {}", look.join("; "));
        out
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

    let source = m.source.as_ref().map(|s| (s.app.as_deref(), s.title.as_deref())).filter(|(app, title)| app.is_some() || title.is_some());
    if let Some((app, title)) = source {
        let named: Vec<String> = [app.map(str::to_owned), title.map(|t| format!("window \"{}\"", t.replace('"', "'")))].into_iter().flatten().collect();
        let _ = writeln!(out, "Captured: {}.", named.join(", "));
    }
    let models: Vec<&str> = t.tracks.iter().filter_map(|k| k.model.as_deref()).collect();
    let language = if t.language.is_empty() || t.language == "und" { "not known".to_owned() } else { t.language.clone() };
    let _ = match models.first() {
        Some(model) => writeln!(out, "Transcript language: {language} ({model})."),
        None => writeln!(out, "Transcript language: {language}."),
    };
    for gap in gaps(m) {
        let _ = writeln!(out, "{gap}");
    }
    out.push('\n');

    let reqs = requests(m, t);
    let sheet = m.contact_sheet.as_deref().filter(|c| bundle_dir.join(c).is_file());
    match sheet {
        _ if !reqs.is_empty() => {
            let _ = write!(out, "Read the requests below first: each ties a drawing or mark to the words said around it and to its pictures.");
            if let Some(c) = sheet {
                let _ = write!(out, " {c} has every frame in one image.");
            }
        }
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

    if !reqs.is_empty() {
        out.push_str("## Requests\n\n");
        for (i, r) in reqs.iter().enumerate() {
            out.push_str(&r.text(i + 1, t, &|file| file.to_owned()));
            out.push('\n');
        }
    }
    if !m.steps.is_empty() || m.steps_note.is_some() {
        out.push_str("## Steps\n\nThe app in front and each click, as recorded. Keys typed are never recorded.\n\n");
        for (at, line) in step_lines(&m.steps) {
            let _ = writeln!(out, "- {} ({at} ms) {line}", clock(at));
        }
        if let Some(note) = &m.steps_note {
            let _ = writeln!(out, "\n{note}");
        }
        out.push('\n');
    }
    if !reqs.is_empty() || !m.steps.is_empty() || m.steps_note.is_some() {
        out.push_str("## Timeline\n\n");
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
        // A request has the details, so the timeline only says what was drawn.
        let d = if reqs.is_empty() { describe_annotation(a) } else { format!("{} {}", a.kind(), a.id()) };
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
    let why: Vec<&str> = std::iter::once(f.reason).chain(f.also.iter().copied()).map(FrameReason::label).collect();
    format!("{} ({} at {}, {} ms)", f.file, why.join(" + "), clock(f.t), f.t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CadenceName, FrameReason, MouseButton, ScreenshotCadence, Step};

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

    /// The walkthrough fixture as processing now makes it: a close-up and a picture from before for each drawing.
    fn with_requests() -> (Manifest, Transcript, std::path::PathBuf) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles/walkthrough.showtell");
        let (mut m, t) = crate::bundle::read_bundle(&dir).unwrap();
        for f in m.frames.iter_mut().filter(|f| !f.annotations.is_empty()) {
            let video = m.video.clone();
            let group: Vec<&Annotation> = f.annotations.iter().filter_map(|id| m.annotations.iter().find(|a| a.id() == id)).collect();
            f.crop = crate::crop::crop_union(&group, &video);
            f.crop_file = f.crop.map(|_| format!("frames/{}.crop.png", f.annotations[0]));
            f.before_file = crate::keyframes::before_time(&group).map(|_| format!("frames/{}.before.png", f.annotations[0]));
        }
        (m, t, dir)
    }

    #[test]
    fn each_drawing_group_is_a_request_with_its_words_and_pictures() {
        let (mut m, t, dir) = with_requests();
        m.source.as_mut().unwrap().app = Some("Firefox".into());
        m.source.as_mut().unwrap().title = Some("Login - \"Acme\"".into());
        let readme = render_readme(&m, &t, &dir);
        let requests: Vec<&str> = readme.lines().filter(|l| l.starts_with("### Request")).collect();
        assert_eq!(requests, ["### Request 1, 0:05 (5900 ms)", "### Request 2, 0:09 (9600 ms)", "### Request 3, 0:14 (14700 ms)", "### Request 4, 0:19 (19700 ms)"]);
        assert!(readme.contains("### Request 1, 0:05 (5900 ms)\nDrew: box a1 at (1112, 10), 136x52\nSaid: "), "{readme}");
        assert!(readme.contains("Look at: close-up frames/a1.crop.png (232x126 at (1048, 0) of the frame); before it was drawn frames/a1.before.png; frame frames/f02.png\n"), "{readme}");
        assert!(readme.contains("Look at: close-up frames/m1.crop.png (260x196 at (1020, 0) of the frame); frame frames/f03.png\n"), "a mark was not drawn, so nothing is before it: {readme}");
        let last = readme.split("### Request 4").nth(1).unwrap();
        assert!(last.contains("Drew: spotlight a3 around (150, 590), 980x68; ink a4 (highlighter) over (170, 650), 400x14"), "two drawings, one request: {last}");
        assert!(last.contains("frames/a3.crop.png") && last.contains("frames/a3.before.png"), "named for the first of them: {last}");
        let said = readme.split("### Request 2").nth(1).unwrap().lines().find(|l| l.starts_with("Said:")).unwrap();
        assert!(said.starts_with("Said: 0:07 You: \"") && said.contains("button slides under the search field"), "words from 2 s either side, quoted with who and when: {said}");

        assert!(!readme.contains("## Marks"), "the marks are in the requests and the timeline");
        assert!(readme.contains("| box a1; arrow a2; spotlight a3; ink a4; mark m1 |"), "the timeline names what was drawn, and the requests describe it: {readme}");
        assert!(!readme.split("## Timeline").nth(1).unwrap().contains("at (1112, 10)"), "described once");
        assert!(readme.contains("Captured: Firefox, window \"Login - 'Acme'\".\nTranscript language: en (parakeet-tdt-0.6b-v3)."), "{readme}");
    }

    fn click(t: Ms, button: MouseButton, at: [i32; 2], app: Option<&str>, title: Option<&str>) -> Step {
        Step::Click { t, button, at, app: app.map(Into::into), title: title.map(Into::into) }
    }

    #[test]
    fn clicks_and_the_app_in_front_are_steps_to_follow() {
        let (mut m, t, dir) = with_requests();
        let (firefox, login) = (Some("Firefox"), Some("Login · Acme"));
        m.steps = vec![
            Step::Focus { t: 0, app: "Firefox".into(), title: login.map(Into::into) },
            click(7_120, MouseButton::Left, [1180, 36], firefox, login),
            click(9_000, MouseButton::Left, [600, 400], firefox, login),
            click(9_180, MouseButton::Left, [602, 401], firefox, login),
            click(10_000, MouseButton::Left, [600, 400], firefox, login),
            Step::Focus { t: 12_000, app: "Terminal".into(), title: Some("vim \"notes\"".into()) },
            click(13_000, MouseButton::Right, [100, 200], Some("Terminal"), None),
            click(14_000, MouseButton::Left, [50, 50], None, None),
            click(14_100, MouseButton::Left, [50, 50], None, None),
            click(14_200, MouseButton::Left, [50, 50], None, None),
            click(15_000, MouseButton::Back, [5, 5], firefox, None),
        ];
        let readme = render_readme(&m, &t, &dir);
        let (requests, rest) = readme.split_once("## Steps\n\n").expect("a steps section");
        assert!(requests.contains("## Requests"), "the requests come first: {readme}");
        let (steps, timeline) = rest.split_once("## Timeline\n\n").expect("then the timeline under its heading");
        assert_eq!(
            steps,
            "The app in front and each click, as recorded. Keys typed are never recorded.\n\n\
             - 0:00 (0 ms) in front: Firefox, \"Login · Acme\"\n\
             - 0:07 (7120 ms) clicked (1180, 36) in Firefox, \"Login · Acme\"\n\
             - 0:09 (9000 ms) double-clicked (600, 400) in Firefox, \"Login · Acme\"\n\
             - 0:10 (10000 ms) clicked (600, 400) in Firefox, \"Login · Acme\"\n\
             - 0:12 (12000 ms) in front: Terminal, \"vim 'notes'\"\n\
             - 0:13 (13000 ms) right-clicked (100, 200) in Terminal\n\
             - 0:14 (14000 ms) clicked (50, 50) 3 times\n\
             - 0:15 (15000 ms) back-button-clicked (5, 5) in Firefox\n\n"
        );
        assert!(timeline.starts_with("| Time | Who | Said | Drew | Frame |"), "{timeline}");
    }

    #[test]
    fn steps_that_could_not_be_recorded_say_why() {
        let (mut m, t, dir) = with_requests();
        m.steps = vec![Step::Focus { t: 0, app: "Safari".into(), title: None }];
        m.steps_note = Some("Clicks are not recorded, because macOS does not let showtell watch the mouse.".into());
        let readme = render_readme(&m, &t, &dir);
        assert!(readme.contains("- 0:00 (0 ms) in front: Safari\n\nClicks are not recorded, because macOS does not let showtell watch the mouse.\n\n## Timeline"), "{readme}");
    }

    #[test]
    fn a_recording_made_before_request_pictures_reads_as_it_did() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles/walkthrough.showtell");
        let (m, t) = crate::bundle::read_bundle(&dir).unwrap();
        assert!(requests(&m, &t).is_empty());
        let readme = render_readme(&m, &t, &dir);
        assert!(!readme.contains("### Request") && !readme.contains("## Marks"), "{readme}");
        assert!(!readme.contains("## Steps") && !readme.contains("## Timeline"), "a recording without steps has none: {readme}");
        assert!(readme.contains("box a1 at (1112, 10), 136x52; arrow a2 from (900, 260) to (1120, 60)"), "the table still has the details: {readme}");
    }

    #[test]
    fn a_recording_without_mic_audio_or_a_transcript_says_why() {
        let (mut m, _, dir) = with_requests();
        let t = Transcript::empty("und");
        m.audio.tracks[0].missing = Some("the microphone \"USB Audio\" is not connected, from 0:04 to 0:21".into());
        m.transcript.error = Some("load parakeet.gguf:\n  No such file or directory.".into());
        let readme = render_readme(&m, &t, &dir);
        assert!(
            readme.contains("Transcript language: not known.\nNo mic audio: the microphone \"USB Audio\" is not connected, from 0:04 to 0:21.\nNo transcript: transcription failed (load parakeet.gguf: No such file or directory). Processing the recording again fills it in.\n\n"),
            "{readme}"
        );
        assert!(readme.contains("### Request 1, 0:05 (5900 ms)\nDrew: box a1 at (1112, 10), 136x52\nSaid: nothing within 2 s\n"), "the drawings are all there: {readme}");
        let (m, t) = crate::bundle::read_bundle(&dir).unwrap();
        let readme = render_readme(&m, &t, &dir);
        assert!(gaps(&m).is_empty() && !readme.contains("No mic audio") && !readme.contains("No transcript"), "a recording with everything has nothing to say about it");
    }

    #[test]
    fn a_frame_kept_for_two_reasons_says_both_and_the_language_is_not_made_up() {
        let (mut m, mut t, dir) = with_requests();
        m.frames[0].also = vec![FrameReason::End];
        t.language = "und".into();
        t.tracks.clear();
        let readme = render_readme(&m, &t, &dir);
        assert!(readme.contains("frames/f01.png (start + end at 0:00, 500 ms)"), "{readme}");
        assert!(readme.contains("Transcript language: not known.\n"), "{readme}");
    }
}
