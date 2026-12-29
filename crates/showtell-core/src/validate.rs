use std::collections::HashSet;
use std::fs::FileType;
use std::io;
use std::path::{Component, Path};

use crate::model::{Manifest, Transcript, BUNDLE_SCHEMA, TRANSCRIPT_SCHEMA};

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

pub(crate) const TIME_SLACK_MS: u64 = 1000;
const MAX_FRAMES: usize = 20;

pub fn validate_bundle(dir: &Path) -> Report {
    let mut r = Report::default();
    let dir = &dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let Some(m) = parse::<Manifest>(dir, "manifest.json", &mut r) else {
        return r;
    };
    if let Err(e) = contained(dir) {
        r.errors.push(e.to_string());
        return r;
    }
    if m.schema != BUNDLE_SCHEMA {
        r.errors.push(format!("manifest.json: schema is {:?}, expected {BUNDLE_SCHEMA:?}", m.schema));
    }

    let mut refs: Vec<(String, &str)> = vec![
        ("video.file".into(), &m.video.file),
        ("transcript.file".into(), &m.transcript.file),
        ("readme".into(), &m.readme),
    ];
    if let Some(c) = &m.captions {
        refs.push(("captions".into(), c));
    }
    if let Some(c) = &m.contact_sheet {
        refs.push(("contact_sheet".into(), c));
    }
    for t in &m.audio.tracks {
        refs.push((format!("audio.tracks[{:?}].file", t.id), &t.file));
    }
    for (i, imp) in m.imports.iter().enumerate() {
        refs.push((format!("imports[{i}].file"), &imp.file));
    }
    for f in &m.frames {
        refs.push((format!("frames[{}].file", f.id), &f.file));
        if let Some(c) = &f.clean_file {
            refs.push((format!("frames[{}].clean_file", f.id), c));
        }
        if let Some(c) = &f.crop_file {
            refs.push((format!("frames[{}].crop_file", f.id), c));
        }
        if let Some(c) = &f.before_file {
            refs.push((format!("frames[{}].before_file", f.id), c));
        }
    }
    for (field, rel) in &refs {
        check_file(dir, field, rel, &mut r);
    }

    let limit = m.duration_ms + TIME_SLACK_MS;
    let check_t = |what: String, t: u64, r: &mut Report| {
        if t > limit {
            r.errors.push(format!("{what}: {t} ms is past duration_ms {} (+{TIME_SLACK_MS} ms slack)", m.duration_ms));
        }
    };

    let mut ids = HashSet::new();
    for a in &m.annotations {
        if !ids.insert(a.id()) {
            r.errors.push(format!("annotations: duplicate id {:?}", a.id()));
        }
        if let Some(s) = a.stroke() {
            check_t(format!("annotation {} t_start", s.id), s.t_start, &mut r);
            check_t(format!("annotation {} t_end", s.id), s.t_end, &mut r);
            if let Some(c) = s.t_cleared {
                check_t(format!("annotation {} t_cleared", s.id), c, &mut r);
            }
            if s.t_start > s.t_end {
                r.errors.push(format!("annotation {}: t_start {} after t_end {}", s.id, s.t_start, s.t_end));
            }
            if s.bbox[2] < 0 || s.bbox[3] < 0 {
                r.errors.push(format!("annotation {}: negative bbox size {:?}", s.id, s.bbox));
            }
        } else {
            check_t(format!("annotation {} t", a.id()), a.t(), &mut r);
        }
    }
    for p in &m.pauses {
        check_t("pause t".into(), p.t, &mut r);
    }
    for s in &m.steps {
        check_t("step t".into(), s.t(), &mut r);
    }
    for f in &m.frames {
        check_t(format!("frame {} t", f.id), f.t, &mut r);
        if f.crop_file.is_some() != f.crop.is_some() {
            r.errors.push(format!("frame {}: crop_file and crop go together, and only one is set", f.id));
        }
        for a in &f.annotations {
            if !ids.contains(a.as_str()) {
                r.errors.push(format!("frame {}: references unknown annotation {a:?}", f.id));
            }
        }
    }
    if m.frames.len() > MAX_FRAMES {
        r.warnings.push(format!("{} frames; agents read at most {MAX_FRAMES} images per turn", m.frames.len()));
    }
    r.warnings.extend(crate::readme::gaps(&m));

    let Some(t) = parse::<Transcript>(dir, &m.transcript.file, &mut r) else {
        return r;
    };
    if t.schema != TRANSCRIPT_SCHEMA {
        r.errors.push(format!("{}: schema is {:?}, expected {TRANSCRIPT_SCHEMA:?}", m.transcript.file, t.schema));
    }
    if t.granularity != m.transcript.granularity {
        r.warnings.push(format!("transcript granularity {:?} differs from manifest {:?}", t.granularity, m.transcript.granularity));
    }
    let n = t.words.len();
    let check_range = |what: String, range: Option<[u32; 2]>, r: &mut Report| {
        if let Some([a, b]) = range {
            if a > b || b as usize >= n {
                r.errors.push(format!("{what}: word range [{a}, {b}] out of bounds for {n} words"));
            }
        }
    };
    for f in &m.frames {
        check_range(format!("frame {}", f.id), f.words, &mut r);
    }
    let speakers: HashSet<&str> = t.speakers.iter().map(|s| s.id.as_str()).collect();
    let mut prev = 0;
    for (i, s) in t.segments.iter().enumerate() {
        check_range(format!("segment {i}"), s.words, &mut r);
        check_t(format!("segment {i} end_ms"), s.end_ms, &mut r);
        if s.start_ms > s.end_ms {
            r.errors.push(format!("segment {i}: start_ms {} after end_ms {}", s.start_ms, s.end_ms));
        }
        if s.start_ms < prev {
            r.errors.push(format!("segment {i}: start_ms {} before previous segment's {prev}; segments must be sorted", s.start_ms));
        }
        prev = s.start_ms;
        if !speakers.contains(s.speaker.as_str()) {
            r.warnings.push(format!("segment {i}: speaker {:?} not in speakers", s.speaker));
        }
    }
    for (i, w) in t.words.iter().enumerate() {
        check_t(format!("word {i} end_ms"), w.end_ms, &mut r);
        if w.start_ms > w.end_ms {
            r.errors.push(format!("word {i}: start_ms {} after end_ms {}", w.start_ms, w.end_ms));
        }
    }
    if t.words.iter().any(|w| !speakers.contains(w.speaker.as_str())) {
        r.warnings.push("some words name a speaker not in speakers".into());
    }
    r
}

fn parse<T: serde::de::DeserializeOwned>(dir: &Path, rel: &str, r: &mut Report) -> Option<T> {
    if !safe_rel(rel) {
        r.errors.push(format!("{rel}: path must be relative and stay inside the bundle"));
        return None;
    }
    let path = dir.join(rel);
    let bytes = match kind_inside(dir, &path).and_then(|_| std::fs::read(&path)) {
        Ok(b) => b,
        Err(e) => {
            r.errors.push(format!("{rel}: {e}"));
            return None;
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(v) => Some(v),
        Err(e) => {
            r.errors.push(format!("{rel}: {e}"));
            None
        }
    }
}

fn check_file(dir: &Path, field: &str, rel: &str, r: &mut Report) {
    if !safe_rel(rel) {
        r.errors.push(format!("{field}: {rel:?} must be relative and stay inside the bundle"));
    } else if !dir.join(rel).is_file() {
        r.errors.push(format!("{field}: {rel} does not exist"));
    }
}

pub(crate) fn safe_rel(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// What is at `path` in the bundle at `dir`, which must be canonical. A link that leads out of the
/// bundle is an error, because reading it shows a file that is not the recording's and writing to it
/// changes one. So is a link to nothing, which a write would create, and a pipe, which can keep a
/// reader waiting for ever.
pub(crate) fn kind_inside(dir: &Path, path: &Path) -> io::Result<FileType> {
    let kind = path.symlink_metadata()?.file_type();
    if kind.is_symlink() && !path.canonicalize().is_ok_and(|to| to.starts_with(dir)) {
        return Err(io::Error::other("this link leads out of the recording or to nothing"));
    }
    if !(kind.is_symlink() || kind.is_file() || kind.is_dir()) {
        return Err(io::Error::other("this is not a file, a folder or a link"));
    }
    Ok(kind)
}

/// Refuses a bundle with anything in it that `kind_inside` refuses. After this, every path that
/// passes `safe_rel` stays inside the bundle, whether the manifest names it or not.
pub(crate) fn contained(dir: &Path) -> io::Result<()> {
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let named = |path: &Path, e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
        let entries = match std::fs::read_dir(&folder) {
            // Gone since it was listed, as when another process has just finished with a file.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            // Files in a folder that cannot be listed may still open, so this is an error.
            entries => entries.map_err(|e| named(&folder, e))?,
        };
        for entry in entries {
            let path = entry.map_err(|e| named(&folder, e))?.path();
            match kind_inside(dir, &path) {
                Ok(kind) if kind.is_dir() => folders.push(path),
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(named(&path, e)),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_from_before_the_screenshot_cadence_load_validate_and_stay_as_they_were() {
        for name in ["meeting", "walkthrough"] {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles").join(format!("{name}.showtell"));
            let report = validate_bundle(&dir);
            assert!(report.ok(), "{name}: {:?}", report.errors);
            let (m, _) = crate::bundle::read_bundle(&dir).unwrap();
            assert_eq!(m.screenshot_cadence, None);
            assert!(!serde_json::to_string(&m).unwrap().contains("screenshot_cadence"));
            let json = serde_json::to_string(&m).unwrap();
            assert!(!["crop", "before_file", "also", "missing", "error", "steps", "steps_note", "scale"].iter().any(|key| json.contains(&format!("\"{key}\""))), "{name}: a bundle from before requests and steps gains no keys");
            assert!(report.warnings.is_empty(), "{name}: {:?}", report.warnings);
        }
    }

    #[test]
    fn request_pictures_are_files_of_the_bundle_and_a_close_up_has_its_area() {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles/walkthrough.showtell");
        let dir = std::env::temp_dir().join(format!("showtell-validate-requests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("frames")).unwrap();
        std::fs::create_dir_all(dir.join("audio")).unwrap();
        for sub in ["", "frames", "audio"] {
            for f in std::fs::read_dir(from.join(sub)).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()) {
                std::fs::copy(&f, dir.join(sub).join(f.file_name().unwrap())).unwrap();
            }
        }
        let (mut m, t) = crate::bundle::read_bundle(&from).unwrap();
        std::fs::copy(from.join("frames/f02.png"), dir.join("frames/a1.crop.png")).unwrap();
        let write = |m: &Manifest| crate::bundle::write_bundle_files(&dir, m, &t).unwrap();
        m.frames[1].crop_file = Some("frames/a1.crop.png".into());
        m.frames[1].crop = Some([1048, 0, 232, 126]);
        m.frames[1].before_file = Some("frames/a1.before.png".into());
        write(&m);
        let errors = validate_bundle(&dir).errors;
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("frames[f02].before_file") && errors[0].contains("a1.before.png"), "{errors:?}");

        std::fs::copy(from.join("frames/f02.png"), dir.join("frames/a1.before.png")).unwrap();
        assert!(validate_bundle(&dir).ok(), "{:?}", validate_bundle(&dir).errors);
        m.frames[1].crop = None;
        write(&m);
        assert!(validate_bundle(&dir).errors.iter().any(|e| e.contains("crop_file and crop go together")));

        m.frames[1].crop = Some([1048, 0, 232, 126]);
        let click = |t| crate::model::Step::Click { t, button: crate::model::MouseButton::Left, at: [1180, 36], app: None, title: None };
        m.steps = vec![click(7_120)];
        write(&m);
        assert!(validate_bundle(&dir).ok(), "{:?}", validate_bundle(&dir).errors);
        m.steps.push(click(m.duration_ms + 5_000));
        write(&m);
        assert!(validate_bundle(&dir).errors.iter().any(|e| e.starts_with("step t:") && e.contains("past duration_ms")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
