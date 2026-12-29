use crate::shortcuts::Shortcuts;
use showtell_core::{Cadence, Mode};
use showtell_media::capture::{wall_us, CaptureConfig, FfmpegCapture, Resolution};
use showtell_media::live::{LiveHandle, LiveSource};
use showtell_media::mics::Mic;
use showtell_media::pipeline::Progress;
use showtell_media::recorder::Phase;
use showtell_media::session::RecordingSession;
use showtell_media::sources::SourceSelection;
use showtell_media::steps::Watch;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub mode: Mode,
    pub system_audio: bool,
    pub live: bool,
    pub overlay_layout: String,
    #[serde(default)]
    pub resolution: Resolution,
    #[serde(default)]
    pub source: SourceSelection,
    /// How often processing looks for a changed screen.
    #[serde(default)]
    pub screenshot_cadence: Cadence,
    #[serde(default)]
    pub shortcuts: Shortcuts,
    /// The microphone to record. `None` is the system default.
    #[serde(default)]
    pub mic: Option<Mic>,
    /// Note the app in front and each click as repro steps. Keys are never recorded.
    #[serde(default = "on")]
    pub steps: bool,
    #[serde(default)]
    pub countdown_s: Countdown,
}

fn on() -> bool {
    true
}

/// Seconds counted down before a recording starts, 0 to 3. With 0 it starts at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Countdown(u32);

impl Countdown {
    pub const MAX: u32 = 3;

    pub fn secs(self) -> u32 {
        self.0
    }
}

impl Default for Countdown {
    fn default() -> Self {
        Countdown(Self::MAX)
    }
}

impl<'de> Deserialize<'de> for Countdown {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let secs = u32::deserialize(d)?;
        if secs > Self::MAX {
            return Err(serde::de::Error::custom(format!("the countdown is 0 to {} seconds, not {secs}", Self::MAX)));
        }
        Ok(Countdown(secs))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::Walkthrough,
            system_audio: false,
            live: false,
            overlay_layout: "side".into(),
            resolution: Resolution::default(),
            source: SourceSelection::default(),
            screenshot_cadence: Cadence::default(),
            shortcuts: Shortcuts::default(),
            mic: None,
            steps: true,
            countdown_s: Countdown::default(),
        }
    }
}

fn settings_path() -> PathBuf {
    showtell_media::config_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(settings_path()).map(|b| Self::read(&b)).unwrap_or_default()
    }

    /// The saved settings over the defaults. A value that this version cannot read, as from a newer
    /// one, leaves its setting at the default and the others as saved.
    fn read(json: &[u8]) -> Self {
        let saved: Map<String, Value> = serde_json::from_slice(json).unwrap_or_else(|e| {
            eprintln!("showtell: warning: settings.json cannot be read, so the defaults apply: {e}");
            Map::new()
        });
        let mut settings = Settings::default();
        for (name, value) in saved {
            let mut next = serde_json::to_value(&settings).expect("settings are plain JSON");
            next[&name] = value;
            match serde_json::from_value(next) {
                Ok(s) => settings = s,
                Err(e) => eprintln!("showtell: warning: settings.json: {name} keeps its default: {e}"),
            }
        }
        settings
    }
    pub fn save(&self) {
        let p = settings_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_vec_pretty(self).unwrap());
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Levels {
    pub mic: f32,
    pub system: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorInfo {
    pub step: String,
    pub message: String,
}

/// What every window renders.
#[derive(Debug, Clone, Serialize)]
pub struct AppState {
    pub system_audio: bool,
    pub can_reprocess: bool,
    /// Whether the speech model is in memory. It loads when a recording starts and goes after a while unused.
    pub transcriber: showtell_media::keeper::Status,
    pub phase: Phase,
    pub mode: Mode,
    /// The seconds left in the countdown.
    pub countdown: u32,
    /// The countdown the user chose. 0 means a recording starts at once.
    pub countdown_s: u32,
    pub elapsed_ms: u64,
    pub levels: Levels,
    pub no_call_audio: bool,
    /// Why the mic is not heard while recording: it could not be recorded, or nothing came from it for 10 s.
    pub no_mic_audio: Option<String>,
    pub overlay_visible: bool,
    pub source_name: Option<String>,
    pub source_fallback: Option<String>,
    /// What went wrong while recording, when the recording goes on or what there is of it is kept.
    pub notice: Option<String>,
    pub processing: Option<Progress>,
    pub review_path: Option<String>,
    pub error: Option<ErrorInfo>,
    /// The panel was closed while a bundle was being made, and the app closes when that is done.
    pub closing: bool,
}

pub enum UndoStep {
    Commit(String),
    Clear(Vec<String>),
}

pub struct Recording {
    pub session: RecordingSession,
    pub capture: FfmpegCapture,
    pub undo: Vec<UndoStep>,
    pub live: Option<LiveHandle>,
    pub live_src: Arc<Mutex<LiveSource>>,
    pub last_call_sound_us: u64,
    pub last_mic_sound_us: u64,
    /// When the ticker last looked for showtell's own windows.
    pub last_look_us: u64,
    /// How many drawings are done.
    pub drawings: u32,
    /// Logical `[x, y, width, height]` of the monitor holding the recorded source,
    /// where the capsule and transcript go.
    pub monitor: [i32; 4],
    /// Notes repro steps until the recording is dropped. `None` when they are turned off.
    pub watch: Option<Watch>,
}

impl Recording {
    pub fn elapsed_ms(&self) -> u64 {
        self.session.recorded_ms(wall_us())
    }
}

/// What a start found when it looked at the screen, kept for when the countdown ends.
pub struct Prepared {
    pub cfg: CaptureConfig,
    /// Logical `[x, y, width, height]` of the monitor holding the source.
    pub monitor: [i32; 4],
    /// Says so when the saved mic is gone and the default records.
    pub mic_fallback: Option<String>,
}

pub struct Core {
    pub phase: Phase,
    pub settings: Settings,
    pub countdown: u32,
    pub countdown_gen: u64,
    /// Set from a start until the recording begins or the countdown is cancelled.
    pub prepared: Option<Prepared>,
    pub rec: Option<Recording>,
    pub levels: Levels,
    pub no_call_audio: bool,
    pub no_mic_audio: Option<String>,
    pub overlay_visible: bool,
    pub active_source_name: Option<String>,
    pub source_fallback: Option<String>,
    pub notice: Option<String>,
    pub processing: Option<Progress>,
    pub review_path: Option<PathBuf>,
    pub error: Option<ErrorInfo>,
    pub last_session_dir: Option<PathBuf>,
    /// How many imports are running.
    pub imports: usize,
    pub closing: bool,
}

impl Core {
    pub fn new() -> Self {
        Core {
            phase: Phase::Idle,
            settings: Settings::load(),
            countdown: 0,
            countdown_gen: 0,
            prepared: None,
            rec: None,
            levels: Levels { mic: 0.0, system: 0.0 },
            no_call_audio: false,
            no_mic_audio: None,
            overlay_visible: true,
            active_source_name: None,
            source_fallback: None,
            notice: None,
            processing: None,
            review_path: None,
            error: None,
            last_session_dir: None,
            imports: 0,
            closing: false,
        }
    }

    /// Whether leaving now would throw away a bundle that is being made.
    pub fn is_making(&self) -> bool {
        self.phase == Phase::Processing || self.imports > 0
    }

    pub fn snapshot(&self) -> AppState {
        AppState {
            system_audio: self.settings.system_audio,
            can_reprocess: self.last_session_dir.is_some(),
            transcriber: crate::actions::transcriber(),
            phase: self.phase,
            mode: self.rec.as_ref().map(|r| r.session.mode).unwrap_or(self.settings.mode),
            countdown: self.countdown,
            countdown_s: self.settings.countdown_s.secs(),
            elapsed_ms: self.rec.as_ref().map(|r| r.elapsed_ms()).unwrap_or(0),
            levels: self.levels.clone(),
            no_call_audio: self.no_call_audio,
            no_mic_audio: self.no_mic_audio.clone(),
            overlay_visible: self.overlay_visible,
            source_name: self.rec.as_ref().map(|r| r.session.cfg.source_name()).or_else(|| self.active_source_name.clone()),
            source_fallback: self.source_fallback.clone(),
            notice: self.notice.clone(),
            processing: self.processing.clone(),
            review_path: self.review_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            error: self.error.clone(),
            closing: self.closing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_source_selection_and_load_legacy_json() {
        let legacy = r#"{"mode":"walkthrough","system_audio":false,"live":false,"overlay_layout":"side","resolution":"720p"}"#;
        let s: Settings = serde_json::from_str(legacy).unwrap();
        assert_eq!(s.resolution, Resolution::P720);
        assert_eq!(s.source, SourceSelection::main_display());

        let mut next = s;
        next.source = SourceSelection::window("4123", Some("Safari".into()), Some("Checkout".into()));
        let json = serde_json::to_string(&next).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.source, next.source);
    }

    #[test]
    fn a_value_that_cannot_be_read_costs_only_its_own_setting() {
        let saved = |cadence: &str, resolution: &str| {
            let json = format!(
                r#"{{"mode":"meeting","system_audio":true,"live":true,"overlay_layout":"caption","resolution":{resolution},
                "source":{{"kind":"window","id":"4123","app":"Zoom"}},"screenshot_cadence":{cadence},"from_a_newer_version":1}}"#
            );
            Settings::read(json.as_bytes())
        };
        let cadence = |text: &str| text.parse::<Cadence>().unwrap();
        for (written, used) in [(r#""ultra""#, "balanced"), (r#""0.1""#, "balanced"), ("60", "balanced"), ("null", "balanced"), ("1.5", "1.5"), ("2", "2"), (r#""lite""#, "lite")] {
            let s = saved(written, r#""720p""#);
            assert_eq!(s.screenshot_cadence, cadence(used), "{written}");
            assert_eq!((s.mode, s.system_audio, s.live, s.overlay_layout.as_str(), s.resolution), (Mode::Meeting, true, true, "caption", Resolution::P720), "{written}");
            assert_eq!(s.source, SourceSelection::window("4123", Some("Zoom".into()), None), "{written}");
        }
        let s = saved(r#""heavy""#, r#""8k""#);
        assert_eq!((s.resolution, s.screenshot_cadence, s.mode), (Resolution::P1080, Cadence::Heavy, Mode::Meeting));
        let partly = Settings::read(br#"{"mode":"meeting","overlay_layout":7}"#);
        assert_eq!((partly.mode, partly.overlay_layout.as_str()), (Mode::Meeting, "side"));
        for nothing in ["", "[]", "{"] {
            assert_eq!(Settings::read(nothing.as_bytes()).mode, Mode::Walkthrough);
        }
    }

    #[test]
    fn settings_round_trip_the_cadence_and_old_files_load_as_balanced() {
        let old = r#"{"mode":"meeting","system_audio":true,"live":true,"overlay_layout":"bar","resolution":"720p"}"#;
        let mut s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!((s.screenshot_cadence, s.mode, s.system_audio), (Cadence::Balanced, Mode::Meeting, true));
        for (text, json) in [("heavy", r#""heavy""#), ("1.5", r#""1.5""#)] {
            s.screenshot_cadence = text.parse().unwrap();
            let v = serde_json::to_value(&s).unwrap();
            assert_eq!(v["screenshot_cadence"].to_string(), json);
            let back: Settings = serde_json::from_value(v).unwrap();
            assert_eq!(back.screenshot_cadence, s.screenshot_cadence);
        }
    }

    #[test]
    fn the_chosen_mic_survives_a_restart_and_old_files_get_the_default() {
        let chosen = Settings { mic: Some(Mic { id: "alsa_input.usb-Shure_MV7".into(), name: "Shure MV7".into() }), ..Default::default() };
        assert_eq!(Settings::read(&serde_json::to_vec(&chosen).unwrap()).mic, chosen.mic);
        let old = Settings::read(br#"{"mode":"meeting","system_audio":true,"live":true,"overlay_layout":"caption","resolution":"720p"}"#);
        assert_eq!((old.mic, old.mode), (None, Mode::Meeting), "the system default");
        let odd = Settings::read(br#"{"mode":"meeting","mic":"USB"}"#);
        assert_eq!((odd.mic, odd.mode), (None, Mode::Meeting), "a mic this version cannot read costs only itself");
    }

    #[test]
    fn repro_steps_are_on_until_turned_off_and_stay_off() {
        let old = Settings::read(br#"{"mode":"walkthrough","system_audio":false,"live":false,"overlay_layout":"side"}"#);
        assert!(old.steps, "settings from before steps record them");
        let off = Settings { steps: false, ..Default::default() };
        assert!(!Settings::read(&serde_json::to_vec(&off).unwrap()).steps);
        let from_panel: Settings = serde_json::from_str(r#"{"mode":"meeting","system_audio":true,"live":true,"overlay_layout":"side","steps":false}"#).unwrap();
        assert!(!from_panel.steps);
        assert!(Settings::read(br#"{"steps":"no"}"#).steps, "a value that cannot be read keeps the default");
    }

    #[test]
    fn shortcuts_survive_a_restart_and_old_files_get_the_defaults() {
        let mut chosen = Settings { live: true, ..Default::default() };
        chosen.shortcuts = serde_json::from_value(serde_json::json!({ "draw": "Ctrl+Alt+K", "panel": "F9" })).unwrap();
        let back = Settings::read(&serde_json::to_vec(&chosen).unwrap());
        assert_eq!((back.live, &back.shortcuts), (true, &chosen.shortcuts));

        // As written before shortcuts could be changed.
        let old = Settings::read(br#"{"mode":"meeting","system_audio":true,"live":true,"overlay_layout":"caption","resolution":"720p"}"#);
        assert_eq!((old.mode, old.overlay_layout.as_str()), (Mode::Meeting, "caption"));
        assert_eq!(old.shortcuts, Shortcuts::default());
        assert_eq!(Settings::read(br#"{"live":true,"shortcuts":7}"#).shortcuts, Shortcuts::default());
    }

    #[test]
    fn the_countdown_survives_a_restart_and_old_files_count_down_3_s() {
        for secs in 0..=3 {
            let chosen: Settings = serde_json::from_value(serde_json::json!({ "mode": "meeting", "system_audio": true, "live": true, "overlay_layout": "side", "countdown_s": secs })).unwrap();
            let back = Settings::read(&serde_json::to_vec(&chosen).unwrap());
            assert_eq!((back.countdown_s.secs(), back.mode), (secs, Mode::Meeting));
            assert_eq!(serde_json::to_value(&back).unwrap()["countdown_s"], secs);
        }
        // As written before the countdown could be changed.
        let old = Settings::read(br#"{"mode":"meeting","system_audio":true,"live":true,"overlay_layout":"caption","resolution":"720p"}"#);
        assert_eq!((old.countdown_s.secs(), old.overlay_layout.as_str()), (3, "caption"));
        // Out of range or not a number: only the countdown keeps its default.
        for bad in ["4", "-1", "1.5", r#""2""#, "null"] {
            let s = Settings::read(format!(r#"{{"live":true,"countdown_s":{bad}}}"#).as_bytes());
            assert_eq!((s.countdown_s.secs(), s.live), (3, true), "{bad}");
        }
        assert!(serde_json::from_str::<Settings>(r#"{"mode":"walkthrough","system_audio":false,"live":false,"overlay_layout":"side","countdown_s":9}"#).is_err());
    }
}
