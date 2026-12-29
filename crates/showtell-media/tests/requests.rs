//! Each drawing becomes a request: the close-up of what it points at and the screen from before it
//! started, as files in the bundle.

use showtell_core::bundle::{claim_dir, read_bundle};
use showtell_core::*;
use showtell_media::{ffmpeg, pipeline};
use std::path::{Path, PathBuf};
use tiny_skia::Pixmap;

const DURATION_MS: u64 = 6_000;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("showtell-requests-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // testsrc counts up, so a picture says when it was taken.
        ffmpeg::run(&["-f", "lavfi", "-i", "testsrc=size=320x180:rate=30:duration=6", "-pix_fmt", "yuv420p", &dir.join("capture.mp4").to_string_lossy()]).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stroke(id: &str, t_start: Ms, t_end: Ms, bbox: BBox) -> Stroke {
    Stroke { id: id.into(), t_start, t_end, t_cleared: None, color: None, bbox }
}

fn manifest(annotations: Vec<Annotation>) -> Manifest {
    Manifest {
        schema: BUNDLE_SCHEMA.into(),
        id: "A".into(),
        title: "Sync".into(),
        created_at: "2026-12-16T11:31:00Z".into(),
        duration_ms: DURATION_MS,
        mode: Mode::Walkthrough,
        recorder: Recorder { version: String::new(), os: String::new(), capture: String::new(), extra: Default::default() },
        video: Video { file: "video.mp4".into(), width: 320, height: 180, fps: 30, overlay: Overlay::Burned, subtitles: None, extra: Default::default() },
        source: None,
        audio: Audio::default(),
        transcript: TranscriptRef { file: "transcript.json".into(), language: "en".into(), granularity: Granularity::Word, error: None },
        captions: None,
        imports: vec![],
        pauses: vec![],
        frames: keyframes::select_frames(&annotations, &[], DURATION_MS, &[], 20, &keyframes::never_same),
        annotations,
        screenshot_cadence: None,
        contact_sheet: None,
        steps: vec![],
        steps_note: None,
        readme: "README.md".into(),
        extra: Default::default(),
    }
}

fn png(dir: &Path, file: &str) -> Pixmap {
    Pixmap::load_png(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn annotations() -> Vec<Annotation> {
    vec![
        Annotation::Box { stroke: stroke("a1", 2000, 2500, [100, 60, 40, 30]) },
        Annotation::Mark { id: "m1".into(), t: 5700, label: Some("here".into()), at: Some([250, 40]) },
        Annotation::Mark { id: "m2".into(), t: 5900, label: None, at: None },
    ]
}

#[test]
fn a_drawing_gets_a_close_up_cut_from_its_frame_and_a_picture_from_before_it() {
    let s = Scratch::new("pictures");
    let dir = claim_dir(&s.0, "2026-12-16_2231", "Sync", "A").unwrap();
    let mut m = manifest(annotations());
    pipeline::render_and_write(&dir, &mut m, &Transcript::empty("en"), &s.0.join("capture.mp4")).unwrap();

    let (m, _) = read_bundle(&dir).unwrap();
    let frame = |id: &str| m.frames.iter().find(|f| f.annotations.iter().any(|a| a == id)).unwrap();

    let a1 = frame("a1");
    assert_eq!((a1.crop_file.as_deref(), a1.before_file.as_deref()), (Some("frames/a1.crop.png"), Some("frames/a1.before.png")));
    let [x, y, w, h] = a1.crop.unwrap();
    assert_eq!([x, y, w, h], [100 - 16, 60 - 16, 40 + 32, 30 + 32], "the box and a margin of a twentieth of the long side");
    let (whole, crop, before) = (png(&dir, &a1.file), png(&dir, "frames/a1.crop.png"), png(&dir, "frames/a1.before.png"));
    assert_eq!((crop.width(), crop.height()), (w as u32, h as u32));
    assert_eq!((before.width(), before.height()), (320, 180), "the whole screen");
    assert_eq!(crop.pixel(0, 0), whole.pixel(x as u32, y as u32), "the corner of the close-up is that point of the frame");
    assert_eq!(crop.pixel(w as u32 - 1, h as u32 - 1), whole.pixel((x + w - 1) as u32, (y + h - 1) as u32));
    assert_ne!(before.data(), whole.data(), "the video was counting, so it is another moment");

    let m1 = frame("m1");
    assert_eq!((m1.crop.is_some(), m1.crop_file.is_some(), m1.before_file.is_some()), (true, true, false), "a mark has a place but nothing was drawn before it");
    let m2 = frame("m2");
    assert_eq!((m2.crop, m2.crop_file.as_deref(), m2.before_file.as_deref()), (None, None, None), "a mark from the keyboard has no place");
    assert!(m.frames.iter().filter(|f| f.annotations.is_empty()).all(|f| f.crop_file.is_none() && f.before_file.is_none()));
}

#[test]
fn processing_again_leaves_no_request_pictures_of_the_run_before() {
    let s = Scratch::new("again");
    let dir = claim_dir(&s.0, "2026-12-16_2231", "Sync", "A").unwrap();
    let t = Transcript::empty("en");
    pipeline::render_and_write(&dir, &mut manifest(annotations()), &t, &s.0.join("capture.mp4")).unwrap();
    assert!(dir.join("frames/a1.crop.png").is_file() && dir.join("frames/a1.before.png").is_file());

    let dir = claim_dir(&s.0, "2026-12-16_2231", "Sync", "A").unwrap();
    pipeline::render_and_write(&dir, &mut manifest(vec![]), &t, &s.0.join("capture.mp4")).unwrap();
    assert!(!dir.join("frames/a1.crop.png").exists() && !dir.join("frames/a1.before.png").exists());
}
