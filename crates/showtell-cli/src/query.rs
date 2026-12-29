//! The read commands agents use: find a recording, then print the part they need. Text output is
//! meant for an agent's context, so it is short and every path in it is absolute. A whole recording
//! names its frames folder once and then only file names. `--json` prints the `library` types.

use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;

use showtell_core::library::{library_dir, reasons, said_around, Filter, FrameRow, Library, Listing, MarkRow, Moment, Named, QueryError, Recording};
use showtell_core::readme::{clock, describe_annotation, gaps, requests, step_lines};
use showtell_core::slice::Line;
use showtell_core::timecode::{format_time, parse_span, parse_time};
use showtell_core::{captions, keyframes::WORDS_AROUND_MS, Annotation, Mode, Speaker, Transcript};

use crate::exact_frame::{crop_at, frame_at, frames_near};

const POLL: Duration = Duration::from_secs(1);
/// Takes the place of a recording in `--after` when there was none yet.
const NONE: &str = "none";
/// How many more new recordings `latest` names.
const NAMED: usize = 5;
/// About ten minutes of talk. Past this, `show` leaves out speech with no drawing, mark or frame.
const SHOW_ALL_WORDS: usize = 1500;

#[derive(Subcommand)]
pub enum Query {
    /// List recordings, newest first.
    List(ListArgs),
    /// Show the newest recording, or wait for the next one.
    Latest(LatestArgs),
    /// Show a recording: what was said, drawn and marked, and its key frames. With a moment, show
    /// only that moment.
    Show {
        #[command(flatten)]
        of: Of,
        /// Print the manifest as JSON, with absolute paths.
        #[arg(long)]
        json: bool,
    },
    /// Print what was said, or the part between two times.
    Transcript(TranscriptArgs),
    /// List drawings and marks, each with the words around it and the frame that shows it.
    Marks(MarksArgs),
    /// Print key frame paths, or the frame at a time.
    Frames(FramesArgs),
    /// Find where a word or phrase was said, in every recording.
    Search(SearchArgs),
}

#[derive(Args)]
pub struct Of {
    /// `latest`, an id or the start of one, a folder name, or a path. Add `@` and a time, or the id
    /// of a drawing, mark or key frame, to name a moment: `latest@0:09.6`, `latest@a1`.
    #[arg(value_name = "RECORDING[@MOMENT]")]
    recording: String,
}

#[derive(Args)]
pub struct ListArgs {
    #[arg(long)]
    mode: Option<ModeArg>,
    /// Only recordings made in the last while, such as 30m, 12h or 7d.
    #[arg(long, value_name = "AGE", value_parser = parse_span)]
    since: Option<u64>,
    #[arg(long, default_value_t = 20)]
    limit: usize,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct LatestArgs {
    #[arg(long)]
    mode: Option<ModeArg>,
    /// Print the manifest as JSON, with absolute paths.
    #[arg(long, conflicts_with = "path")]
    json: bool,
    /// Print only the path of the recording's folder.
    #[arg(long)]
    path: bool,
    /// Wait for the next recording to be ready.
    #[arg(long)]
    wait: bool,
    /// How long to wait.
    #[arg(long, value_name = "LENGTH", value_parser = parse_span, default_value = "10m", requires = "wait")]
    timeout: u64,
    /// Only a recording that finished after this one, or `none` for any. With `--wait`, one that is
    /// already there counts.
    #[arg(long, value_name = "RECORDING")]
    after: Option<String>,
}

#[derive(Args)]
pub struct TranscriptArgs {
    #[command(flatten)]
    of: Of,
    /// Start here: m:ss, h:mm:ss or milliseconds. A moment in the recording covers 4 s either side.
    #[arg(long, value_name = "TIME", value_parser = parse_time)]
    from: Option<u64>,
    #[arg(long, value_name = "TIME", value_parser = parse_time)]
    to: Option<u64>,
    /// Only this speaker, by id or name. Repeat for more.
    #[arg(long)]
    speaker: Vec<String>,
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
    /// The same as `--format json`.
    #[arg(long, conflicts_with = "format")]
    json: bool,
}

#[derive(Args)]
pub struct MarksArgs {
    #[command(flatten)]
    of: Of,
    /// Only this kind. Repeat for more.
    #[arg(long, value_parser = ["box", "arrow", "spotlight", "ink", "mark"])]
    kind: Vec<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct FramesArgs {
    #[command(flatten)]
    of: Of,
    /// The frame at this time: the nearest key frame within 2 s, or else the exact frame, extracted
    /// from the video. The same as naming a moment in the recording.
    #[arg(long, value_name = "TIME", value_parser = parse_time)]
    near: Option<u64>,
    /// Also every key frame within this much of the time, such as 5s.
    #[arg(long, value_name = "LENGTH", value_parser = parse_time)]
    window: Option<u64>,
    /// Extract the exact frame even when a key frame is near.
    #[arg(long)]
    exact: bool,
    /// Only the area around the drawing or mark named after the @, cut from the video at full size.
    #[arg(long, conflicts_with_all = ["near", "window"])]
    crop: bool,
    /// Print only the paths.
    #[arg(long, conflicts_with = "json")]
    path: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct SearchArgs {
    /// Case and punctuation do not matter.
    query: String,
    /// Only this speaker, by id or name. Repeat for more.
    #[arg(long)]
    speaker: Vec<String>,
    #[arg(long, default_value_t = 20)]
    limit: usize,
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ModeArg {
    Walkthrough,
    Meeting,
    Import,
}

impl From<ModeArg> for Mode {
    fn from(m: ModeArg) -> Mode {
        match m {
            ModeArg::Walkthrough => Mode::Walkthrough,
            ModeArg::Meeting => Mode::Meeting,
            ModeArg::Import => Mode::Import,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
    Vtt,
    Srt,
}

#[derive(Serialize)]
pub struct TranscriptSlice {
    id: String,
    /// `transcript.json`, which has the word times if there are any.
    path: std::path::PathBuf,
    speakers: Vec<Speaker>,
    segments: Vec<Line>,
}

#[derive(Serialize)]
pub struct MomentView {
    id: String,
    title: String,
    path: std::path::PathBuf,
    t_ms: u64,
    frame: FrameRow,
    marks: Vec<Annotation>,
    said: Vec<Line>,
}

pub fn run(q: Query) -> Result<ExitCode> {
    let lib = Library::open(&library_dir());
    answer(match q {
        Query::List(a) => list(&lib, a),
        Query::Latest(a) => latest(&lib, a),
        Query::Show { of, json } => show(&lib, &of, json),
        Query::Transcript(a) => transcript(&lib, a),
        Query::Marks(a) => marks(&lib, a),
        Query::Frames(a) => frames(&lib, a),
        Query::Search(a) => search(&lib, a),
    })
}

/// Prints a command's answer. 0 for an answer, 1 when nothing was found, 2 for bad usage, 3 for an invalid bundle.
pub fn answer(answer: Result<String>) -> Result<ExitCode> {
    match answer {
        // A reader such as `head` may close the pipe early, which is not an error.
        Ok(text) => match std::io::stdout().write_all(text.as_bytes()) {
            Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
            _ => Ok(ExitCode::SUCCESS),
        },
        Err(e) => Ok(failed(e)),
    }
}

/// Says what went wrong, and exits 2 for bad usage, 3 for an invalid bundle and 1 for the rest.
pub fn failed(e: anyhow::Error) -> ExitCode {
    eprintln!("error: {e:#}");
    ExitCode::from(match e.downcast_ref::<QueryError>() {
        Some(QueryError::Usage(_)) => 2,
        Some(QueryError::Invalid(_)) => 3,
        _ => 1,
    })
}

pub fn usage(message: &str) -> anyhow::Error {
    QueryError::Usage(message.into()).into()
}

fn list(lib: &Library, a: ListArgs) -> Result<String> {
    let found = lib.summaries(&Filter { mode: a.mode.map(Mode::from), max_age_ms: a.since, title: None }, a.limit);
    warn_skipped(&found.skipped);
    if found.total == 0 {
        eprintln!("no recordings match in {}", lib.root().display());
    }
    if found.total > a.limit {
        eprintln!("showing {} of {} recordings; use --limit for more", a.limit, found.total);
    }
    if a.json {
        return json_rows(&found.rows);
    }
    let mut out = String::new();
    for s in found.rows {
        let who: Vec<&str> = s.speakers.iter().map(|s| s.label.as_str()).collect();
        let marks = if s.marks == 1 { "1 mark".to_owned() } else { format!("{} marks", s.marks) };
        let _ = writeln!(out, "{}  {}  {}  {}  {marks}  {}  {}", s.id, made(&s.created_at), clock(s.duration_ms), name(&s.mode), who.join(", "), s.title);
    }
    Ok(out)
}

fn latest(lib: &Library, a: LatestArgs) -> Result<String> {
    let mode = a.mode.map(Mode::from);
    let rec = if a.wait || a.after.is_some() {
        let again = |last: &str| {
            let mode = mode.map(|m| format!(" --mode {}", name(&m))).unwrap_or_default();
            format!("run: showtell latest --wait{mode} --after {last}")
        };
        let arrived = next(lib, a.after.as_deref(), a.wait, a.timeout, mode, again, warn_skipped)?;
        also_new(&arrived.also_new);
        arrived.rec
    } else {
        read(lib.latest(mode)?).0
    };
    if a.path {
        return Ok(format!("{}\n", rec.dir.display()));
    }
    show_whole(&rec, a.json)
}

/// The newest recording that finished after one or while waiting.
pub struct Arrived {
    pub rec: Recording,
    /// The others that are as new as `rec`.
    pub also_new: Vec<Recording>,
}

/// The newest of the recordings that finished after `after`, or `none` or nothing for any, or that
/// finish while it waits up to `timeout_ms`. Without `wait`, one that is not there yet is an error.
/// `again` says how to ask once more, from the id of the last recording, when the wait runs out.
/// `warn` is given the recordings that could not be read, as soon as they are known.
pub fn next(lib: &Library, after: Option<&str>, wait: bool, timeout_ms: u64, mode: Option<Mode>, again: impl Fn(&str) -> String, mut warn: impl FnMut(&[QueryError])) -> Result<Arrived> {
    // Looked at first, so that whatever finishes from here on is new.
    let seen = lib.finished()?;
    let after_rec = match after {
        None | Some(NONE) => None,
        Some(r) => {
            let named = lib.find(r)?;
            warn(&named.skipped);
            Some(named.rec)
        }
    };
    let mut found = if after.is_some() { lib.recordings() } else { Listing::default() };
    found.keep(mode, after_rec.as_ref());
    if found.recordings.is_empty() && !wait {
        return Err(reasons(found.skipped).into_iter().next().unwrap_or_else(|| lib.none_found(mode, after_rec.as_ref())).into());
    }
    // These do not end the wait, or the command that resumes one would end at them every time.
    warn(&reasons(std::mem::take(&mut found.skipped)));
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut unreadable = false;
    while found.recordings.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        let broken = !found.skipped.is_empty();
        // One that is being copied into the library may be whole a moment later.
        if left.is_zero() || broken && unreadable {
            let all = lib.recordings();
            let last = all.last_finished().map_or(NONE, |r| &r.manifest.id);
            let again = format!("to keep waiting without missing one, {}", again(last));
            return Err(match reasons(found.skipped).first() {
                Some(why) => QueryError::Invalid(format!("the next recording cannot be read: {why}; {again}")),
                None => QueryError::NotFound(format!("no new recording after waiting {}; {again}", clock(timeout_ms))),
            }
            .into());
        }
        unreadable = broken;
        std::thread::sleep(left.min(POLL));
        found = lib.finished_since(&seen);
        found.keep(mode, None);
    }
    warn(&reasons(found.skipped));
    let rec = found.recordings.remove(0);
    Ok(Arrived { rec, also_new: found.recordings })
}

/// Takes what a reference named, once it has said which newer recordings were skipped.
pub fn read(named: Named) -> (Recording, Option<Moment>) {
    warn_skipped(&named.skipped);
    (named.rec, named.at)
}

/// Names the recordings that are as new as the one shown.
fn also_new(others: &[Recording]) {
    let ids: Vec<&str> = others.iter().take(NAMED).map(|r| r.manifest.id.as_str()).collect();
    let more = others.len() - ids.len();
    if !ids.is_empty() {
        eprintln!("also new: {}{}", ids.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() });
    }
}

fn show(lib: &Library, of: &Of, json: bool) -> Result<String> {
    match read(lib.resolve(&of.recording)?) {
        (rec, None) => show_whole(&rec, json),
        (rec, Some(at)) => show_moment(&rec, &at, json),
    }
}

pub fn show_whole(rec: &Recording, json: bool) -> Result<String> {
    let m = &rec.manifest;
    if json {
        return Ok(serde_json::to_string(&rec.absolute_manifest())? + "\n");
    }
    let t = rec.transcript()?;
    let frames: Vec<FrameRow> = m.frames.iter().map(|f| rec.key_frame_row(f, &t)).collect();
    let mut said = t.lines();
    let total = said.len();
    if said.iter().map(|l| l.text.split_whitespace().count()).sum::<usize>() > SHOW_ALL_WORDS {
        let times: Vec<u64> = m.annotations.iter().map(Annotation::t).chain(m.frames.iter().map(|f| f.t)).collect();
        said.retain(|l| times.iter().any(|&at| l.start_ms <= at && at <= l.end_ms));
    }

    let id = &m.id;
    let mut out = format!("# {}\nRecording {id}, {}, {}, {}\n", m.title, clock(m.duration_ms), name(&m.mode), made(&m.created_at));
    for gap in gaps(m) {
        let _ = writeln!(out, "{gap}");
    }
    if let Some(title) = m.source.as_ref().and_then(|s| s.title.as_ref()) {
        let _ = writeln!(out, "Window: {title}");
    }
    let _ = writeln!(out, "Folder: {}", rec.dir.display());
    let frames_dir = frames.first().and_then(|f| f.path.parent());
    if let Some(dir) = frames_dir {
        let _ = writeln!(out, "Frame files are in: {}", dir.display());
    }
    if let Some(sheet) = &m.contact_sheet {
        let _ = writeln!(out, "All frames in one image: {}", rec.dir.join(sheet).display());
    }
    let example = m.annotations.first().map(Annotation::id).or(m.frames.first().map(|f| f.id.as_str())).unwrap_or("0:00");
    let _ = writeln!(out, "Positions are pixels in the {}x{} frames. For one moment: showtell show {id}@{example} (or @m:ss)", m.video.width, m.video.height);
    if said.len() < total {
        let _ = writeln!(out, "Only the {} of {total} lines of speech with something to see are here. For all: showtell transcript {id}", said.len());
    }
    if let Some(note) = &m.steps_note {
        let _ = writeln!(out, "{note}");
    }
    let steps = step_lines(&m.steps).into_iter().map(|(at, line)| (at, format!("{} {line}", format_time(at))));
    let asked = requests(m, &t);
    if asked.is_empty() {
        return Ok(out + "\n" + &timeline(&m.annotations, &frames, |f| frame_text(f, None, frames_dir), &said, &t, steps));
    }
    // The requests have the drawings, marks and the frames that show them, so the timeline has the rest.
    out.push_str("\n## Requests\n\n");
    for (i, r) in asked.iter().enumerate() {
        out += &r.text(i + 1, &t, &|file| rec.dir.join(file).display().to_string());
        out.push('\n');
    }
    let bare: Vec<&FrameRow> = frames.iter().filter(|f| f.annotations.is_empty()).collect();
    let rows: Vec<(u64, String)> = said.iter().map(|l| (l.start_ms, line_text(l, &t))).chain(bare.iter().map(|f| (f.t_ms, format!("{} frame {}", format_time(f.t_ms), frame_text(f, None, frames_dir))))).chain(steps).collect();
    Ok(out + "## Timeline\n\n" + &sorted_lines(rows))
}

pub fn moment_view(rec: &Recording, at: &Moment, t: &Transcript) -> Result<MomentView> {
    Ok(MomentView {
        id: rec.manifest.id.clone(),
        title: rec.manifest.title.clone(),
        path: rec.dir.clone(),
        t_ms: at.t_ms,
        frame: frame_at(rec, at, t, false)?,
        marks: rec.marks(t, &[], Some(at)).into_iter().map(|m| m.annotation).collect(),
        said: said_around(t, at.t_ms),
    })
}

fn show_moment(rec: &Recording, at: &Moment, json: bool) -> Result<String> {
    let t = rec.transcript()?;
    let view = moment_view(rec, at, &t)?;
    if json {
        return Ok(serde_json::to_string(&view)? + "\n");
    }
    let head = format!("{}@{} in \"{}\"\n", view.id, format_time(at.t_ms), view.title);
    Ok(head + &timeline(&view.marks, std::slice::from_ref(&view.frame), |f| frame_text(f, Some(at), None), &view.said, &t, []))
}

/// Speech, drawings, frames and the `more` lines, one a line, in time order.
fn timeline(marks: &[Annotation], frames: &[FrameRow], frame_text: impl Fn(&FrameRow) -> String, said: &[Line], t: &Transcript, more: impl IntoIterator<Item = (u64, String)>) -> String {
    let mut rows: Vec<(u64, String)> = said.iter().map(|l| (l.start_ms, line_text(l, t))).collect();
    rows.extend(marks.iter().map(|a| (a.t(), format!("{} {}", format_time(a.t()), describe_annotation(a)))));
    rows.extend(frames.iter().map(|f| (f.t_ms, format!("{} frame {}", format_time(f.t_ms), frame_text(f)))));
    rows.extend(more);
    sorted_lines(rows)
}

fn sorted_lines(mut rows: Vec<(u64, String)>) -> String {
    rows.sort_by_key(|r| r.0);
    rows.into_iter().map(|(_, text)| text + "\n").collect()
}

fn transcript(lib: &Library, a: TranscriptArgs) -> Result<String> {
    let (rec, at) = read(lib.resolve(&a.of.recording)?);
    let (from, to) = span(&rec, at.as_ref(), a.from, a.to)?;
    let t = said(&rec, &rec.transcript()?, from, to, &a.speaker)?;
    if t.segments.is_empty() {
        eprintln!("{}", unsaid(&rec));
    }
    Ok(match if a.json { Format::Json } else { a.format } {
        Format::Text => transcript_text(&t),
        Format::Vtt => captions::render_vtt(&t),
        Format::Srt => captions::render_srt(&t),
        Format::Json => serde_json::to_string(&transcript_slice(&rec, t))? + "\n",
    })
}

/// What an empty part of the speech means: nothing was said there, or the words were never made.
pub fn unsaid(rec: &Recording) -> String {
    let gaps = gaps(&rec.manifest);
    if gaps.is_empty() { "nothing was said there".to_owned() } else { gaps.join(" ") }
}

/// The part of a recording to read: around its moment, or between two times.
pub fn span(rec: &Recording, at: Option<&Moment>, from: Option<u64>, to: Option<u64>) -> Result<(u64, u64)> {
    let (from, to) = match at {
        Some(_) if from.is_some() || to.is_some() => return Err(usage("give a moment after the @, or a start and an end, not both")),
        Some(at) => (at.t_ms.saturating_sub(WORDS_AROUND_MS), at.t_ms + WORDS_AROUND_MS),
        None => (rec.time(from.unwrap_or(0))?.t_ms, to.unwrap_or(u64::MAX)),
    };
    if from >= to {
        return Err(usage("the start must be before the end"));
    }
    Ok((from, to))
}

/// What the named speakers said between two times.
pub fn said(rec: &Recording, whole: &Transcript, from: u64, to: u64, speakers: &[String]) -> Result<Transcript> {
    let speakers = whole.speaker_ids(speakers).map_err(|name| {
        let known: Vec<String> = whole.speakers.iter().map(|s| format!("{} ({})", s.label, s.id)).collect();
        QueryError::NotFound(format!("no speaker {name:?} in {}; it has {}", rec.manifest.id, known.join(", ")))
    })?;
    Ok(whole.slice(from, to, &speakers))
}

pub fn transcript_text(t: &Transcript) -> String {
    t.lines().iter().map(|l| line_text(l, t) + "\n").collect()
}

pub fn transcript_slice(rec: &Recording, t: Transcript) -> TranscriptSlice {
    TranscriptSlice {
        id: rec.manifest.id.clone(),
        path: rec.dir.join(&rec.manifest.transcript.file),
        segments: t.lines(),
        speakers: t.speakers,
    }
}

fn marks(lib: &Library, a: MarksArgs) -> Result<String> {
    let (rec, at) = read(lib.resolve(&a.of.recording)?);
    let t = rec.transcript()?;
    let rows: Vec<MarkRow> = rec.marks(&t, &a.kind, at.as_ref());
    if rows.is_empty() {
        eprintln!("no drawings or marks match in {}", rec.manifest.id);
    }
    if a.json {
        return json_rows(&rows);
    }
    let mut out = String::new();
    for r in rows {
        let _ = writeln!(out, "{}@{} {}", rec.manifest.id, format_time(r.t_ms), describe_annotation(&r.annotation));
        if let Some(f) = &r.frame {
            let _ = writeln!(out, "  {}", f.display());
        }
        for (what, file) in [("close-up", &r.crop), ("before", &r.before)] {
            if let Some(file) = file {
                let _ = writeln!(out, "  {what}: {}", file.display());
            }
        }
        for l in &r.said {
            let _ = writeln!(out, "  {}", line_text(l, &t));
        }
    }
    Ok(out)
}

fn frames(lib: &Library, a: FramesArgs) -> Result<String> {
    let (rec, moment) = read(lib.resolve(&a.of.recording)?);
    let at = match (moment, a.near) {
        (Some(_), Some(_)) => return Err(usage("give a moment after the @, or --near, not both")),
        (None, Some(t)) => Some(rec.time(t)?),
        (moment, None) => moment,
    };
    let t = rec.transcript()?;
    let rows: Vec<FrameRow> = match &at {
        at if a.crop => vec![crop_at(&rec, at.as_ref(), &t, false)?],
        None if a.window.is_some() || a.exact => return Err(usage("--window and --exact need a time: use --near, or name a moment after the @")),
        None => rec.manifest.frames.iter().map(|f| rec.key_frame_row(f, &t)).collect(),
        Some(at) => match a.window {
            Some(window) => frames_near(&rec, at, window, &t, a.exact)?,
            None => vec![frame_at(&rec, at, &t, a.exact)?],
        },
    };
    if a.json {
        return json_rows(&rows);
    }
    let text = |r: &FrameRow| if a.path { r.path.display().to_string() } else { format!("{} {}", format_time(r.t_ms), frame_text(r, at.as_ref(), None)) };
    Ok(rows.iter().map(|r| text(r) + "\n").collect())
}

fn search(lib: &Library, a: SearchArgs) -> Result<String> {
    let mut found = lib.search(&a.query, &a.speaker, &Filter::default())?;
    warn_skipped(&found.skipped);
    for name in &found.unknown_speakers {
        eprintln!("{}", no_speaker(name));
    }
    if found.hits.is_empty() {
        return Err(QueryError::NotFound(nobody_says(lib, &a.query, found.searched)).into());
    }
    if found.hits.len() > a.limit {
        eprintln!("showing {} of {} matches; use --limit for more", a.limit, found.hits.len());
        found.hits.truncate(a.limit);
    }
    if a.json {
        return json_rows(&found.hits);
    }
    let mut out = String::new();
    let mut shown = None;
    for h in &found.hits {
        if shown != Some(&h.path) {
            let _ = writeln!(out, "{} ({})", h.title, made(&h.created_at));
            shown = Some(&h.path);
        }
        let _ = writeln!(out, "  {}@{} {}: {}", h.id, format_time(h.t_ms), h.speaker_label, h.text);
    }
    Ok(out)
}

pub fn nobody_says(lib: &Library, query: &str, searched: usize) -> String {
    format!("nobody says {query:?} in the {searched} recordings searched in {}", lib.root().display())
}

pub fn no_speaker(name: &str) -> String {
    format!("no recording has a speaker {name:?}")
}

/// `/abs/frames/f02.png a1`, with the distance when another time was asked for, unless it shows the
/// drawing that was asked for. A file in `known_dir`, which the reader has already seen, is only
/// named: `f02.png a1`.
fn frame_text(r: &FrameRow, asked: Option<&Moment>, known_dir: Option<&Path>) -> String {
    let why = match (r.reason, r.crop) {
        (_, Some([x, y, w, h])) => format!("{}, {w}x{h} at ({x}, {y})", r.annotations.join(" ")),
        (None, _) => "extracted from the video".to_owned(),
        (Some(_), _) if !r.annotations.is_empty() => r.annotations.join(" "),
        (Some(reason), _) => name(&reason),
    };
    let other_time = asked.filter(|at| !at.annotation.as_ref().is_some_and(|id| r.annotations.contains(id)));
    let off = match other_time.map(|at| at.t_ms) {
        Some(t) if t < r.t_ms => format!(" ({} s later)", (r.t_ms - t) as f64 / 1000.0),
        Some(t) if t > r.t_ms => format!(" ({} s earlier)", (t - r.t_ms) as f64 / 1000.0),
        _ => String::new(),
    };
    let file = known_dir.and_then(|dir| r.path.strip_prefix(dir).ok()).unwrap_or(&r.path);
    format!("{} {why}{off}", file.display())
}

fn line_text(l: &Line, t: &Transcript) -> String {
    format!("{} {}: {}", format_time(l.start_ms), t.speaker_label(&l.speaker), l.text)
}

fn warn_skipped(errors: &[QueryError]) {
    for e in errors {
        eprintln!("warning: skipped a recording: {e}");
    }
}

fn made(created_at: &str) -> String {
    format!("{} UTC", created_at.get(..16).unwrap_or(created_at).replace('T', " "))
}

/// The name a unit enum has in the bundle's JSON.
pub fn name(v: &impl Serialize) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// A JSON array with one element a line: cheaper to read than indented JSON, and it greps.
pub fn json_rows<T: Serialize>(rows: &[T]) -> Result<String> {
    let lines: Vec<String> = rows.iter().map(serde_json::to_string).collect::<Result<_, _>>()?;
    Ok(if lines.is_empty() { "[]\n".into() } else { format!("[\n{}\n]\n", lines.join(",\n")) })
}
