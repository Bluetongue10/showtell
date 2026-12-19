//! A capture never outlives the process that started it, whether that process is killed or asked
//! to leave, and what it recorded can be processed. A capture that ends before that is noticed.

use showtell_core::{Mode, SourceKind};
use showtell_media::capture::{Backend, Capture, CaptureConfig, FfmpegCapture};
use showtell_media::pipeline::measure_timeline;
use showtell_media::process::quit_requests;
use showtell_media::session::RecordingSession;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

const DIR: &str = "SHOWTELL_TEST_RECORD_IN";

/// A recording in `dir` whose screen is made up by a stand-in for the macOS helper.
fn session(dir: &Path) -> RecordingSession {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::env::set_var("SHOWTELL_SCK", manifest.join("tests/fake-sck.py"));
    let cfg = CaptureConfig {
        backend: Backend::ScreenCaptureKit,
        display: "1".into(),
        display_name: None,
        source_kind: SourceKind::Display,
        source_id: None,
        source_app: None,
        source_title: None,
        source_bounds: None,
        width: 320,
        height: 200,
        source_px: None,
        fps: 30,
        mic: String::new(),
        mic_label: "fake".into(),
        // Its player never ends by itself, so ffmpeg does not run out of input when the helper leaves.
        // macOS ties only the helper, so there this would fail for a file that only tests use.
        fake_mic: cfg!(target_os = "linux").then(|| manifest.join("../../fixtures/audio/narration.wav")),
        system: None,
    };
    RecordingSession {
        id: "ENDS".into(),
        title: "ends".into(),
        mode: Mode::Walkthrough,
        created_at: String::new(),
        local_stamp: String::new(),
        cfg,
        screenshot_cadence: Default::default(),
        work_dir: dir.to_path_buf(),
        segments: vec![],
        annotations: vec![],
        own_windows: vec![],
    }
}

/// Not a test of its own: two below run it in a process they can end.
#[test]
fn records_until_it_is_asked_to_leave() {
    let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else { return };
    let mut session = session(&dir);
    let asked_to_leave = quit_requests().unwrap();
    // The app starts recordings on threads that end right after, as this one does.
    let (mut session, mut capture) = std::thread::spawn(move || {
        let mut capture = FfmpegCapture::new(session.cfg.clone(), dir.join("ffmpeg.log"));
        session.start_segment(&mut capture).unwrap();
        (session, capture)
    })
    .join()
    .unwrap();
    asked_to_leave.recv().unwrap();
    session.stop_segment(&mut capture).unwrap();
}

/// The processes with `dir` in their command line, which are ffmpeg and the capture helper.
fn capturing(dir: &Path) -> Vec<String> {
    let out = Command::new("ps").args(["-axww", "-o", "pid=,command="]).output().unwrap();
    let dir = dir.to_string_lossy();
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains(&*dir)).map(str::to_owned).collect()
}

fn wait_for(what: &str, limit: Duration, mut ready: impl FnMut() -> bool) {
    let began = Instant::now();
    while !ready() {
        assert!(began.elapsed() < limit, "{what} within {limit:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_three_seconds_in(dir: &Path) {
    let video = dir.join("seg-001.mkv");
    let seconds = || showtell_media::ffmpeg::stream_span(&video, "v:0").ok().flatten().map_or(0.0, |(a, b)| b - a);
    wait_for("three seconds of video", Duration::from_secs(30), || seconds() > 2.9);
}

/// Record for about three seconds in a process of its own, `end` that process, and check that the
/// capture is over too. Gives how the process ended and the capture it left.
fn record_and(name: &str, end: impl Fn(&mut Child)) -> (ExitStatus, RecordingSession) {
    let dir = std::env::temp_dir().join(format!("showtell-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut recorder = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "records_until_it_is_asked_to_leave"])
        .env(DIR, &dir)
        .spawn()
        .unwrap();
    wait_for_three_seconds_in(&dir);
    assert!(capturing(&dir).len() >= 2, "ffmpeg and the helper are running: {:?}", capturing(&dir));
    end(&mut recorder);
    let status = recorder.wait().unwrap();
    wait_for("the capture ends", Duration::from_secs(2), || capturing(&dir).is_empty());
    (status, RecordingSession::load(&dir).unwrap())
}

#[test]
fn a_killed_process_takes_its_capture_along() {
    let (status, session) = record_and("killed", |p| p.kill().unwrap());
    assert!(!status.success());
    assert!(session.running().is_some(), "nobody stopped the segment");
    let ms = measure_timeline(&session).unwrap().duration_ms();
    assert!(ms > 2_500, "{ms} ms can be processed");
    std::fs::remove_dir_all(&session.work_dir).unwrap();
}

#[test]
fn a_process_asked_to_leave_stops_its_capture_first() {
    let (status, session) = record_and("asked", |p| {
        let sent = Command::new("kill").args(["-TERM", &p.id().to_string()]).status().unwrap();
        assert!(sent.success());
    });
    assert!(status.success(), "{status}");
    assert!(session.running().is_none(), "the segment has its stop time");
    let tl = measure_timeline(&session).unwrap();
    assert!(tl.duration_ms() > 2_500 && tl.video_short_ms == 0, "{tl:?}");
    std::fs::remove_dir_all(&session.work_dir).unwrap();
}

#[test]
fn a_capture_that_ends_by_itself_is_noticed_and_kept_up_to_there() {
    let dir = std::env::temp_dir().join(format!("showtell-by-itself-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut session = session(&dir);
    let mut capture = FfmpegCapture::new(session.cfg.clone(), dir.join("ffmpeg.log"));
    session.start_segment(&mut capture).unwrap();
    wait_for_three_seconds_in(&dir);
    assert_eq!(capture.ended(), None);
    let writer = capturing(&dir).into_iter().find(|l| l.contains("-copyts")).expect("ffmpeg writes the segment");
    Command::new("kill").args(["-KILL", writer.split_whitespace().next().unwrap()]).status().unwrap();
    wait_for("the end is noticed", Duration::from_secs(2), || capture.ended().is_some());
    assert!(capture.ended().unwrap().contains("signal"), "{:?}", capture.ended());
    // Stopped later, the recording still ends where the capture did.
    std::thread::sleep(Duration::from_secs(2));
    let _ = session.stop_segment(&mut capture);
    let kept = RecordingSession::load(&dir).unwrap();
    let tl = measure_timeline(&kept).unwrap();
    assert!((2_500..4_500).contains(&tl.duration_ms()) && tl.video_short_ms < 1_000, "{tl:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Only ffmpeg on Linux can record X11, and so fail because there is no such display.
#[cfg(target_os = "linux")]
#[test]
fn a_capture_that_dies_at_the_start_says_why() {
    let dir = std::env::temp_dir().join(format!("showtell-at-once-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut session = session(&dir);
    (session.cfg.backend, session.cfg.display) = (Backend::X11, ":4321".into());
    let mut capture = FfmpegCapture::new(session.cfg.clone(), dir.join("ffmpeg.log"));
    session.start_segment(&mut capture).unwrap();
    wait_for("the end is noticed", Duration::from_secs(5), || capture.ended().is_some());
    assert!(capture.ended().unwrap().contains(":4321"), "{:?}", capture.ended());
    let _ = session.stop_segment(&mut capture);
    assert!(measure_timeline(&session).is_err(), "there is nothing to keep");
    std::fs::remove_dir_all(&dir).unwrap();
}
