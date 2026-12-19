//! A video that ends before its segment stops, as when a recorded macOS window
//! closes mid-recording, still makes a bundle as long as the narration.

use showtell_media::capture::{Backend, CaptureConfig, SegmentFiles};
use showtell_media::ffmpeg;
use showtell_media::session::{RecordingSession, SegmentRecord, WallAnnotation};
use std::path::Path;

const EPOCH_US: u64 = 1_800_000_000_000_000;
const STOP_MS: u64 = 8_000;
const VIDEO_MS: u64 = 2_000;

/// One segment whose video stops after 2 s while its audio and the segment run 8 s,
/// with a mark at 6 s, where only the held last frame can show it.
fn session(name: &str) -> RecordingSession {
    let dir = std::env::temp_dir().join(format!("showtell-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut files = SegmentFiles::in_dir(&dir, 1, false);
    files.pts_epoch_us = EPOCH_US;
    let narration = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audio/narration.wav");
    ffmpeg::run(&[
        "-f", "lavfi", "-i", &format!("testsrc=size=320x240:rate=30:duration={}", VIDEO_MS as f64 / 1000.0),
        "-t", &format!("{}", STOP_MS as f64 / 1000.0), "-i", &narration.to_string_lossy(),
        "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        "-c:a", "pcm_s16le", "-ar", "48000", "-ac", "1", &files.video.to_string_lossy(),
    ])
    .unwrap();
    let cfg = CaptureConfig {
        backend: Backend::X11,
        display: ":1".into(),
        display_name: Some("Terminal".into()),
        source_kind: showtell_core::SourceKind::Window,
        source_id: Some("0x500000a".into()),
        source_app: Some("Gnome-terminal".into()),
        source_title: Some("Terminal".into()),
        source_bounds: Some([116, 82, 320, 240]),
        width: 320,
        height: 240,
        source_px: Some([320, 240]),
        fps: 30,
        mic: String::new(),
        mic_label: "fixture".into(),
        fake_mic: None,
        system: None,
    };
    RecordingSession {
        id: "SHORT".into(),
        title: "short video".into(),
        mode: showtell_core::Mode::Walkthrough,
        created_at: "2026-12-19T00:00:00Z".into(),
        local_stamp: "2026-12-19_0000".into(),
        cfg,
        screenshot_cadence: Default::default(),
        work_dir: dir,
        segments: vec![SegmentRecord { files, spawn_wall_us: EPOCH_US, stop_wall_us: Some(EPOCH_US + STOP_MS * 1000) }],
        annotations: vec![WallAnnotation::Mark { id: "m1".into(), wall_us: EPOCH_US + 6_000_000, at: Some([160, 120]), label: None }],
        own_windows: vec![],
    }
}

/// How long the video stream itself runs: the container's duration follows the audio.
fn video_ms(video: &Path, fps: u64) -> u64 {
    let (first, last) = ffmpeg::stream_span(video, "v:0").unwrap().expect("a video stream");
    ((last - first) * 1000.0) as u64 + 1000 / fps
}

#[test]
fn a_video_that_ends_early_is_held_to_the_end_of_its_segment() {
    let s = session("short-video");
    let tl = showtell_media::pipeline::measure_timeline(&s).unwrap();
    assert_eq!(tl.duration_ms(), STOP_MS);
    assert!((5_500..=6_100).contains(&tl.video_short_ms), "video fell short by {} ms", tl.video_short_ms);

    // No model here: processing stops at transcription, after the video is finalised.
    let mut details = vec![];
    let no_model = || -> anyhow::Result<showtell_media::transcribe::Engine> { anyhow::bail!("no model in this test") };
    let failed = showtell_media::pipeline::process(&no_model, &s, &s.work_dir, |p| details.push(p.steps[0].detail.clone()))
        .expect_err("transcription has no model");
    assert_eq!(failed.step, "Transcribe on-device");
    assert!(details.iter().any(|d| d.contains("video ended 6.0 s early")), "{details:?}");

    let video = s.work_dir.join("2026-12-19_0000_short-video.showtell/video.nosubs.mp4");
    let d = video_ms(&video, 30);
    assert!(d.abs_diff(STOP_MS) < 150, "video lasts {d} ms, the segment {STOP_MS} ms");
    for t in [1_000, 6_000, STOP_MS - 100] {
        let png = s.work_dir.join(format!("at-{t}.png"));
        ffmpeg::extract_frame(&video, t, &png).unwrap();
        assert!(png.exists(), "a frame at {t} ms");
    }
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}

#[test]
fn a_segment_nobody_stopped_ends_where_its_files_do() {
    let mut s = session("never-stopped");
    s.segments[0].stop_wall_us = None;
    // The process died right after a resume, before ffmpeg wrote the next file.
    let files = SegmentFiles::in_dir(&s.work_dir, 2, false);
    std::fs::write(&files.video, b"").unwrap();
    s.segments.push(SegmentRecord { files, spawn_wall_us: EPOCH_US + 60_000_000, stop_wall_us: None });
    let tl = showtell_media::pipeline::measure_timeline(&s).unwrap();
    assert_eq!(tl.spans.len(), 1);
    assert!(tl.duration_ms().abs_diff(STOP_MS) < 100, "the sound ran to {STOP_MS} ms, and the timeline has {} ms", tl.duration_ms());
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}

/// Resume clicked twice: the second click pauses again before the first picture came.
fn empty_segment(s: &RecordingSession, from_ms: u64) -> SegmentRecord {
    let files = SegmentFiles::in_dir(&s.work_dir, s.segments.len() + 1, false);
    std::fs::write(&files.video, b"\x1a\x45\xdf\xa3").unwrap();
    SegmentRecord { files, spawn_wall_us: EPOCH_US + from_ms * 1000, stop_wall_us: Some(EPOCH_US + from_ms * 1000 + 100_000) }
}

#[test]
fn segments_without_video_are_left_out_and_the_rest_keeps_its_times() {
    let mut s = session("empty-between");
    let empty = empty_segment(&s, 10_000);
    s.segments.push(empty);
    let mut again = s.segments[0].clone();
    again.files.pts_epoch_us += 20_000_000;
    again.stop_wall_us = again.stop_wall_us.map(|t| t + 20_000_000);
    s.segments.push(again);
    let empty = empty_segment(&s, 30_000);
    s.segments.push(empty);
    let mark = |id: &str, ms: u64| WallAnnotation::Mark { id: id.into(), wall_us: EPOCH_US + ms * 1000, at: None, label: None };
    s.annotations = vec![mark("m1", 6_000), mark("m2", 10_050), mark("m3", 21_000), mark("m4", 30_050)];
    s.annotations.push(WallAnnotation::Drawn {
        id: "a1".into(),
        ann: serde_json::json!({ "kind": "box", "color": "#FF514D", "bbox": [1, 2, 30, 40] }),
        start_us: EPOCH_US + 10_020_000,
        end_us: EPOCH_US + 10_060_000,
        cleared_us: Some(EPOCH_US + 10_090_000),
    });

    let tl = showtell_media::pipeline::measure_timeline(&s).unwrap();
    assert_eq!((tl.segments.as_slice(), tl.duration_ms()), (&[0, 2][..], 2 * STOP_MS));
    let pauses: Vec<_> = tl.pauses().iter().map(|p| (p.t, p.duration_ms)).collect();
    assert_eq!(pauses, [(STOP_MS, 12_000)], "the two pauses around the empty segment are one");
    let anns = showtell_media::session::to_annotations(&s.annotations, &tl).unwrap();
    assert_eq!(anns.iter().map(|a| a.t()).collect::<Vec<_>>(), [6_000, STOP_MS, 9_000, 2 * STOP_MS, STOP_MS]);

    let no_model = || -> anyhow::Result<showtell_media::transcribe::Engine> { anyhow::bail!("no model in this test") };
    let mut details = vec![];
    let failed = showtell_media::pipeline::process(&no_model, &s, &s.work_dir, |p| details.push(p.steps[0].detail.clone())).expect_err("transcription has no model");
    assert_eq!(failed.step, "Transcribe on-device", "{:#}", failed.error);
    assert!(details.iter().any(|d| d.contains("2 parts without video left out")), "{details:?}");
    let d = video_ms(&s.work_dir.join("2026-12-19_0000_short-video.showtell/video.nosubs.mp4"), 30);
    assert!(d.abs_diff(2 * STOP_MS) < 150, "video lasts {d} ms");
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}

#[test]
fn a_recording_of_empty_segments_only_says_so_and_leaves_no_folder() {
    let mut s = session("all-empty");
    s.segments.clear();
    for from_ms in [0, 2_000] {
        let empty = empty_segment(&s, from_ms);
        s.segments.push(empty);
    }
    let no_model = || -> anyhow::Result<showtell_media::transcribe::Engine> { unreachable!() };
    let failed = showtell_media::pipeline::process(&no_model, &s, &s.work_dir, |_| {}).expect_err("there is nothing to make");
    let said = failed.error.to_string();
    assert!(said.starts_with("Nothing was recorded."), "{said}");
    let bundles = std::fs::read_dir(&s.work_dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "showtell")).count();
    assert_eq!(bundles, 0);
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}

#[test]
#[ignore = "needs the transcription model; run with cargo test -- --ignored"]
fn a_video_that_ends_early_still_processes_into_a_full_bundle() {
    let s = session("short-video-full");
    let bundle = showtell_media::pipeline::process(&showtell_media::transcribe::Engine::load, &s, &s.work_dir, |_| {})
        .unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    let report = showtell_core::validate::validate_bundle(&bundle);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let d = video_ms(&bundle.join("video.mp4"), 30);
    assert!(d.abs_diff(STOP_MS) < 150, "video.mp4 lasts {d} ms, the segment {STOP_MS} ms");
    let m: serde_json::Value = serde_json::from_slice(&std::fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["duration_ms"], STOP_MS);
    let frames = m["frames"].as_array().unwrap();
    assert!(frames.iter().any(|f| f["t"].as_u64().unwrap() > VIDEO_MS), "a key frame after the video ended: {frames:?}");
    for f in frames {
        assert!(bundle.join(f["file"].as_str().unwrap()).exists(), "{f}");
    }
    assert!(bundle.join("contact-sheet.png").exists());
    std::fs::remove_dir_all(&s.work_dir).unwrap();
}
