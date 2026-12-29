//! A transcription that fails costs the recording its words and nothing else: the bundle has the video,
//! the drawings and the frames, says why the words are missing, and processing it again fills them in.

use showtell_core::validate::validate_bundle;
use showtell_media::capture::{Backend, CaptureConfig, SegmentFiles};
use showtell_media::ffmpeg;
use showtell_media::pipeline::{self, StepStatus};
use showtell_media::session::{RecordingSession, SegmentRecord, WallAnnotation};
use showtell_media::transcribe::Engine;
use serde_json::Value;
use std::path::{Path, PathBuf};

const EPOCH_US: u64 = 1_800_000_000_000_000;
const STOP_MS: u64 = 5_000;

/// Five seconds of screen and narration, with a box drawn at 2 s and a mark at 3 s.
fn session(name: &str) -> RecordingSession {
    let dir = std::env::temp_dir().join(format!("showtell-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files = SegmentFiles::in_dir(&dir, 1, false);
    let narration = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audio/narration.wav");
    ffmpeg::run(&[
        "-f", "lavfi", "-i", "testsrc=size=320x240:rate=30:duration=5",
        "-t", "5", "-i", &narration.to_string_lossy(),
        "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        "-c:a", "pcm_s16le", "-ar", "48000", "-ac", "1", &files.video.to_string_lossy(),
    ])
    .unwrap();
    let cfg = CaptureConfig {
        backend: Backend::X11,
        display: ":1".into(),
        display_name: Some("Screen".into()),
        source_kind: showtell_core::SourceKind::Display,
        source_id: Some(":1".into()),
        source_app: None,
        source_title: None,
        source_bounds: Some([0, 0, 320, 240]),
        width: 320,
        height: 240,
        source_px: Some([320, 240]),
        fps: 30,
        mic: "mic".into(),
        mic_label: "mic".into(),
        fake_mic: None,
        system: None,
    };
    let at = |ms: u64| EPOCH_US + ms * 1000;
    RecordingSession {
        id: "NOWORDS".into(),
        title: "no words".into(),
        mode: showtell_core::Mode::Walkthrough,
        created_at: "2026-12-29T00:00:00Z".into(),
        local_stamp: "2026-12-29_0000".into(),
        cfg,
        screenshot_cadence: Default::default(),
        work_dir: dir,
        segments: vec![SegmentRecord { files: SegmentFiles { pts_epoch_us: EPOCH_US, ..files }, spawn_wall_us: EPOCH_US, stop_wall_us: Some(at(STOP_MS)) }],
        annotations: vec![
            WallAnnotation::Drawn {
                id: "a1".into(),
                ann: serde_json::json!({ "kind": "box", "color": "#FF514D", "bbox": [40, 40, 120, 80] }),
                start_us: at(1_600),
                end_us: at(2_000),
                cleared_us: None,
            },
            WallAnnotation::Mark { id: "m1".into(), wall_us: at(3_000), at: Some([200, 120]), label: None },
        ],
        own_windows: vec![],
    }
}

fn no_model() -> anyhow::Result<Engine> {
    anyhow::bail!("the speech model could not be loaded: no model in this test")
}

fn json(path: PathBuf) -> Value {
    serde_json::from_slice(&std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).unwrap()
}

#[test]
fn a_failed_transcription_still_makes_a_bundle_with_the_drawings_and_frames_and_says_why() {
    let s = session("no-words");
    let mut steps = vec![];
    let bundle = pipeline::process(&no_model, &s, &s.work_dir, |p| steps = p.steps.clone())
        .unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));

    let transcribe = steps.iter().find(|st| st.name == "Transcribe on-device").unwrap();
    assert_eq!(transcribe.status, StepStatus::Failed, "the panel shows the step that failed");
    assert!(transcribe.detail.contains("no model in this test"), "{}", transcribe.detail);
    assert!(steps.iter().filter(|st| st.name != "Transcribe on-device").all(|st| st.status == StepStatus::Done), "{steps:?}");

    let report = validate_bundle(&bundle);
    assert!(report.ok(), "{:?}", report.errors);
    let said = "No transcript: transcription failed (the speech model could not be loaded: no model in this test). Processing the recording again fills it in.";
    assert_eq!(report.warnings, [said]);

    let m = json(bundle.join("manifest.json"));
    assert_eq!(m["transcript"]["error"], "the speech model could not be loaded: no model in this test");
    assert!(json(bundle.join("transcript.json"))["words"].as_array().unwrap().is_empty());
    let ids: Vec<&str> = m["annotations"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["a1", "m1"]);
    let frames = m["frames"].as_array().unwrap();
    for id in ["a1", "m1"] {
        assert!(frames.iter().any(|f| f["annotations"].as_array().unwrap().iter().any(|a| a == id)), "a frame shows {id}: {frames:?}");
    }
    for f in frames {
        assert!(bundle.join(f["file"].as_str().unwrap()).is_file(), "{f}");
    }
    assert!(bundle.join("video.mp4").is_file() && bundle.join("contact-sheet.png").is_file());
    let readme = std::fs::read_to_string(bundle.join("README.md")).unwrap();
    assert!(readme.contains(&format!("Transcript language: not known.\n{said}\n")), "{readme}");
    assert!(readme.contains("box a1") && readme.contains("mark m1"), "{readme}");

    // Processing again replaces this bundle, and never makes a second one.
    let again = pipeline::process(&no_model, &s, &s.work_dir, |_| {}).unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    assert_eq!(again, bundle);
    let bundles = std::fs::read_dir(&s.work_dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "showtell")).count();
    assert_eq!(bundles, 1);
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}

#[test]
fn a_recording_with_no_mic_audio_says_so_and_does_not_load_the_model() {
    let mut s = session("no-mic");
    s.segments[0].files.mic_missing = Some("the microphone \"USB Audio\" is not connected".into());
    let unreachable = || -> anyhow::Result<Engine> { panic!("there is nothing to transcribe") };
    let bundle = pipeline::process(&unreachable, &s, &s.work_dir, |_| {}).unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    let report = validate_bundle(&bundle);
    assert!(report.ok(), "{:?}", report.errors);
    assert_eq!(report.warnings, ["No mic audio: the microphone \"USB Audio\" is not connected."]);
    let m = json(bundle.join("manifest.json"));
    assert_eq!(m["audio"]["tracks"][0]["missing"], "the microphone \"USB Audio\" is not connected");
    assert!(m["transcript"].get("error").is_none(), "nothing failed: {}", m["transcript"]);
    let t = json(bundle.join("transcript.json"));
    assert_eq!((t["speakers"].as_array().unwrap().len(), t["tracks"].as_array().unwrap().len()), (0, 0), "no words came from the mic: {t}");
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}

#[test]
#[ignore = "needs the transcription model; run with cargo test -- --ignored"]
fn processing_again_with_a_model_fills_the_transcript_in() {
    let s = session("words-later");
    let bundle = pipeline::process(&no_model, &s, &s.work_dir, |_| {}).unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    assert!(json(bundle.join("manifest.json"))["transcript"]["error"].is_string());
    let again = pipeline::process(&Engine::load, &s, &s.work_dir, |_| {}).unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    assert_eq!(again, bundle);
    let report = validate_bundle(&bundle);
    assert!(report.ok() && report.warnings.is_empty(), "{report:?}");
    assert!(json(bundle.join("manifest.json"))["transcript"].get("error").is_none());
    assert!(!json(bundle.join("transcript.json"))["words"].as_array().unwrap().is_empty(), "the narration has words");
    assert!(!std::fs::read_to_string(bundle.join("README.md")).unwrap().contains("No transcript"));
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}
