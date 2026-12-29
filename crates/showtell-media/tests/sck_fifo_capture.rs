use showtell_media::capture::{wall_us, Backend, Capture, CaptureConfig, FfmpegCapture, SegmentFiles};
use showtell_media::ffmpeg;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Three seconds through the fake helper: (config, files, start µs, stop µs).
fn capture(dir: &Path, fake_mic: Option<PathBuf>) -> (CaptureConfig, SegmentFiles, u64, u64) {
    capture_with_mic(dir, fake_mic, "")
}

fn capture_with_mic(dir: &Path, fake_mic: Option<PathBuf>, mic: &str) -> (CaptureConfig, SegmentFiles, u64, u64) {
    std::fs::create_dir_all(dir).unwrap();
    std::env::set_var("SHOWTELL_SCK", Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-sck.py"));
    let cfg = CaptureConfig {
        backend: Backend::ScreenCaptureKit,
        display: "1".into(),
        display_name: Some("Fake".into()),
        source_kind: showtell_core::SourceKind::Display,
        source_id: Some("1".into()),
        source_app: None,
        source_title: None,
        source_bounds: Some([0, 0, 640, 400]),
        width: 320,
        height: 200,
        source_px: Some([640, 400]),
        fps: 30,
        mic: mic.into(),
        mic_label: "fake".into(),
        fake_mic,
        system: Some("fake system".into()),
    };
    let mut files = SegmentFiles::in_dir(dir, 1, true);
    let mut cap = FfmpegCapture::new(cfg.clone(), dir.join("ffmpeg.log"));
    let start = wall_us();
    cap.start_segment(&mut files).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let stop = wall_us();
    cap.stop_segment().unwrap_or_else(|e| panic!("{e:#}\n{}", std::fs::read_to_string(dir.join("ffmpeg.log")).unwrap_or_default()));
    (cfg, files, start, stop)
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("showtell-{name}-{}", std::process::id()))
}

#[test]
fn screencapturekit_fifos_produce_a_segment_on_the_wall_clock() {
    check_segment("sck", None);
}

#[test]
fn screencapturekit_window_capture_uses_window_flag_and_produces_valid_segment() {
    let dir = temp("sck-win");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("SHOWTELL_SCK", Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-sck.py"));
    let cfg = CaptureConfig {
        backend: Backend::ScreenCaptureKit,
        display: "4123".into(),
        display_name: Some("Safari — Checkout".into()),
        source_kind: showtell_core::SourceKind::Window,
        source_id: Some("4123".into()),
        source_app: Some("Safari".into()),
        source_title: Some("Checkout".into()),
        source_bounds: Some([100, 80, 640, 400]),
        width: 320,
        height: 200,
        source_px: Some([640, 400]),
        fps: 30,
        mic: String::new(),
        mic_label: "fake".into(),
        fake_mic: None,
        system: None,
    };
    let mut files = SegmentFiles::in_dir(&dir, 1, false);
    let mut cap = FfmpegCapture::new(cfg.clone(), dir.join("ffmpeg.log"));
    cap.start_segment(&mut files).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    cap.stop_segment().unwrap_or_else(|e| panic!("{e:#}\n{}", std::fs::read_to_string(dir.join("ffmpeg.log")).unwrap_or_default()));
    let (first, last) = ffmpeg::stream_span(&files.video, "v:0").unwrap().expect("v:0 missing");
    assert!(last - first > 1.5, "window video spanned {:.3} s", last - first);
    let ms = cfg.manifest_source();
    assert_eq!(ms.kind, showtell_core::SourceKind::Window);
    assert_eq!(ms.id.as_deref(), Some("4123"));
    assert_eq!(ms.app.as_deref(), Some("Safari"));
    assert_eq!(ms.title.as_deref(), Some("Checkout"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_microphone_the_helper_cannot_open_is_silence_and_the_segment_says_why() {
    let dir = temp("sck-no-mic");
    let (_, files, ..) = capture_with_mic(&dir, None, "gone");
    assert_eq!(files.mic_missing.as_deref(), Some("the microphone \"gone\" is not connected"));
    let (v0, v1) = ffmpeg::stream_span(&files.video, "v:0").unwrap().expect("the screen records on");
    let (a0, a1) = ffmpeg::stream_span(&files.video, "a:0").unwrap().expect("the mic keeps its track");
    assert!(v1 - v0 > 2.5 && a1 - a0 > 2.5, "screen {:.3} s, mic {:.3} s", v1 - v0, a1 - a0);
    let live = std::fs::read(&files.live_mic).unwrap();
    assert!(live.len() > 64_000 && live.iter().all(|&b| b == 0), "{} bytes of live mic, all silence", live.len());
    let system = std::fs::read(files.live_system.as_ref().unwrap()).unwrap();
    assert!(system.iter().any(|&b| b != 0), "the system audio still sounds");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_fake_mic_file_lines_up_with_screencapturekit_tracks() {
    check_segment("sck-fake-mic", Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audio/narration.wav").canonicalize().unwrap()));
}

fn check_segment(name: &str, fake_mic: Option<PathBuf>) {
    let dir = temp(name);
    let (_, files, start, stop) = capture(&dir, fake_mic);
    let secs = |us: u64| us as f64 / 1e6;
    for stream in ["v:0", "a:0", "a:1"] {
        let (first, last) = ffmpeg::stream_span(&files.video, stream).unwrap().unwrap_or_else(|| panic!("{stream} missing"));
        let (first, last) = (first + secs(files.pts_epoch_us), last + secs(files.pts_epoch_us));
        assert!((first - secs(start)).abs() < 0.25, "{stream} starts {:.3} s from the segment start", first - secs(start));
        assert!(last - first > 2.5, "{stream} spans {:.3} s", last - first);
        // Processing trims audio to the video, so only the video must end at stop.
        assert!(stream != "v:0" || last < secs(stop) + 0.25, "video ends {:.3} s after stop", last - secs(stop));
    }
    for raw in [&files.live_mic, files.live_system.as_ref().unwrap()] {
        let pcm_s = std::fs::metadata(raw).unwrap().len() as f64 / 32000.0;
        assert!(pcm_s > 2.5, "{} holds {pcm_s:.3} s", raw.display());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
#[ignore = "needs the transcription model; run with cargo test -- --ignored"]
fn screencapturekit_segment_processes_into_a_bundle_with_inked_frames() {
    use showtell_media::session::{RecordingSession, SegmentRecord, WallAnnotation};
    let dir = temp("sck-process");
    let (cfg, files, start, stop) = capture(&dir, None);
    let mid = (start + stop) / 2;
    let session = RecordingSession {
        id: "TEST".into(),
        title: "fake sck".into(),
        mode: showtell_core::Mode::Meeting,
        created_at: "2026-12-17T00:00:00Z".into(),
        local_stamp: "2026-12-17_0000".into(),
        cfg,
        screenshot_cadence: Default::default(),
        work_dir: dir.clone(),
        segments: vec![SegmentRecord { files, spawn_wall_us: start, stop_wall_us: Some(stop) }],
        annotations: vec![WallAnnotation::Drawn {
            id: "a1".into(),
            ann: serde_json::json!({ "kind": "box", "color": "#22B8F0", "bbox": [40, 40, 200, 100] }),
            start_us: mid - 300_000,
            end_us: mid,
            cleared_us: None,
        }],
        own_windows: vec![],
    };
    let bundle = showtell_media::pipeline::process(&showtell_media::transcribe::Engine::load, &session, &dir, |_| {})
        .unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    for track in ["mic", "system"] {
        let pcm = ffmpeg::read_wav16k(&bundle.join(format!("audio/{track}.wav"))).unwrap();
        let first_loud = pcm.iter().position(|v| v.abs() > 0.05).map(|i| i as f64 / 16000.0);
        assert!(matches!(first_loud, Some(t) if t < 0.3), "{track}.wav: first audible sample at {first_loud:?} s, expected the tone from the start");
    }
    let report = showtell_core::validate::validate_bundle(&bundle);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    // The bundle names the model that really transcribed, not a constant.
    let t: serde_json::Value = serde_json::from_slice(&std::fs::read(bundle.join("transcript.json")).unwrap()).unwrap();
    let used = showtell_media::models::Models::system().resolve().unwrap().id;
    let recorded: Vec<_> = t["tracks"].as_array().unwrap().iter().map(|k| k["model"].as_str().unwrap().to_string()).collect();
    assert_eq!(recorded, [used.clone(), used], "transcript.json records the model in use for each track");
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["video"]["overlay"], "composited");
    assert_eq!(m["source"]["width_px"], 640);
    let inked = m["frames"].as_array().unwrap().iter().find(|f| f["annotations"].as_array().unwrap().iter().any(|a| a == "a1")).expect("a frame for a1");
    assert!(bundle.join(inked["clean_file"].as_str().unwrap()).exists());
    let px = tiny_skia::Pixmap::load_png(bundle.join(inked["file"].as_str().unwrap())).unwrap().pixel(40, 90).unwrap().demultiply();
    assert_eq!([px.red(), px.green(), px.blue()], [0x22, 0xB8, 0xF0], "box edge drawn on the key frame");
    let vid_frame = dir.join("video-check.png");
    ffmpeg::extract_frame(&bundle.join("video.mp4"), inked["t"].as_u64().unwrap(), &vid_frame).unwrap();
    let vpx = tiny_skia::Pixmap::load_png(&vid_frame).unwrap().pixel(40, 90).unwrap().demultiply();
    assert!(vpx.red() < 90 && vpx.green() > 140 && vpx.blue() > 200, "box edge composited into video.mp4, got {:?}", [vpx.red(), vpx.green(), vpx.blue()]);
    std::fs::remove_dir_all(&dir).unwrap();
}
