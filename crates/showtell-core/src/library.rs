//! Questions agents ask of the recordings on disk: which one, and the frame, words or drawings at
//! a moment in it. The CLI and the MCP server both answer with these types. Nothing here writes to a
//! bundle.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::keyframes::{picture_time, WORDS_AROUND_MS};
use crate::model::{Annotation, BBox, Frame, FrameReason, Manifest, Mode, Ms, Speaker, Transcript};
use crate::slice::{words_only, Line};
use crate::timecode::{format_time, parse_time};
use crate::validate::{contained, kind_inside, safe_rel, TIME_SLACK_MS};

/// A key frame this close to the asked time stands in for the exact frame.
pub const NEAR_MS: Ms = 2000;

const BUNDLE_EXT: &str = "showtell";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    Invalid(String),
}

type Result<T> = std::result::Result<T, QueryError>;

impl QueryError {
    /// Adds the recordings that were left out, which may hold what was not found.
    pub fn noting(self, skipped: &[QueryError]) -> QueryError {
        let note = |m: String| skipped.iter().fold(m, |m, e| format!("{m}\nskipped a recording: {e}"));
        match self {
            QueryError::NotFound(m) => QueryError::NotFound(note(m)),
            QueryError::Usage(m) => QueryError::Usage(note(m)),
            QueryError::Invalid(m) => QueryError::Invalid(note(m)),
        }
    }
}

/// Where recordings are kept: `SHOWTELL_LIBRARY`, or `~/Recordings/showtell`.
pub fn library_dir() -> PathBuf {
    std::env::var_os("SHOWTELL_LIBRARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Recordings/showtell"))
}

pub struct Library {
    root: PathBuf,
}

#[derive(Default)]
pub struct Listing {
    /// Newest first.
    pub recordings: Vec<Recording>,
    /// Newest first.
    pub skipped: Vec<Skipped>,
}

/// A folder that holds a manifest that could not be used.
#[derive(Debug)]
pub struct Skipped {
    pub why: QueryError,
    dir: PathBuf,
    /// When its manifest came into the library.
    came: Option<SystemTime>,
    /// What can be told of the recording all the same.
    id: Option<String>,
    mode: Option<Mode>,
    /// If the manifest does not tell, then when it came, which is later.
    created_at: String,
}

/// The recording that a reference names.
#[derive(Debug)]
pub struct Named {
    pub rec: Recording,
    pub at: Option<Moment>,
    /// For `latest`, why each recording that may be newer was skipped.
    pub skipped: Vec<QueryError>,
}

/// Which recordings to read. The default is all of them.
#[derive(Debug, Default)]
pub struct Filter {
    pub mode: Option<Mode>,
    /// Made in the last this many ms.
    pub max_age_ms: Option<Ms>,
    /// Words in the title, ignoring case and punctuation.
    pub title: Option<String>,
}

pub struct Summaries {
    pub rows: Vec<Summary>,
    /// How many match, of which `rows` may hold only the newest.
    pub total: usize,
    pub skipped: Vec<QueryError>,
}

pub struct Found {
    /// The newest recording first, in time order inside each.
    pub hits: Vec<Hit>,
    /// How many recordings were searched.
    pub searched: usize,
    /// The speakers asked for that no recording has.
    pub unknown_speakers: Vec<String>,
    pub skipped: Vec<QueryError>,
}

/// Each finished recording's folder, and when its manifest was last written.
pub type Finished = BTreeMap<PathBuf, Option<SystemTime>>;

/// A finished recording: a folder with a `manifest.json`. Every file the manifest names is inside the
/// folder, and no link in the folder leads out of it.
#[derive(Debug, Clone)]
pub struct Recording {
    /// Absolute.
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// A time in a recording, and the annotation or key frame that named it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub t_ms: Ms,
    pub annotation: Option<String>,
    frame: Option<usize>,
}

/// The picture for a moment: a key frame on disk, or a time to extract from the video.
#[derive(Debug)]
pub enum FramePick<'a> {
    Key(&'a Frame),
    Exact(Ms),
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub mode: Mode,
    pub created_at: String,
    pub duration_ms: Ms,
    pub speakers: Vec<Speaker>,
    /// Drawings and marks together.
    pub marks: usize,
    pub path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct MarkRow {
    #[serde(flatten)]
    pub annotation: Annotation,
    /// The moment to look at: when a drawing was finished, or the mark was set.
    pub t_ms: Ms,
    pub said: Vec<Line>,
    /// The key frame that shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<PathBuf>,
    /// The close-up of what it points at, cut from that frame. Absent for a recording made before
    /// close-ups were kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<PathBuf>,
    /// The screen from before it was drawn, when it was drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct FrameRow {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub t_ms: Ms,
    pub path: PathBuf,
    /// The same frame without drawings, when the bundle has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clean_path: Option<PathBuf>,
    /// Absent for a frame extracted on request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<FrameReason>,
    /// The part of the video's picture this shows, when it is not all of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<BBox>,
    pub annotations: Vec<String>,
    pub said: Vec<Line>,
}

#[derive(Debug, Serialize)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub t_ms: Ms,
    pub speaker: String,
    pub text: String,
    pub path: PathBuf,
    /// For text output. JSON has the ids these belong to.
    #[serde(skip)]
    pub speaker_label: String,
    #[serde(skip)]
    pub created_at: String,
}

impl Library {
    pub fn open(root: &Path) -> Library {
        Library { root: absolute(root) }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every finished recording. A folder without a `manifest.json` is still being written, or is
    /// not a recording, and is left out.
    pub fn recordings(&self) -> Listing {
        self.finished_since(&Finished::new())
    }

    /// The finished recordings whose folders are not in `seen`.
    pub fn finished_since(&self, seen: &Finished) -> Listing {
        let mut out = Listing::default();
        let finished = self.finished().unwrap_or_else(|e| {
            out.skipped.push(Skipped::new(&self.root, QueryError::Invalid(format!("reading {}: {e}", self.root.display()))));
            Finished::new()
        });
        for dir in finished.keys().filter(|dir| !seen.contains_key(*dir)) {
            match Recording::load(dir) {
                Ok(r) => out.recordings.push(r),
                Err(e) => out.skipped.push(Skipped::new(dir, e)),
            }
        }
        out.recordings.sort_by(|a, b| b.age_key().cmp(&a.age_key()));
        out.skipped.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out
    }

    /// The folders of the finished recordings, without reading any. It differs from an earlier one
    /// when a recording was added, changed or taken away since.
    pub fn finished(&self) -> std::io::Result<Finished> {
        let entries = match std::fs::read_dir(&self.root) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Finished::new()),
            entries => entries?,
        };
        let dirs = entries.flatten().map(|e| e.path()).filter(|dir| dir.extension().is_some_and(|x| x == BUNDLE_EXT));
        Ok(dirs
            .filter_map(|dir| {
                let manifest = std::fs::metadata(dir.join("manifest.json")).ok().filter(|m| m.is_file())?;
                Some((dir, manifest.modified().ok()))
            })
            .collect())
    }

    pub fn matching(&self, filter: &Filter) -> Listing {
        let since = filter.max_age_ms.map(|age| OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000 - i128::from(age));
        let title = filter.title.as_deref().map(words_only);
        let mut out = self.recordings();
        out.recordings.retain(|r| {
            filter.mode.is_none_or(|m| r.manifest.mode == m)
                && since.is_none_or(|s| r.made_since(s))
                && title.as_ref().is_none_or(|t| words_only(&r.manifest.title).contains(t))
        });
        out
    }

    /// The newest `limit` recordings that match. One with a broken transcript is listed without its
    /// speakers, and named in `skipped`.
    pub fn summaries(&self, filter: &Filter, limit: usize) -> Summaries {
        let Listing { recordings, skipped } = self.matching(filter);
        let mut skipped = reasons(skipped);
        let rows = recordings.iter().take(limit).map(|r| {
            let t = r.transcript().unwrap_or_else(|e| {
                skipped.push(e);
                Transcript::empty("")
            });
            r.summary(&t)
        });
        Summaries { rows: rows.collect(), total: recordings.len(), skipped }
    }

    /// Every place a word or phrase is said, by any of `speakers` if there are some.
    pub fn search(&self, query: &str, speakers: &[String], filter: &Filter) -> Result<Found> {
        if words_only(query).is_empty() {
            return Err(QueryError::Usage("the query has no words in it".into()));
        }
        let Listing { recordings, skipped } = self.matching(filter);
        let mut out = Found { hits: vec![], searched: 0, unknown_speakers: speakers.to_vec(), skipped: reasons(skipped) };
        for rec in &recordings {
            match rec.transcript() {
                Ok(t) => {
                    out.searched += 1;
                    out.unknown_speakers.retain(|name| t.speaker_id(name).is_none());
                    // A speaker in one recording may be missing from the next.
                    let here: Vec<String> = speakers.iter().filter_map(|name| t.speaker_id(name)).collect();
                    if speakers.is_empty() || !here.is_empty() {
                        out.hits.extend(rec.search(&t, query, &here));
                    }
                }
                Err(e) => out.skipped.push(e),
            }
        }
        Ok(out)
    }

    /// The newest recording, of one mode if given.
    pub fn latest(&self, mode: Option<Mode>) -> Result<Named> {
        let mut all = self.recordings();
        all.keep(mode, None);
        let Some(rec) = all.recordings.into_iter().next() else {
            return Err(reasons(all.skipped).into_iter().next().unwrap_or_else(|| self.none_found(mode, None)));
        };
        all.skipped.retain(|s| s.created_at >= rec.manifest.created_at);
        Ok(Named { rec, at: None, skipped: reasons(all.skipped) })
    }

    /// The error when there is no newest recording.
    pub fn none_found(&self, mode: Option<Mode>, after: Option<&Recording>) -> QueryError {
        let kind = if mode.is_some() { " of that mode" } else { "" };
        let newer = after.map(|a| format!(" that finished after {}", a.manifest.id)).unwrap_or_default();
        QueryError::NotFound(format!("no recording{kind}{newer} in {}", self.root.display()))
    }

    /// Finds a recording by `latest`, manifest id, folder name, path, or a unique start of its id.
    pub fn find(&self, reference: &str) -> Result<Named> {
        match reference {
            "" => return Err(QueryError::Usage("the recording is empty; give `latest`, an id, a folder name or a path".into())),
            "latest" => return self.latest(None),
            _ => {}
        }
        let named = |rec: Result<Recording>| rec.map(|rec| Named { rec, at: None, skipped: vec![] });
        let Listing { recordings, skipped } = self.recordings();
        let readable = recordings.iter().map(|r| (r.manifest.id.as_str(), &r.dir, Ok(r)));
        // An id may also mean a recording that cannot be read, and then the answer is why.
        let unreadable = skipped.iter().filter_map(|s| Some((s.id.as_deref()?, &s.dir, Err(&s.why))));
        let all: Vec<_> = readable.chain(unreadable.filter(|(id, ..)| recordings.iter().all(|r| r.manifest.id != *id))).collect();
        let mut found: Vec<_> = all.iter().filter(|(id, ..)| *id == reference).collect();
        if found.is_empty() {
            let is_name = matches!(Path::new(reference).components().collect::<Vec<_>>()[..], [Component::Normal(_)]);
            let in_library = [self.root.join(reference), self.root.join(format!("{reference}.{BUNDLE_EXT}"))];
            let by_name = in_library.iter().find(|d| is_name && d.is_dir());
            let path = Path::new(reference);
            if let Some(dir) = by_name.map(PathBuf::as_path).or_else(|| path.is_dir().then_some(path)) {
                return named(Recording::load(dir));
            }
            let start = reference.to_lowercase();
            found = all.iter().filter(|(id, ..)| id.to_lowercase().starts_with(&start)).collect();
        }
        match found[..] {
            [(_, _, one)] => named(one.cloned().map_err(Clone::clone)),
            [] => {
                let nameless: Vec<QueryError> = skipped.iter().filter(|s| s.id.is_none()).map(|s| s.why.clone()).collect();
                Err(QueryError::NotFound(format!("no recording matches {reference:?} in {}", self.root.display())).noting(&nameless))
            }
            _ => {
                let names: Vec<String> = found.iter().take(5).map(|(id, dir, _)| format!("\n  {id} {}", dir.display())).collect();
                let more = if found.len() > names.len() { "\n  …" } else { "" };
                Err(QueryError::Usage(format!("{reference:?} matches {} recordings; use more of the id, or a path:{}{more}", found.len(), names.concat())))
            }
        }
    }

    /// Like `find`, and also takes `<recording>@<moment>`, where the moment is a time, an
    /// annotation id or a key frame id.
    pub fn resolve(&self, reference: &str) -> Result<Named> {
        match (self.find(reference), reference.rsplit_once('@')) {
            (Err(QueryError::NotFound(_)), Some((rec, at))) => {
                let found = self.find(rec)?;
                let at = found.rec.moment(at).map_err(|e| e.noting(&found.skipped))?;
                Ok(Named { at: Some(at), ..found })
            }
            (found, _) => found,
        }
    }
}

/// When a file was written here. A copy or an unpacked zip may keep an old time of writing, or one
/// ahead of this clock, but is created when it comes.
fn came(file: &Path) -> Option<SystemTime> {
    let (now, meta) = (SystemTime::now(), file.metadata().ok()?);
    [meta.created().ok(), meta.modified().ok(), added(file)].into_iter().flatten().filter(|t| *t <= now).max()
}

/// When a file was put in its folder, which Finder shows as Date Added. On macOS the time a file was
/// created does not tell when it came: an old time of writing takes it back along, and Finder copies it.
#[cfg(target_os = "macos")]
fn added(file: &Path) -> Option<SystemTime> {
    use std::os::unix::ffi::OsStrExt;

    #[repr(C, packed(4))]
    struct Answer {
        length: u32,
        added: libc::timespec,
    }
    let file = std::ffi::CString::new(file.as_os_str().as_bytes()).ok()?;
    // SAFETY: both are plain integers, for which zero is a value.
    let (mut ask, mut answer) = unsafe { std::mem::zeroed::<(libc::attrlist, Answer)>() };
    ask.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
    ask.commonattr = libc::ATTR_CMN_ADDEDTIME;
    // SAFETY: the path ends in a zero byte, and the call writes no more than the size of `answer`.
    let failed = unsafe { libc::getattrlist(file.as_ptr(), (&raw mut ask).cast(), (&raw mut answer).cast(), size_of::<Answer>(), 0) };
    let Answer { length, added } = answer;
    // A disk that does not keep this time gives an error or no time.
    if failed != 0 || length as usize != size_of::<Answer>() {
        return None;
    }
    SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::new(added.tv_sec.try_into().ok()?, added.tv_nsec.try_into().ok()?))
}

#[cfg(not(target_os = "macos"))]
fn added(_: &Path) -> Option<SystemTime> {
    None
}

/// Why each was skipped.
pub fn reasons(skipped: Vec<Skipped>) -> Vec<QueryError> {
    skipped.into_iter().map(|s| s.why).collect()
}

impl Skipped {
    fn new(dir: &Path, why: QueryError) -> Skipped {
        let path = dir.join("manifest.json");
        let bytes = kind_inside(dir, &path).and_then(|_| std::fs::read(&path)).unwrap_or_default();
        let manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let text = |field: &str| manifest[field].as_str().map(str::to_owned);
        let came = came(&path);
        let came_at = || OffsetDateTime::from(came.unwrap_or_else(SystemTime::now)).format(&Rfc3339).unwrap_or_default();
        Skipped { why, dir: dir.to_owned(), came, id: text("id"), mode: Mode::deserialize(&manifest["mode"]).ok(), created_at: text("created_at").unwrap_or_else(came_at) }
    }
}

impl Listing {
    /// Keeps the recordings of one mode if given, and those that finished after another if given. One
    /// that was skipped stays if its mode is not known.
    pub fn keep(&mut self, mode: Option<Mode>, after: Option<&Recording>) {
        let after = after.map(Recording::finish_key);
        self.skipped.retain(|s| mode.is_none_or(|m| s.mode.is_none_or(|its| its == m)) && after.is_none_or(|(finished, _)| s.came > finished));
        self.recordings.retain(|r| mode.is_none_or(|m| r.manifest.mode == m) && after.is_none_or(|a| r.finish_key() > a));
    }

    /// The recording to wait after, so that none that finishes from now on is missed.
    pub fn last_finished(&self) -> Option<&Recording> {
        self.recordings.iter().max_by_key(|r| r.finish_key())
    }
}

impl Recording {
    pub fn load(dir: &Path) -> Result<Recording> {
        let dir = absolute(dir);
        let path = dir.join("manifest.json");
        let bytes = kind_inside(&dir, &path).and_then(|_| std::fs::read(&path)).map_err(|e| match e.kind() {
            ErrorKind::NotFound => QueryError::NotFound(format!("{} has no manifest.json, so it is not a finished recording", dir.display())),
            _ => QueryError::Invalid(format!("{}: {e}", path.display())),
        })?;
        let mut manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| QueryError::Invalid(format!("{}: {e}", path.display())))?;
        if let Some(file) = files(&mut manifest).into_iter().find(|f| !safe_rel(f)) {
            return Err(QueryError::Invalid(format!("{}: {file:?} points outside the bundle", path.display())));
        }
        contained(&dir).map_err(|e| QueryError::Invalid(e.to_string()))?;
        Ok(Recording { dir, manifest })
    }

    pub fn transcript(&self) -> Result<Transcript> {
        let path = self.dir.join(&self.manifest.transcript.file);
        let invalid = |e: String| QueryError::Invalid(format!("{}: {e}", path.display()));
        let bytes = std::fs::read(&path).map_err(|e| invalid(e.to_string()))?;
        serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))
    }

    /// Orders recordings by when they were made. Ids of real recordings are clock readings, which
    /// settles two made in the same second.
    fn age_key(&self) -> (&str, &str) {
        (&self.manifest.created_at, &self.manifest.id)
    }

    /// When the recording was finished, or came into the library. Its video is the last file written
    /// before the manifest, and unlike the manifest no edit writes it again.
    fn finished_at(&self) -> Option<SystemTime> {
        [self.manifest.video.file.as_str(), "manifest.json"].into_iter().find_map(|f| came(&self.dir.join(f)))
    }

    /// Orders recordings by when they finished. That differs from when they were made if a long one
    /// overlaps a short one, or an old capture is processed again.
    fn finish_key(&self) -> (Option<SystemTime>, (&str, &str)) {
        (self.finished_at(), self.age_key())
    }

    /// Whether the recording was made at or after a Unix time in ms.
    pub fn made_since(&self, unix_ms: i128) -> bool {
        OffsetDateTime::parse(&self.manifest.created_at, &Rfc3339).is_ok_and(|t| t.unix_timestamp_nanos() / 1_000_000 >= unix_ms)
    }

    pub fn summary(&self, t: &Transcript) -> Summary {
        let m = &self.manifest;
        Summary {
            id: m.id.clone(),
            title: m.title.clone(),
            mode: m.mode,
            created_at: m.created_at.clone(),
            duration_ms: m.duration_ms,
            speakers: t.speakers.clone(),
            marks: m.annotations.len(),
            path: self.dir.clone(),
        }
    }

    /// `manifest.json` with every file as an absolute path, plus `path`, the bundle folder.
    pub fn absolute_manifest(&self) -> Manifest {
        let mut m = self.manifest.clone();
        for f in files(&mut m) {
            *f = self.dir.join(&*f).to_string_lossy().into_owned();
        }
        m.extra.insert("path".into(), self.dir.to_string_lossy().into());
        m
    }

    /// Reads a time, an annotation id such as `a1` or a key frame id such as `f03`.
    pub fn moment(&self, at: &str) -> Result<Moment> {
        let m = &self.manifest;
        if let Some(a) = m.annotations.iter().find(|a| a.id() == at) {
            let frame = m.frames.iter().position(|f| f.annotations.iter().any(|id| id == at));
            return Ok(Moment { t_ms: a.t(), annotation: Some(at.to_owned()), frame });
        }
        if let Some(i) = m.frames.iter().position(|f| f.id == at) {
            return Ok(Moment { t_ms: m.frames[i].t, annotation: None, frame: Some(i) });
        }
        match parse_time(at) {
            Ok(t) => self.time(t),
            Err(_) => Err(QueryError::NotFound(format!("{at:?} is not a time, or the id of a drawing, mark or frame in {}", m.id))),
        }
    }

    /// The drawing or mark that named a moment.
    pub fn annotation(&self, at: &Moment) -> Option<&Annotation> {
        let id = at.annotation.as_deref()?;
        self.manifest.annotations.iter().find(|a| a.id() == id)
    }

    /// When the video shows a moment: at its time, or once the drawing that names it is finished.
    pub fn picture_ms(&self, at: &Moment) -> Ms {
        self.annotation(at).map_or(at.t_ms, |a| picture_time(&[a], &self.manifest.annotations, self.manifest.duration_ms))
    }

    pub fn time(&self, t_ms: Ms) -> Result<Moment> {
        let end = self.manifest.duration_ms;
        if t_ms > end + TIME_SLACK_MS {
            return Err(QueryError::Usage(format!("{} is past the end of the recording, which is {} long", format_time(t_ms), format_time(end))));
        }
        Ok(Moment { t_ms, annotation: None, frame: None })
    }

    /// The key frame that shows the moment's annotation, else the nearest one within `NEAR_MS`,
    /// else the exact frame.
    pub fn frame_at(&self, at: &Moment) -> FramePick<'_> {
        let frames = &self.manifest.frames;
        let near = || frames.iter().min_by_key(|f| f.t.abs_diff(at.t_ms)).filter(|f| f.t.abs_diff(at.t_ms) <= NEAR_MS);
        match at.frame.map(|i| &frames[i]).or_else(near) {
            Some(f) => FramePick::Key(f),
            None => FramePick::Exact(self.picture_ms(at)),
        }
    }

    /// Where the exact frame at a time is kept once extracted.
    pub fn exact_frame_path(&self, t_ms: Ms) -> PathBuf {
        self.dir.join(".cache").join(format!("t{t_ms:07}.png"))
    }

    pub fn key_frame_row(&self, f: &Frame, t: &Transcript) -> FrameRow {
        FrameRow {
            id: Some(f.id.clone()),
            t_ms: f.t,
            path: self.dir.join(&f.file),
            clean_path: f.clean_file.as_ref().map(|c| self.dir.join(c)),
            reason: Some(f.reason),
            crop: None,
            annotations: f.annotations.clone(),
            said: said_around(t, f.t),
        }
    }

    pub fn exact_frame_row(&self, t_ms: Ms, t: &Transcript) -> FrameRow {
        FrameRow {
            id: None,
            t_ms,
            path: self.exact_frame_path(t_ms),
            clean_path: None,
            reason: None,
            crop: None,
            annotations: vec![],
            said: said_around(t, t_ms),
        }
    }

    /// Where an area cut out of the video is kept. The name has only numbers in it, because an
    /// annotation id comes from the manifest and could name another folder.
    pub fn crop_path(&self, t_ms: Ms, [x, y, w, h]: BBox) -> PathBuf {
        self.dir.join(".cache").join(format!("t{t_ms:07}-{w}x{h}+{x}+{y}.png"))
    }

    /// Drawings and marks in time order. A moment keeps the annotation it names, or those within
    /// `WORDS_AROUND_MS` of its time. An empty `kinds` keeps every kind.
    pub fn marks(&self, t: &Transcript, kinds: &[String], at: Option<&Moment>) -> Vec<MarkRow> {
        let wanted = |a: &&Annotation| {
            let here = at.is_none_or(|at| match &at.annotation {
                Some(id) => a.id() == id,
                None => a.t().abs_diff(at.t_ms) <= WORDS_AROUND_MS,
            });
            here && (kinds.is_empty() || kinds.iter().any(|k| k == a.kind()))
        };
        let mut rows: Vec<MarkRow> = self
            .manifest
            .annotations
            .iter()
            .filter(wanted)
            .map(|a| {
                let frame = self.manifest.frames.iter().find(|f| f.annotations.iter().any(|id| id == a.id()));
                let here = |file: fn(&Frame) -> &Option<String>| frame.and_then(|f| file(f).as_ref()).map(|file| self.dir.join(file));
                MarkRow {
                    annotation: a.clone(),
                    t_ms: a.t(),
                    said: said_around(t, a.t()),
                    frame: frame.map(|f| self.dir.join(&f.file)),
                    crop: here(|f| &f.crop_file),
                    before: here(|f| &f.before_file),
                }
            })
            .collect();
        rows.sort_by_key(|r| r.t_ms);
        rows
    }

    pub fn search(&self, t: &Transcript, query: &str, speakers: &[String]) -> Vec<Hit> {
        t.find(query, speakers)
            .into_iter()
            .map(|h| Hit {
                id: self.manifest.id.clone(),
                title: self.manifest.title.clone(),
                t_ms: h.t_ms,
                speaker_label: t.speaker_label(&h.speaker).to_owned(),
                speaker: h.speaker,
                text: h.text,
                path: self.dir.clone(),
                created_at: self.manifest.created_at.clone(),
            })
            .collect()
    }
}

/// What was said within `WORDS_AROUND_MS` of a time, the window `frames[].words` also uses.
pub fn said_around(t: &Transcript, at: Ms) -> Vec<Line> {
    t.slice(at.saturating_sub(WORDS_AROUND_MS), at + WORDS_AROUND_MS, &[]).lines()
}

fn absolute(p: &Path) -> PathBuf {
    p.canonicalize().or_else(|_| std::path::absolute(p)).unwrap_or_else(|_| p.to_path_buf())
}

/// Every bundle file the manifest names.
fn files(m: &mut Manifest) -> Vec<&mut String> {
    let mut out = vec![&mut m.video.file, &mut m.transcript.file, &mut m.readme];
    out.extend(m.captions.as_mut());
    out.extend(m.contact_sheet.as_mut());
    out.extend(m.audio.tracks.iter_mut().map(|t| &mut t.file));
    out.extend(m.imports.iter_mut().map(|i| &mut i.file));
    for f in &mut m.frames {
        out.push(&mut f.file);
        out.extend(f.clean_file.as_mut());
        out.extend(f.crop_file.as_mut());
        out.extend(f.before_file.as_mut());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    const WALK: &str = "01JFBFIXTUREWALKTHROUGH000";
    const MEET: &str = "01JFBFIXTUREMEETING0000000";

    fn fixtures() -> Library {
        Library::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles"))
    }

    fn walk() -> Recording {
        fixtures().find(WALK).unwrap().rec
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Scratch {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("showtell-library-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir.canonicalize().unwrap())
        }

        fn add(&self, folder: &str, edit: impl FnOnce(&mut Manifest)) -> PathBuf {
            let mut r = walk();
            let t = r.transcript().unwrap();
            edit(&mut r.manifest);
            let dir = self.0.join(folder);
            crate::bundle::write_bundle_files(&dir, &r.manifest, &t).unwrap();
            dir
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_recording_is_found_by_id_prefix_folder_path_or_latest() {
        let lib = fixtures();
        let dir = lib.root().join("walkthrough.showtell");
        for reference in [WALK, "01JFBFIXTUREW", "01jfbfixturew", "walkthrough.showtell", "walkthrough", dir.to_str().unwrap()] {
            let r = lib.find(reference).unwrap_or_else(|e| panic!("{reference}: {e}")).rec;
            assert_eq!((r.manifest.id.as_str(), r.dir.as_path()), (WALK, dir.as_path()), "{reference}");
        }
        assert!(dir.is_absolute());
        assert!(matches!(lib.find("01JFBFIXTURE"), Err(QueryError::Usage(m)) if m.contains(WALK) && m.contains(MEET)));
        assert!(matches!(lib.find("nothing"), Err(QueryError::NotFound(_))));
        assert!(matches!(lib.find(""), Err(QueryError::Usage(_))));
        assert!(matches!(lib.find("/"), Err(QueryError::NotFound(m)) if m.contains("no manifest.json")));
    }

    #[test]
    fn only_finished_bundles_are_listed_newest_first() {
        let s = Scratch::new();
        s.add("a.showtell", |m| (m.id, m.created_at) = ("OLD".into(), "2026-12-01T00:00:00Z".into()));
        s.add("b.showtell", |m| (m.id, m.created_at, m.mode) = ("NEW2".into(), "2026-12-02T00:00:00Z".into(), Mode::Meeting));
        // File times go up in steps of a few ms.
        std::thread::sleep(std::time::Duration::from_millis(50));
        s.add("c.showtell", |m| (m.id, m.created_at) = ("NEW1".into(), "2026-12-02T00:00:00Z".into()));
        s.add("not-a-bundle", |_| {});
        std::fs::create_dir_all(s.0.join("unfinished.showtell")).unwrap();
        std::fs::create_dir_all(s.0.join("broken.showtell")).unwrap();
        std::fs::write(s.0.join("broken.showtell/manifest.json"), "{").unwrap();

        let lib = Library::open(&s.0);
        let found = lib.recordings();
        let ids: Vec<&str> = found.recordings.iter().map(|r| r.manifest.id.as_str()).collect();
        assert_eq!(ids, ["NEW2", "NEW1", "OLD"]);
        assert!(matches!(&found.skipped[..], [Skipped { why: QueryError::Invalid(m), .. }] if m.contains("broken.showtell")));

        assert_eq!(lib.find("latest").unwrap().rec.manifest.id, "NEW2");
        assert_eq!(lib.latest(Some(Mode::Walkthrough)).unwrap().rec.manifest.id, "NEW1");
        let after = |id: &str| {
            let mut all = lib.recordings();
            all.keep(None, Some(&lib.find(id).unwrap().rec));
            all.recordings.into_iter().map(|r| r.manifest.id).collect::<Vec<_>>()
        };
        assert_eq!(after("OLD"), ["NEW2", "NEW1"]);
        assert_eq!(after("NEW2"), ["NEW1"], "made earlier in the same second, and finished later");
        assert!(after("NEW1").is_empty());
        assert!(matches!(lib.find("unfinished"), Err(QueryError::NotFound(_))));
        assert!(matches!(lib.find("broken"), Err(QueryError::Invalid(_))));
        // 2026-12-01T00:00:00Z
        assert!(lib.find("OLD").unwrap().rec.made_since(1_796_083_200_000));
        assert!(!lib.find("OLD").unwrap().rec.made_since(1_796_083_200_001));

        let kept = |f: Filter| lib.matching(&f).recordings.into_iter().map(|r| r.manifest.id).collect::<Vec<_>>();
        assert_eq!(kept(Filter { mode: Some(Mode::Meeting), ..Filter::default() }), ["NEW2"]);
        assert_eq!(kept(Filter { title: Some("LOGIN button".into()), ..Filter::default() }).len(), 3);
        assert!(kept(Filter { title: Some("checkout".into()), ..Filter::default() }).is_empty());
        assert!(kept(Filter { max_age_ms: Some(0), ..Filter::default() }).is_empty());
    }

    #[test]
    fn a_file_comes_when_it_is_put_here_whatever_its_times_say() {
        let s = Scratch::new();
        let (old, copy) = (s.0.join("old.mp4"), s.0.join("copy.mp4"));
        for file in [&old, &copy] {
            // File times go up in steps of a few ms.
            std::thread::sleep(std::time::Duration::from_millis(50));
            let before = SystemTime::now() - std::time::Duration::from_millis(20);
            if file == &old {
                // As from a zip.
                std::fs::File::create(file).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
            } else {
                // On macOS this keeps both times, as a copy made in Finder does.
                std::fs::copy(&old, file).unwrap();
            }
            let meta = file.metadata().unwrap();
            let times = format!("created {:?}, written {:?}, added {:?}", meta.created(), meta.modified(), added(file));
            assert!(came(file).is_some_and(|t| t >= before), "{}: {times}, and it came after {before:?}", file.display());
        }
    }

    #[test]
    fn a_copied_bundle_makes_its_id_ambiguous_but_not_its_folder() {
        let s = Scratch::new();
        s.add("one.showtell", |_| {});
        let two = s.add("two.showtell", |_| {});
        let lib = Library::open(&s.0);
        assert!(matches!(lib.find(WALK), Err(QueryError::Usage(m)) if m.contains("one.showtell") && m.contains("two.showtell")));
        assert_eq!(lib.find("two").unwrap().rec.dir, two);
    }

    #[test]
    fn a_manifest_that_names_a_file_outside_its_folder_is_refused() {
        let s = Scratch::new();
        let dir = s.add("a.showtell", |m| m.frames[0].file = "../../secret.png".into());
        assert!(matches!(Recording::load(&dir), Err(QueryError::Invalid(m)) if m.contains("secret.png")));
    }

    #[test]
    fn a_moment_is_a_time_a_drawing_or_a_frame() {
        let lib = fixtures();
        let at = |r: &str| lib.resolve(r).map(|n| n.at.map(|m| (m.t_ms, m.annotation)));
        assert_eq!(at(WALK), Ok(None));
        assert_eq!(at("walkthrough@0:05.9"), Ok(Some((5900, None))));
        assert_eq!(at("walkthrough@5900"), Ok(Some((5900, None))));
        assert_eq!(at("walkthrough@a1"), Ok(Some((5900, Some("a1".into())))));
        assert_eq!(at("walkthrough@f04"), Ok(Some((14700, None))));
        assert!(matches!(at("walkthrough@a9"), Err(QueryError::NotFound(_))));
        assert!(matches!(at("walkthrough@1:00"), Err(QueryError::Usage(m)) if m.contains("0:21")));
        assert!(matches!(at("nothing@a1"), Err(QueryError::NotFound(m)) if m.contains("\"nothing\"")));
    }

    #[test]
    fn a_folder_name_may_hold_an_at_sign() {
        let s = Scratch::new();
        s.add("me@work.showtell", |_| {});
        let lib = Library::open(&s.0);
        assert!(lib.resolve("me@work").unwrap().at.is_none());
        assert_eq!(lib.resolve("me@work@a1").unwrap().at.unwrap().t_ms, 5900);
    }

    #[test]
    fn the_nearest_key_frame_serves_within_two_seconds_and_the_video_after_that() {
        // Key frames are at 500, 5900, 9600, 14700, 19700 and 20500 ms.
        let r = walk();
        let pick = |at: &str| match r.frame_at(&r.moment(at).unwrap()) {
            FramePick::Key(f) => f.id.clone(),
            FramePick::Exact(t) => t.to_string(),
        };
        assert_eq!(pick("5900"), "f02");
        assert_eq!(pick("7700"), "f02", "1800 ms after f02, 1900 ms before f03");
        assert_eq!(pick("2500"), "f01", "exactly 2 s is near");
        assert_eq!(pick("2501"), "2501");
        assert_eq!(pick("11601"), "11601");
        assert_eq!(pick("a3"), "f05", "1.4 s later, and the frame that lists a3");
    }

    #[test]
    fn a_drawing_gets_the_frame_that_shows_it_however_far_away() {
        let mut r = walk();
        r.manifest.frames.retain(|f| f.id != "f05");
        r.manifest.frames[0].annotations = vec!["a3".into()];
        assert!(matches!(r.frame_at(&r.moment("a3").unwrap()), FramePick::Key(f) if f.id == "f01"));
    }

    #[test]
    fn marks_come_with_the_words_and_the_frame() {
        let r = walk();
        let t = r.transcript().unwrap();
        let ids = |rows: &[MarkRow]| rows.iter().map(|m| m.annotation.id().to_owned()).collect::<Vec<_>>();
        let all = r.marks(&t, &[], None);
        assert_eq!(ids(&all), ["a1", "m1", "a2", "a3", "a4"], "in time order");
        assert_eq!(all[0].frame.as_deref(), Some(r.dir.join("frames/f02.png").as_path()));
        assert!(all[0].said[0].text.contains("top right corner"), "{:?}", all[0].said);
        assert_eq!(ids(&r.marks(&t, &["box".into(), "mark".into()], None)), ["a1", "m1"]);
        assert_eq!(ids(&r.marks(&t, &[], Some(&r.moment("a2").unwrap()))), ["a2"]);
        assert_eq!(ids(&r.marks(&t, &[], Some(&r.moment("0:08").unwrap()))), ["a1", "m1"]);
    }

    #[test]
    fn a_search_hit_names_a_moment_that_reads_back() {
        let lib = fixtures();
        let r = walk();
        let hits = r.search(&r.transcript().unwrap(), "login button", &[]);
        let [hit] = &hits[..] else { panic!("{hits:?}") };
        assert_eq!((hit.id.as_str(), hit.speaker.as_str()), (WALK, "you"));
        assert!(hit.text.contains("login button slides"), "{}", hit.text);
        let found = lib.resolve(&format!("{}@{}", hit.id, format_time(hit.t_ms))).unwrap();
        assert_eq!((found.rec.dir, found.at.unwrap().t_ms), (r.dir, hit.t_ms));
    }

    #[test]
    fn every_path_is_absolute() {
        let r = walk();
        let mut m = r.absolute_manifest();
        assert_eq!(m.extra["path"], r.dir.to_str().unwrap());
        for f in files(&mut m) {
            assert!(Path::new(f).is_absolute() && Path::new(f).is_file(), "{f}");
        }
    }
}
