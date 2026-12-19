//! The read commands agents use: find a recording, then print the part they need. Text output is
//! meant for an agent's context, so it is short and every path in it is absolute. `--json` prints
//! the `library` types.

use std::fmt::Write as _;
use std::io::{ErrorKind, Write as _};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;

use showtell_core::library::{library_dir, said_around, FrameRow, Library, MarkRow, Moment, QueryError, Recording, Summary};
use showtell_core::readme::{clock, describe_annotation};
use showtell_core::slice::Line;
use showtell_core::timecode::{format_time, parse_span, parse_time};
use showtell_core::{captions, keyframes::WORDS_AROUND_MS, Annotation, Mode, Speaker, Transcript};

use crate::exact_frame::{crop_at, frame_at};

const POLL: Duration = Duration::from_secs(1);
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
    /// Wait until a recording newer than the current newest one is ready.
    #[arg(long)]
    wait: bool,
    /// How long to wait.
    #[arg(long, value_name = "LENGTH", value_parser = parse_span, default_value = "10m", requires = "wait")]
    timeout: u64,
    /// Only a recording newer than this one. With `--wait`, one that is already there counts.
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
struct TranscriptSlice {
    id: String,
    /// `transcript.json`, which has the word times.
    path: std::path::PathBuf,
    speakers: Vec<Speaker>,
    segments: Vec<Line>,
}

#[derive(Serialize)]
struct MomentView {
    id: String,
    title: String,
    path: std::path::PathBuf,
    t_ms: u64,
    frame: FrameRow,
    marks: Vec<Annotation>,
    said: Vec<Line>,
}

/// 0 for an answer, 1 when nothing was found, 2 for bad usage, 3 for an invalid bundle.
pub fn run(q: Query) -> Result<ExitCode> {
    let lib = Library::open(&library_dir());
    let answer = match q {
        Query::List(a) => list(&lib, a),
        Query::Latest(a) => latest(&lib, a),
        Query::Show { of, json } => show(&lib, &of, json),
        Query::Transcript(a) => transcript(&lib, a),
        Query::Marks(a) => marks(&lib, a),
        Query::Frames(a) => frames(&lib, a),
        Query::Search(a) => search(&lib, a),
    };
    match answer {
        // A reader such as `head` may close the pipe early, which is not an error.
        Ok(text) => match std::io::stdout().write_all(text.as_bytes()) {
            Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
            _ => Ok(ExitCode::SUCCESS),
        },
        Err(e) => {
            eprintln!("error: {e:#}");
            Ok(ExitCode::from(match e.downcast_ref::<QueryError>() {
                Some(QueryError::Usage(_)) => 2,
                Some(QueryError::Invalid(_)) => 3,
                _ => 1,
            }))
        }
    }
}

fn usage(message: &str) -> anyhow::Error {
    QueryError::Usage(message.into()).into()
}

fn list(lib: &Library, a: ListArgs) -> Result<String> {
    let found = lib.recordings();
    warn_skipped(&found.skipped);
    let since = a.since.map(|s| now_ms() - i128::from(s));
    let mode = a.mode.map(Mode::from);
    let picked: Vec<Recording> = found
        .recordings
        .into_iter()
        .filter(|r| mode.is_none_or(|m| r.manifest.mode == m) && since.is_none_or(|s| r.made_since(s)))
        .collect();
    if picked.is_empty() {
        eprintln!("no recordings match in {}", lib.root().display());
    }
    if picked.len() > a.limit {
        eprintln!("showing {} of {} recordings; use --limit for more", a.limit, picked.len());
    }
    let rows: Vec<Summary> = picked
        .iter()
        .take(a.limit)
        .map(|r| {
            let t = r.transcript().unwrap_or_else(|e| {
                warn_skipped(&[e]);
                Transcript::empty("")
            });
            r.summary(&t)
        })
        .collect();
    if a.json {
        return json_rows(&rows);
    }
    let mut out = String::new();
    for s in rows {
        let who: Vec<&str> = s.speakers.iter().map(|s| s.label.as_str()).collect();
        let marks = if s.marks == 1 { "1 mark".to_owned() } else { format!("{} marks", s.marks) };
        let _ = writeln!(out, "{}  {}  {}  {}  {marks}  {}  {}", s.id, made(&s.created_at), clock(s.duration_ms), name(&s.mode), who.join(", "), s.title);
    }
    Ok(out)
}

fn latest(lib: &Library, a: LatestArgs) -> Result<String> {
    let mode = a.mode.map(Mode::from);
    let after = match &a.after {
        Some(r) => Some(lib.find(r)?),
        None if a.wait => lib.latest(None, None).ok(),
        None => None,
    };
    let deadline = Instant::now() + Duration::from_millis(a.timeout);
    let rec = loop {
        match lib.latest(mode, after.as_ref()) {
            Ok(r) => break r,
            Err(e) if !a.wait => return Err(e.into()),
            Err(e) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    let again = after.as_ref().map(|r| format!(" --after {}", r.manifest.id)).unwrap_or_default();
                    let again = format!("to keep waiting without missing one, run: showtell latest --wait{again}");
                    return Err(QueryError::NotFound(format!("{e} after waiting {}; {again}", clock(a.timeout))).into());
                }
                std::thread::sleep(left.min(POLL));
            }
        }
    };
    if a.path {
        return Ok(format!("{}\n", rec.dir.display()));
    }
    show_whole(&rec, a.json)
}

fn show(lib: &Library, of: &Of, json: bool) -> Result<String> {
    match lib.resolve(&of.recording)? {
        (rec, None) => show_whole(&rec, json),
        (rec, Some(at)) => show_moment(&rec, &at, json),
    }
}

fn show_whole(rec: &Recording, json: bool) -> Result<String> {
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
    if let Some(title) = m.source.as_ref().and_then(|s| s.title.as_ref()) {
        let _ = writeln!(out, "Window: {title}");
    }
    let _ = writeln!(out, "Folder: {}", rec.dir.display());
    if let Some(sheet) = &m.contact_sheet {
        let _ = writeln!(out, "All frames in one image: {}", rec.dir.join(sheet).display());
    }
    let example = m.annotations.first().map(Annotation::id).or(m.frames.first().map(|f| f.id.as_str())).unwrap_or("0:00");
    let _ = writeln!(out, "Positions are pixels in the {}x{} frames. For one moment: showtell show {id}@{example} (or @m:ss)", m.video.width, m.video.height);
    if said.len() < total {
        let _ = writeln!(out, "Only the {} of {total} lines of speech with something to see are here. For all: showtell transcript {id}", said.len());
    }
    Ok(out + "\n" + &timeline(&m.annotations, &frames, None, &said, &t))
}

fn show_moment(rec: &Recording, at: &Moment, json: bool) -> Result<String> {
    let t = rec.transcript()?;
    let view = MomentView {
        id: rec.manifest.id.clone(),
        title: rec.manifest.title.clone(),
        path: rec.dir.clone(),
        t_ms: at.t_ms,
        frame: frame_at(rec, at, &t, false)?,
        marks: rec.marks(&t, &[], Some(at)).into_iter().map(|m| m.annotation).collect(),
        said: said_around(&t, at.t_ms),
    };
    if json {
        return Ok(serde_json::to_string(&view)? + "\n");
    }
    let head = format!("{}@{} in \"{}\"\n", view.id, format_time(at.t_ms), view.title);
    Ok(head + &timeline(&view.marks, std::slice::from_ref(&view.frame), Some(at.t_ms), &view.said, &t))
}

/// Speech, drawings and frames, one a line, in time order.
fn timeline(marks: &[Annotation], frames: &[FrameRow], asked: Option<u64>, said: &[Line], t: &Transcript) -> String {
    let mut rows: Vec<(u64, String)> = said.iter().map(|l| (l.start_ms, line_text(l, t))).collect();
    rows.extend(marks.iter().map(|a| (a.t(), format!("{} {}", format_time(a.t()), describe_annotation(a)))));
    rows.extend(frames.iter().map(|f| (f.t_ms, format!("{} frame {}", format_time(f.t_ms), frame_text(f, asked)))));
    rows.sort_by_key(|r| r.0);
    rows.into_iter().map(|(_, text)| text + "\n").collect()
}

fn transcript(lib: &Library, a: TranscriptArgs) -> Result<String> {
    let (rec, at) = lib.resolve(&a.of.recording)?;
    let (from, to) = match &at {
        Some(_) if a.from.is_some() || a.to.is_some() => return Err(usage("give a moment after the @, or --from and --to, not both")),
        Some(at) => (at.t_ms.saturating_sub(WORDS_AROUND_MS), at.t_ms + WORDS_AROUND_MS),
        None => (rec.time(a.from.unwrap_or(0))?.t_ms, a.to.unwrap_or(u64::MAX)),
    };
    if from >= to {
        return Err(usage("--from must be before --to"));
    }
    let whole = rec.transcript()?;
    let speakers = whole.speaker_ids(&a.speaker).map_err(|name| {
        let known: Vec<String> = whole.speakers.iter().map(|s| format!("{} ({})", s.label, s.id)).collect();
        QueryError::NotFound(format!("no speaker {name:?} in {}; it has {}", rec.manifest.id, known.join(", ")))
    })?;
    let t = whole.slice(from, to, &speakers);
    if t.segments.is_empty() {
        eprintln!("nothing was said there");
    }
    Ok(match if a.json { Format::Json } else { a.format } {
        Format::Text => t.lines().iter().map(|l| line_text(l, &t) + "\n").collect(),
        Format::Vtt => captions::render_vtt(&t),
        Format::Srt => captions::render_srt(&t),
        Format::Json => {
            let slice = TranscriptSlice {
                id: rec.manifest.id.clone(),
                path: rec.dir.join(&rec.manifest.transcript.file),
                segments: t.lines(),
                speakers: t.speakers,
            };
            serde_json::to_string(&slice)? + "\n"
        }
    })
}

fn marks(lib: &Library, a: MarksArgs) -> Result<String> {
    let (rec, at) = lib.resolve(&a.of.recording)?;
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
        for l in &r.said {
            let _ = writeln!(out, "  {}", line_text(l, &t));
        }
    }
    Ok(out)
}

fn frames(lib: &Library, a: FramesArgs) -> Result<String> {
    let (rec, moment) = lib.resolve(&a.of.recording)?;
    let at = match (moment, a.near) {
        (Some(_), Some(_)) => return Err(usage("give a moment after the @, or --near, not both")),
        (None, Some(t)) => Some(rec.time(t)?),
        (moment, None) => moment,
    };
    let t = rec.transcript()?;
    let key_rows = || rec.manifest.frames.iter().map(|f| rec.key_frame_row(f, &t));
    let rows: Vec<FrameRow> = match &at {
        at if a.crop => {
            let drawn = at.as_ref().and_then(|at| rec.annotation(at));
            vec![crop_at(&rec, drawn.ok_or_else(|| usage("--crop needs a drawing or mark after the @, such as latest@a1"))?, &t)?]
        }
        None if a.window.is_some() || a.exact => return Err(usage("--window and --exact need a time: use --near, or name a moment after the @")),
        None => key_rows().collect(),
        Some(at) => {
            let pick = frame_at(&rec, at, &t, a.exact)?;
            let window = a.window.unwrap_or(0);
            let mut rows: Vec<FrameRow> = key_rows().filter(|r| a.window.is_some() && r.t_ms.abs_diff(at.t_ms) <= window && r.path != pick.path).collect();
            rows.push(pick);
            rows.sort_by_key(|r| r.t_ms);
            rows
        }
    };
    if a.json {
        return json_rows(&rows);
    }
    let asked = at.map(|at| at.t_ms);
    let text = |r: &FrameRow| if a.path { r.path.display().to_string() } else { format!("{} {}", format_time(r.t_ms), frame_text(r, asked)) };
    Ok(rows.iter().map(|r| text(r) + "\n").collect())
}

fn search(lib: &Library, a: SearchArgs) -> Result<String> {
    if showtell_core::slice::words_only(&a.query).is_empty() {
        return Err(usage("the query has no words in it"));
    }
    let found = lib.recordings();
    warn_skipped(&found.skipped);
    let (mut hits, mut searched) = (vec![], 0);
    for rec in &found.recordings {
        let t = match rec.transcript() {
            Ok(t) => t,
            Err(e) => {
                warn_skipped(&[e]);
                continue;
            }
        };
        searched += 1;
        // A speaker in one recording may be missing from the next.
        let Ok(speakers) = t.speaker_ids(&a.speaker) else { continue };
        hits.extend(rec.search(&t, &a.query, &speakers).into_iter().map(|h| (made(&rec.manifest.created_at), t.speaker_label(&h.speaker).to_owned(), h)));
    }
    if hits.is_empty() {
        return Err(QueryError::NotFound(format!("nobody says {:?} in the {searched} recordings searched in {}", a.query, lib.root().display())).into());
    }
    if hits.len() > a.limit {
        eprintln!("showing {} of {} matches; use --limit for more", a.limit, hits.len());
        hits.truncate(a.limit);
    }
    if a.json {
        return json_rows(&hits.into_iter().map(|(_, _, h)| h).collect::<Vec<_>>());
    }
    let mut out = String::new();
    let mut shown = None;
    for (made, who, h) in &hits {
        if shown != Some(&h.path) {
            let _ = writeln!(out, "{} ({made})", h.title);
            shown = Some(&h.path);
        }
        let _ = writeln!(out, "  {}@{} {who}: {}", h.id, format_time(h.t_ms), h.text);
    }
    Ok(out)
}

/// `/abs/frames/f02.png a1`, with the distance when another time was asked for.
fn frame_text(r: &FrameRow, asked: Option<u64>) -> String {
    let why = match (r.reason, r.crop) {
        (_, Some([x, y, w, h])) => format!("{}, {w}x{h} at ({x}, {y})", r.annotations.join(" ")),
        (None, _) => "extracted from the video".to_owned(),
        (Some(_), _) if !r.annotations.is_empty() => r.annotations.join(" "),
        (Some(reason), _) => name(&reason),
    };
    let off = match asked {
        Some(t) if t < r.t_ms => format!(" ({} s later)", (r.t_ms - t) as f64 / 1000.0),
        Some(t) if t > r.t_ms => format!(" ({} s earlier)", (t - r.t_ms) as f64 / 1000.0),
        _ => String::new(),
    };
    format!("{} {why}{off}", r.path.display())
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

fn now_ms() -> i128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i128).unwrap_or(0)
}

/// The name a unit enum has in the bundle's JSON.
fn name(v: &impl Serialize) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// A JSON array with one element a line: cheaper to read than indented JSON, and it greps.
fn json_rows<T: Serialize>(rows: &[T]) -> Result<String> {
    let lines: Vec<String> = rows.iter().map(serde_json::to_string).collect::<Result<_, _>>()?;
    Ok(if lines.is_empty() { "[]\n".into() } else { format!("[\n{}\n]\n", lines.join(",\n")) })
}
