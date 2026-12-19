use showtell_core::{Cadence, Mode};
use showtell_media::capture::{FfmpegCapture, Resolution, SegmentFiles};
use showtell_media::live::{LiveHandle, LiveSource};
use showtell_media::pipeline::Progress;
use showtell_media::recorder::Phase;
use showtell_media::session::RecordingSession;
use showtell_media::sources::SourceSelection;
use serde::{Deserialize, Serialize};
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
        }
    }
}

fn settings_path() -> PathBuf {
    showtell_media::config_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(settings_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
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
    pub transcriber_ready: bool,
    pub phase: Phase,
    pub mode: Mode,
    pub countdown: u32,
    pub elapsed_ms: u64,
    pub levels: Levels,
    pub no_call_audio: bool,
    pub overlay_visible: bool,
    pub source_name: Option<String>,
    pub source_fallback: Option<String>,
    /// A short sentence about an action that failed while the recording went on.
    pub notice: Option<String>,
    pub processing: Option<Progress>,
    pub review_path: Option<String>,
    pub error: Option<ErrorInfo>,
}

pub enum UndoStep {
    Commit(String),
    Clear(Vec<String>),
}

pub struct Recording {
    pub session: RecordingSession,
    pub capture: FfmpegCapture,
    pub current: Option<(SegmentFiles, u64)>,
    pub done_ms: u64,
    pub undo: Vec<UndoStep>,
    pub live: Option<LiveHandle>,
    pub live_src: Arc<Mutex<LiveSource>>,
    pub last_call_sound_us: u64,
    pub freeze_count: u32,
    /// Logical `[x, y, width, height]` of the monitor holding the recorded source,
    /// where the capsule and transcript go.
    pub monitor: [i32; 4],
}

impl Recording {
    pub fn elapsed_ms(&self) -> u64 {
        self.done_ms + self.current.as_ref().map(|(_, spawn)| (showtell_media::capture::wall_us().saturating_sub(*spawn)) / 1000).unwrap_or(0)
    }
}

pub struct Core {
    pub phase: Phase,
    pub settings: Settings,
    pub countdown: u32,
    pub countdown_gen: u64,
    pub rec: Option<Recording>,
    pub levels: Levels,
    pub no_call_audio: bool,
    pub overlay_visible: bool,
    pub active_source_name: Option<String>,
    pub source_fallback: Option<String>,
    pub notice: Option<String>,
    pub processing: Option<Progress>,
    pub review_path: Option<PathBuf>,
    pub error: Option<ErrorInfo>,
    pub last_session_dir: Option<PathBuf>,
}

impl Core {
    pub fn new() -> Self {
        Core {
            phase: Phase::Idle,
            settings: Settings::load(),
            countdown: 0,
            countdown_gen: 0,
            rec: None,
            levels: Levels { mic: 0.0, system: 0.0 },
            no_call_audio: false,
            overlay_visible: true,
            active_source_name: None,
            source_fallback: None,
            notice: None,
            processing: None,
            review_path: None,
            error: None,
            last_session_dir: None,
        }
    }

    pub fn snapshot(&self) -> AppState {
        AppState {
            system_audio: self.settings.system_audio,
            can_reprocess: self.last_session_dir.is_some(),
            transcriber_ready: crate::actions::engine_ready(),
            phase: self.phase,
            mode: self.rec.as_ref().map(|r| r.session.mode).unwrap_or(self.settings.mode),
            countdown: self.countdown,
            elapsed_ms: self.rec.as_ref().map(|r| r.elapsed_ms()).unwrap_or(0),
            levels: self.levels.clone(),
            no_call_audio: self.no_call_audio,
            overlay_visible: self.overlay_visible,
            source_name: self.rec.as_ref().map(|r| r.session.cfg.source_name()).or_else(|| self.active_source_name.clone()),
            source_fallback: self.source_fallback.clone(),
            notice: self.notice.clone(),
            processing: self.processing.clone(),
            review_path: self.review_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            error: self.error.clone(),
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
}
