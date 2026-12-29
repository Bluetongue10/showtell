//! Processing a kept capture again puts new pictures in the place of the old ones.

use showtell_core::bundle::{claim_dir, read_bundle};
use showtell_core::*;
use showtell_media::{ffmpeg, pipeline};
use std::path::{Path, PathBuf};

const DURATION_MS: u64 = 6_000;

struct Scratch {
    library: PathBuf,
    video: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let library = std::env::temp_dir().join(format!("showtell-again-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&library);
        std::fs::create_dir_all(&library).unwrap();
        let video = library.join("capture.mp4");
        ffmpeg::run(&["-f", "lavfi", "-i", "testsrc=size=320x180:rate=30:duration=6", "-pix_fmt", "yuv420p", &video.to_string_lossy()]).unwrap();
        Scratch { library, video }
    }

    fn claim(&self) -> PathBuf {
        claim_dir(&self.library, "2026-12-16_2231", "Sync", "A").unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.library);
    }
}

/// What processing has ready when it starts to render, with a scene change at each of `changes`.
fn manifest(changes: &[Ms]) -> Manifest {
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
        annotations: vec![],
        frames: keyframes::select_frames(&[], &[], DURATION_MS, changes, 20, &keyframes::never_same),
        screenshot_cadence: None,
        contact_sheet: None,
        steps: vec![],
        steps_note: None,
        readme: "README.md".into(),
        extra: Default::default(),
    }
}

fn pictures(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir.join("frames")).unwrap().map(|f| format!("frames/{}", f.unwrap().file_name().to_str().unwrap())).collect();
    names.sort();
    names
}

fn sheet_size(dir: &Path) -> (u32, u32) {
    let sheet = tiny_skia::Pixmap::load_png(dir.join("contact-sheet.png")).unwrap();
    (sheet.width(), sheet.height())
}

#[test]
fn the_bundle_holds_only_the_pictures_of_the_last_run() {
    let s = Scratch::new("fewer");
    let dir = s.claim();
    let t = Transcript::empty("en");
    pipeline::render_and_write(&dir, &mut manifest(&[1000, 2000, 3000, 4000]), &t, &s.video).unwrap();
    assert_eq!(pictures(&dir).len(), 6);
    assert_eq!(sheet_size(&dir), (4 * 480 + 5 * 6, 2 * 270 + 3 * 6));

    // What a run that died while it made the sheet leaves behind.
    std::fs::create_dir(dir.join(".sheet")).unwrap();
    for i in 1..=8 {
        std::fs::copy(dir.join("frames/f01.png"), dir.join(format!(".sheet/t{i:02}.png"))).unwrap();
    }
    let dir = s.claim();
    pipeline::render_and_write(&dir, &mut manifest(&[]), &t, &s.video).unwrap();
    assert_eq!(pictures(&dir), ["frames/f01.png", "frames/f02.png"]);
    assert_eq!(sheet_size(&dir), (2 * 480 + 3 * 6, 270 + 2 * 6), "two tiles");
    assert!(!dir.join(".sheet").exists());
    let (m, _) = read_bundle(&dir).unwrap();
    assert_eq!(m.frames.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), pictures(&dir));
}

#[test]
fn a_run_that_fails_leaves_no_manifest_for_the_old_pictures_and_its_folder_is_found_again() {
    let s = Scratch::new("fails");
    let dir = s.claim();
    let t = Transcript::empty("en");
    pipeline::render_and_write(&dir, &mut manifest(&[1000]), &t, &s.video).unwrap();
    pipeline::render_and_write(&dir, &mut manifest(&[]), &t, Path::new("/nonexistent.mp4")).unwrap_err();
    assert!(!dir.join("manifest.json").exists(), "it names pictures that are gone");
    assert_eq!(s.claim(), dir, "a retry gets the same folder");
}

#[cfg(unix)]
#[test]
fn clearing_the_pictures_never_follows_a_link() {
    let s = Scratch::new("link");
    let dir = s.claim();
    let outside = s.library.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("mine.txt"), "mine").unwrap();
    // `claim` refuses such a bundle, and this holds for a link made after that too.
    for name in ["frames", ".sheet", ".cache"] {
        std::os::unix::fs::symlink(&outside, dir.join(name)).unwrap();
    }
    std::os::unix::fs::symlink(outside.join("mine.txt"), dir.join("contact-sheet.png")).unwrap();
    pipeline::render_and_write(&dir, &mut manifest(&[]), &Transcript::empty("en"), &s.video).unwrap();
    let left: Vec<_> = std::fs::read_dir(&outside).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(left, ["mine.txt"]);
    assert_eq!(std::fs::read_to_string(outside.join("mine.txt")).unwrap(), "mine");
    assert!(dir.join("frames").symlink_metadata().unwrap().is_dir());
}
