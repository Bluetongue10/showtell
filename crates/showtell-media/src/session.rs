//! One recording as it is captured: segments on the wall clock and annotations
//! stamped in wall-clock µs. `session.json` in the work folder is enough to
//! rerun processing after a crash or a failed step.

use crate::capture::{wall_us, Capture, CaptureConfig, SegmentFiles};
use showtell_core::{Annotation, Cadence, Mode};
use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentRecord {
    pub files: SegmentFiles,
    pub spawn_wall_us: u64,
    /// `None` while the segment runs. It stays `None` when the capture or the process died before the
    /// segment was stopped. It then ends where its files do.
    pub stop_wall_us: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WallAnnotation {
    /// `ann` is the draw surface payload: kind, color, bbox and the kind's own fields.
    Drawn { id: String, ann: Value, start_us: u64, end_us: u64, cleared_us: Option<u64> },
    Mark { id: String, wall_us: u64, at: Option<[i32; 2]>, label: Option<String> },
}

/// One of showtell's own windows on top of the screen that X11 records, and while it was there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnWindow {
    /// `[x, y, width, height]` in X11 pixels.
    pub area: [i32; 4],
    pub from_us: u64,
    pub to_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingSession {
    pub id: String,
    pub title: String,
    pub mode: Mode,
    pub created_at: String,
    pub local_stamp: String,
    pub cfg: CaptureConfig,
    #[serde(default, deserialize_with = "cadence_or_default")]
    pub screenshot_cadence: Cadence,
    pub work_dir: PathBuf,
    pub segments: Vec<SegmentRecord>,
    pub annotations: Vec<WallAnnotation>,
    /// Empty when the capture leaves showtell's windows out of the video.
    #[serde(default)]
    pub own_windows: Vec<OwnWindow>,
}

/// A cadence this version does not know, as from a newer one, must not block a kept capture.
fn cadence_or_default<'de, D: Deserializer<'de>>(d: D) -> Result<Cadence, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_else(|e| {
        let default = Cadence::default();
        eprintln!("showtell: warning: the cadence of this capture counts as {default}: {e}");
        default
    }))
}

impl RecordingSession {
    pub fn save(&self) -> Result<()> {
        let p = self.work_dir.join("session.json");
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }

    pub fn load(work_dir: &Path) -> Result<Self> {
        let p = work_dir.join("session.json");
        Ok(serde_json::from_slice(&std::fs::read(&p).with_context(|| format!("read {}", p.display()))?)?)
    }

    /// Start the next segment. `session.json` names it from now on, so the capture can be
    /// processed even when this process dies before it stops the segment.
    pub fn start_segment(&mut self, capture: &mut impl Capture) -> Result<()> {
        let mut files = SegmentFiles::in_dir(&self.work_dir, self.segments.len() + 1, self.cfg.system.is_some());
        let spawn_wall_us = wall_us();
        capture.start_segment(&mut files)?;
        self.segments.push(SegmentRecord { files, spawn_wall_us, stop_wall_us: None });
        if let Err(e) = self.save() {
            self.segments.pop();
            let _ = capture.stop_segment();
            return Err(e);
        }
        Ok(())
    }

    /// Stop the running segment, if there is one, and save the session even when that fails. A
    /// segment that had ended by itself gets no stop time, because it ended before now.
    pub fn stop_segment(&mut self, capture: &mut impl Capture) -> Result<()> {
        let ended = capture.ended().is_some();
        if let Some(segment) = self.segments.last_mut().filter(|s| s.stop_wall_us.is_none() && !ended) {
            segment.stop_wall_us = Some(wall_us());
        }
        let stopped = capture.stop_segment();
        let saved = self.save();
        stopped.and(saved)
    }

    pub fn running(&self) -> Option<&SegmentRecord> {
        self.segments.last().filter(|s| s.stop_wall_us.is_none())
    }

    /// How much had been recorded at `at_us`, by the clock. Processing measures the files instead.
    pub fn recorded_ms(&self, at_us: u64) -> u64 {
        self.segments.iter().map(|s| at_us.min(s.stop_wall_us.unwrap_or(at_us)).saturating_sub(s.spawn_wall_us) / 1000).sum()
    }

    /// Note where showtell's own windows are now. The app calls this several times a second, with the
    /// time of the call before. A stay ends at the first call that does not see the window there, so
    /// the user's screens between two drawings count. A long time between two calls does not end it:
    /// then the app was busy, and nobody knows what was on screen.
    pub fn saw_own_windows(&mut self, areas: &[[i32; 4]], last_look_us: u64, now_us: u64) {
        for &area in areas {
            match self.own_windows.iter_mut().rev().find(|w| w.area == area && [last_look_us, now_us].contains(&w.to_us)) {
                Some(w) => w.to_us = now_us,
                None => self.own_windows.push(OwnWindow { area, from_us: now_us, to_us: now_us }),
            }
        }
    }

    pub fn next_annotation_id(&self, prefix: &str) -> String {
        let n = self
            .annotations
            .iter()
            .filter(|a| match a {
                WallAnnotation::Mark { .. } => prefix == "m",
                WallAnnotation::Drawn { .. } => prefix == "a",
            })
            .count();
        format!("{prefix}{}", n + 1)
    }
}

/// Where each segment sits in bundle time, measured from the captured files.
#[derive(Debug, Clone)]
pub struct Timeline {
    /// (first video frame wall µs, stop wall µs, bundle ms offset)
    pub spans: Vec<(u64, u64, u64)>,
    /// Which of the session's segments each span is. A segment without video has none.
    pub segments: Vec<usize>,
    /// How long, over all segments, the video ended before its segment stopped,
    /// for example because a recorded macOS window closed. Processing holds the
    /// last frame for that time.
    pub video_short_ms: u64,
}

impl Timeline {
    pub fn duration_ms(&self) -> u64 {
        self.spans.last().map(|&(v0, stop, off)| off + (stop.saturating_sub(v0)) / 1000).unwrap_or(0)
    }

    /// Wall-clock µs to bundle ms. Times inside a pause clamp to the cut.
    pub fn to_ms(&self, wall_us: u64) -> u64 {
        for &(v0, stop, off) in &self.spans {
            if wall_us <= stop {
                return off + wall_us.saturating_sub(v0).min(stop - v0) / 1000;
            }
        }
        self.duration_ms()
    }

    pub fn pauses(&self) -> Vec<showtell_core::Pause> {
        self.spans
            .windows(2)
            .map(|w| showtell_core::Pause { t: w[1].2, duration_ms: w[1].0.saturating_sub(w[0].1) / 1000 })
            .collect()
    }
}

pub fn to_annotations(list: &[WallAnnotation], tl: &Timeline) -> Result<Vec<Annotation>> {
    list.iter()
        .map(|a| -> Result<Annotation> {
            match a {
                WallAnnotation::Mark { id, wall_us, at, label } => Ok(Annotation::Mark {
                    id: id.clone(),
                    t: tl.to_ms(*wall_us),
                    label: label.clone(),
                    at: *at,
                }),
                WallAnnotation::Drawn { id, ann, start_us, end_us, cleared_us } => {
                    let mut v = ann.clone();
                    let o = v.as_object_mut().context("annotation payload is not an object")?;
                    o.remove("duration_ms");
                    o.insert("id".into(), id.clone().into());
                    o.insert("t_start".into(), tl.to_ms(*start_us).into());
                    o.insert("t_end".into(), tl.to_ms(*end_us).into());
                    o.insert("t_cleared".into(), cleared_us.map(|c| tl.to_ms(c)).into());
                    serde_json::from_value(v).with_context(|| format!("annotation {id}"))
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_kept_from_before_the_cadence_still_loads() {
        let old = r#"{"id":"1","title":"t","mode":"walkthrough","created_at":"","local_stamp":"","work_dir":"/w","segments":[],"annotations":[],
            "cfg":{"display":":1","width":1280,"height":720,"fps":30,"mic":"","mic_label":"","system":null}}"#;
        let s: RecordingSession = serde_json::from_str(old).unwrap();
        assert_eq!(s.screenshot_cadence, Cadence::Balanced);
        assert!(s.own_windows.is_empty());
    }

    #[test]
    fn a_kept_capture_loads_whatever_its_cadence_says() {
        let load = |cadence: &str| {
            let json = format!(
                r#"{{"id":"1","title":"t","mode":"walkthrough","created_at":"","local_stamp":"","work_dir":"/w","segments":[],"annotations":[],
                "cfg":{{"display":":1","width":1280,"height":720,"fps":30,"mic":"","mic_label":"","system":null}},"screenshot_cadence":{cadence}}}"#
            );
            serde_json::from_str::<RecordingSession>(&json).unwrap().screenshot_cadence.to_string()
        };
        assert_eq!([r#""ultra""#, r#""0.1""#, "null", "1.5", r#""1.5""#, r#""heavy""#].map(load), ["balanced", "balanced", "balanced", "1.5", "1.5", "heavy"]);
    }

    #[test]
    fn own_windows_are_kept_as_stays() {
        let mut s: RecordingSession = serde_json::from_str(
            r#"{"id":"1","title":"t","mode":"meeting","created_at":"","local_stamp":"","work_dir":"/w","segments":[],"annotations":[],
            "cfg":{"display":":1","width":1280,"height":720,"fps":30,"mic":"","mic_label":"","system":null}}"#,
        )
        .unwrap();
        let (capsule, moved, panel) = ([580, 16, 760, 64], [600, 16, 760, 64], [1544, 96, 360, 940]);
        let looks = [(0, &[capsule][..]), (250, &[capsule, panel]), (500, &[moved, panel]), (750, &[moved]), (1000, &[moved, panel]), (12_000, &[moved, panel, panel])];
        let mut before = 0;
        for (ms, areas) in looks {
            s.saw_own_windows(areas, before, ms * 1000);
            before = ms * 1000;
        }
        let got: Vec<_> = s.own_windows.iter().map(|w| (w.area, w.from_us / 1000, w.to_us / 1000)).collect();
        assert_eq!(got, [(capsule, 0, 250), (panel, 250, 500), (moved, 500, 12_000), (panel, 1000, 12_000)]);
    }
}
