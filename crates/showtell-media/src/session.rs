//! One recording as it is captured: segments on the wall clock and annotations
//! stamped in wall-clock µs. `session.json` in the work folder is enough to
//! rerun processing after a crash or a failed step.

use crate::capture::{CaptureConfig, SegmentFiles};
use showtell_core::{Annotation, Cadence, Mode};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentRecord {
    pub files: SegmentFiles,
    pub spawn_wall_us: u64,
    pub stop_wall_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum WallAnnotation {
    /// `ann` is the draw surface payload: kind, color, bbox and the kind's own fields.
    Drawn { id: String, ann: Value, start_us: u64, end_us: u64, cleared_us: Option<u64> },
    Mark { id: String, wall_us: u64, at: Option<[i32; 2]>, label: Option<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingSession {
    pub id: String,
    pub title: String,
    pub mode: Mode,
    pub created_at: String,
    pub local_stamp: String,
    pub cfg: CaptureConfig,
    #[serde(default)]
    pub screenshot_cadence: Cadence,
    pub work_dir: PathBuf,
    pub segments: Vec<SegmentRecord>,
    pub annotations: Vec<WallAnnotation>,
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
    }
}
