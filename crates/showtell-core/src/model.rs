//! The bundle model: `manifest.json` and `transcript.json` as typed Rust.
//! The JSON Schema is generated from these types (`showtell schema`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const BUNDLE_SCHEMA: &str = "showtell.bundle/v1";
pub const TRANSCRIPT_SCHEMA: &str = "showtell.transcript/v1";

/// Integer milliseconds from the first video frame.
pub type Ms = u64;
/// Integer pixels in the video frame, origin top left.
pub type Px = i32;
/// `[x, y, w, h]` in video pixels.
pub type BBox = [Px; 4];
pub type Point = [Px; 2];
/// `[x, y, dt_ms]`, `dt_ms` relative to the annotation's `t_start`.
pub type InkPoint = [i64; 3];

/// Unknown fields that readers must preserve so additive changes stay v1.
pub type Extra = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Walkthrough,
    Meeting,
    Import,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Manifest {
    pub schema: String,
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub duration_ms: Ms,
    pub mode: Mode,
    pub recorder: Recorder,
    pub video: Video,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    pub audio: Audio,
    pub transcript: TranscriptRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captions: Option<String>,
    #[serde(default)]
    pub imports: Vec<Import>,
    #[serde(default)]
    pub pauses: Vec<Pause>,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(default)]
    pub frames: Vec<Frame>,
    /// Absent when nothing looked for scene changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_cadence: Option<ScreenshotCadence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_sheet: Option<String>,
    /// Which app was in front and where the user clicked, in time order. Keys typed are never recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// Why steps are missing, such as clicks when macOS does not let showtell watch the mouse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps_note: Option<String>,
    pub readme: String,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

/// Something the user did while recording, for repro steps. There is no kind for keys: what was typed
/// is never recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Step {
    /// From `t` on, `app` was in front, showing the window `title`.
    Focus {
        t: Ms,
        app: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// A mouse button went down at `at`, over a window of `app` titled `title`.
    Click {
        t: Ms,
        button: MouseButton,
        at: Point,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

impl Step {
    pub fn t(&self) -> Ms {
        match self {
            Step::Focus { t, .. } | Step::Click { t, .. } => *t,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Recorder {
    pub version: String,
    pub os: String,
    pub capture: String,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

/// How showtell's own windows and annotations relate to the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Overlay {
    // showtell's windows and the annotations are not in the video.
    Excluded,
    // The capture recorded showtell's windows, drawings included, as they were on screen.
    Burned,
    // showtell's windows are not in the video. Processing drew the annotations onto it.
    Composited,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Video {
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub overlay: Overlay,
    /// `mov_text` when the mp4 carries a soft subtitle track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Display,
    Window,
    Region,
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Source {
    pub kind: SourceKind,
    pub name: String,
    pub width_px: u32,
    pub height_px: u32,
    /// Screen pixels to a point of the display, such as 2 on a Retina display. A position in the video
    /// times `width_px` / `video.width`, divided by this, is in CSS pixels at a page zoom of 100%.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Platform-specific display or window ID (e.g. macOS display/window ID, X11 monitor name or window hex ID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Owning application name when `kind` is `window`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// Window title when `kind` is `window`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Audio {
    #[serde(default)]
    pub tracks: Vec<AudioTrack>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackId {
    /// The user's microphone. Speaker `you`.
    Mic,
    /// System audio (the call). Speaker `call` unless an import names it.
    System,
    /// Words that came from an imported transcript file.
    Import,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AudioTrack {
    pub id: TrackId,
    pub file: String,
    pub device: String,
    pub sample_rate: u32,
    pub channels: u16,
    /// Why the device was not recorded, in all or part of the recording. `file` is silence there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    Word,
    Segment,
    Cue,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptRef {
    pub file: String,
    pub language: String,
    pub granularity: Granularity,
    /// Why transcription failed. `file` then has no words, and processing the recording again fills them in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Low,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Import {
    /// Path inside the bundle, under `imports/`. The original file, unchanged.
    pub file: String,
    /// `vtt-zoom`, `vtt-teams`, `vtt`, `srt`, `text`, `showtell-json`.
    pub format: String,
    /// Add to an imported cue time to get bundle time.
    pub offset_ms: i64,
    pub matched_words: u32,
    pub confidence: Confidence,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Pause {
    /// Bundle time where the pause was cut out.
    pub t: Ms,
    pub duration_ms: Ms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InkStyle {
    Pen,
    Highlighter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpotShape {
    Rect,
    Ellipse,
}

/// Fields shared by every drawn annotation.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Stroke {
    pub id: String,
    pub t_start: Ms,
    pub t_end: Ms,
    /// `null` means the mark stayed until the end.
    pub t_cleared: Option<Ms>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub bbox: BBox,
}

/// A tagged union by `kind`. The user picks a tool, so the record names the tool.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Annotation {
    Ink {
        #[serde(flatten)]
        stroke: Stroke,
        style: InkStyle,
        width: u32,
        points: Vec<InkPoint>,
    },
    Box {
        #[serde(flatten)]
        stroke: Stroke,
    },
    Arrow {
        #[serde(flatten)]
        stroke: Stroke,
        from: Point,
        to: Point,
    },
    Spotlight {
        #[serde(flatten)]
        stroke: Stroke,
        shape: SpotShape,
    },
    /// A moment marked with the M chord. `at` is set only when placed with the pointer.
    Mark {
        id: String,
        t: Ms,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Point>,
    },
}

impl Annotation {
    pub fn id(&self) -> &str {
        match self {
            Annotation::Mark { id, .. } => id,
            Annotation::Ink { stroke, .. }
            | Annotation::Box { stroke }
            | Annotation::Arrow { stroke, .. }
            | Annotation::Spotlight { stroke, .. } => &stroke.id,
        }
    }

    /// The moment the annotation is complete: `t_end` for drawings, `t` for marks.
    pub fn t(&self) -> Ms {
        match self {
            Annotation::Mark { t, .. } => *t,
            Annotation::Ink { stroke, .. }
            | Annotation::Box { stroke }
            | Annotation::Arrow { stroke, .. }
            | Annotation::Spotlight { stroke, .. } => stroke.t_end,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Annotation::Ink { .. } => "ink",
            Annotation::Box { .. } => "box",
            Annotation::Arrow { .. } => "arrow",
            Annotation::Spotlight { .. } => "spotlight",
            Annotation::Mark { .. } => "mark",
        }
    }

    pub fn stroke(&self) -> Option<&Stroke> {
        match self {
            Annotation::Mark { .. } => None,
            Annotation::Ink { stroke, .. }
            | Annotation::Box { stroke }
            | Annotation::Arrow { stroke, .. }
            | Annotation::Spotlight { stroke, .. } => Some(stroke),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FrameReason {
    Annotation,
    Mark,
    SpeechCue,
    SceneChange,
    Start,
    End,
}

impl FrameReason {
    pub fn label(self) -> &'static str {
        match self {
            FrameReason::Annotation => "annotation",
            FrameReason::Mark => "mark",
            FrameReason::SpeechCue => "speech cue",
            FrameReason::SceneChange => "scene change",
            FrameReason::Start => "start",
            FrameReason::End => "end",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CadenceName {
    Lite,
    Balanced,
    Heavy,
    Custom,
}

/// How closely processing looked for scene changes, so a reader knows how dense `frames` is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenshotCadence {
    pub name: CadenceName,
    /// The video was checked for a changed screen this often.
    pub interval_ms: Ms,
    /// Scene changes found. `frames` holds fewer of them when they did not all fit.
    pub changes_found: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Frame {
    pub id: String,
    pub t: Ms,
    pub reason: FrameReason,
    /// Other reasons this picture was kept for. Two picks of the same unchanged screen are one frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<FrameReason>,
    #[serde(default)]
    pub annotations: Vec<String>,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_file: Option<String>,
    /// The part of `file` that the drawings of `annotations` point at, `[x, y, w, h]` in video pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<BBox>,
    /// `crop` cut out of `file`, at full size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_file: Option<String>,
    /// The screen just before the first of these drawings started, without any of them on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_file: Option<String>,
    /// Inclusive index range into `transcript.json` `words`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<[u32; 2]>,
}

// ---------------------------------------------------------------- transcript

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerSource {
    Mic,
    System,
    Import,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Speaker {
    /// Stable id: `you`, `call`, or a slug of an imported name such as `priya`.
    pub id: String,
    pub label: String,
    pub source: SpeakerSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    OnDevice,
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UsedFor {
    /// On-device words exist, so the import only supplies speaker names.
    Speakers,
    /// The import is the only transcript.
    Text,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptTrack {
    pub id: TrackId,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_for: Option<UsedFor>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Segment {
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub track: TrackId,
    pub speaker: String,
    pub text: String,
    /// Inclusive index range into `words`. Absent when `granularity` is not `word`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<[u32; 2]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Word {
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub text: String,
    /// A confidence hint from the engine, not a calibrated probability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    pub track: TrackId,
    pub speaker: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Transcript {
    pub schema: String,
    pub language: String,
    pub granularity: Granularity,
    #[serde(default)]
    pub speakers: Vec<Speaker>,
    #[serde(default)]
    pub tracks: Vec<TranscriptTrack>,
    #[serde(default)]
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub words: Vec<Word>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Extra,
}

impl Transcript {
    pub fn empty(language: &str) -> Self {
        Transcript {
            schema: TRANSCRIPT_SCHEMA.into(),
            language: language.into(),
            granularity: Granularity::Word,
            speakers: vec![],
            tracks: vec![],
            segments: vec![],
            words: vec![],
            extra: Extra::new(),
        }
    }

    pub fn speaker_label<'a>(&'a self, id: &'a str) -> &'a str {
        self.speakers.iter().find(|s| s.id == id).map(|s| s.label.as_str()).unwrap_or(id)
    }
}
