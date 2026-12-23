//! Probing a real video finds its cuts, and the frames picked show the new screens.

use showtell_core::{scenes::Grid, Annotation, Cadence, FrameReason};
use showtell_media::session::{RecordingSession, Timeline};
use showtell_media::{ffmpeg, pipeline};
use std::path::{Path, PathBuf};

const CUTS_MS: [u64; 2] = [2_300, 4_600];
const DURATION_MS: u64 = 8_000;
const GREYS: [u8; 3] = [200, 120, 40];

/// Three grey screens with hard cuts, a cursor that blinks every second and a clock-sized
/// box that changes at every frame.
fn video(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("showtell-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("video.mp4");
    let spans = [CUTS_MS[0], CUTS_MS[1] - CUTS_MS[0], DURATION_MS - CUTS_MS[1]];
    let mut args: Vec<String> = vec![];
    for (grey, ms) in GREYS.iter().zip(spans) {
        args.extend(["-f".into(), "lavfi".into(), "-i".into(), format!("color=0x{grey:02x}{grey:02x}{grey:02x}:s=1280x720:r=30:d={}", ms as f64 / 1000.0)]);
    }
    args.extend(["-f".into(), "lavfi".into(), "-i".into(), "testsrc2=s=80x24:r=30".into()]);
    let graph = "[0][1][2]concat=n=3:v=1:a=0,drawbox=x=300:y=300:w=2:h=22:color=white:t=fill:enable='lt(mod(t,1),0.5)'[s];[s][3]overlay=1180:10:shortest=1[v]";
    args.extend(["-filter_complex", graph, "-map", "[v]", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"].map(String::from));
    args.push(out.to_string_lossy().into_owned());
    ffmpeg::run(&args.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
    (dir, out)
}

fn grey_at(video: &Path, t: u64, png: &Path) -> u8 {
    ffmpeg::extract_frame(video, t, png).unwrap();
    tiny_skia::Pixmap::load_png(png).unwrap().pixel(640, 500).unwrap().red()
}

#[test]
fn a_faster_cadence_finds_the_cuts_sooner_and_pictures_the_new_screens() {
    let (dir, video) = video("scene-changes");
    // Lite probes at 4 s and 6 s, so the screen between the cuts does not hold for two probes,
    // and the end frame shows the last screen.
    let expected: [(&str, &[u64]); 4] = [("lite", &[]), ("balanced", &[2_500, 5_000]), ("heavy", &[2_500, 4_750]), ("0.2", &[2_400, 4_600])];
    for (cadence, expected) in expected {
        let cadence: Cadence = cadence.parse().unwrap();
        let (frames, used) = pipeline::pick_frames(&video, Grid::for_video(1280, 720), vec![], cadence, &[], &[], DURATION_MS);
        let used = used.unwrap();
        let scenes: Vec<u64> = frames.iter().filter(|f| f.reason == FrameReason::SceneChange).map(|f| f.t).collect();
        assert_eq!(scenes, expected, "{cadence}");
        assert_eq!((used.name, used.interval_ms, used.changes_found), (cadence.name(), cadence.interval_ms(), expected.len() as u32));
        for (t, grey) in scenes.iter().zip(&GREYS[1..]) {
            let got = grey_at(&video, *t, &dir.join("frame.png"));
            assert!(got.abs_diff(*grey) < 4, "{cadence}: the frame at {t} ms is grey {got}, the screen is {grey}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_marked_screen_gets_no_second_frame() {
    let (dir, video) = video("scene-marked");
    let marked = |cadence: &str, t| -> Vec<(u64, FrameReason)> {
        let mark = Annotation::Mark { id: "m1".into(), t, label: None, at: None };
        let (frames, _) = pipeline::pick_frames(&video, Grid::for_video(1280, 720), vec![], cadence.parse().unwrap(), &[mark], &[], DURATION_MS);
        frames.iter().map(|f| (f.t, f.reason)).collect()
    };
    use FrameReason as R;
    let (start, end) = ((500, R::Start), (7_500, R::End));
    // The screen changes at 2.3 s and 4.6 s.
    assert_eq!(marked("balanced", 2_800), [start, (2_800, R::Mark), (5_000, R::SceneChange), end]);
    assert_eq!(marked("balanced", 2_400), [start, (2_400, R::Mark), (5_000, R::SceneChange), end], "before a probe has seen the new screen");
    assert_eq!(marked("balanced", 2_150), [start, (2_150, R::Mark), (2_500, R::SceneChange), (5_000, R::SceneChange), end], "the mark shows the old screen");
    assert_eq!(marked("lite", 2_400), [start, (2_400, R::Mark), end]);
    assert_eq!(marked("lite", 5_500), [start, (5_500, R::Mark), end]);
    assert_eq!(marked("5", 4_700), [start, (4_700, R::Mark), end]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_start_on_the_same_screen_as_a_mark_is_kept_with_it_and_a_changed_screen_is_not() {
    let (dir, video) = video("scene-deduped");
    let mark = |t| Annotation::Mark { id: "m1".into(), t, label: None, at: None };
    let picked = |t| {
        let (frames, _) = pipeline::pick_frames_deduped(&video, Grid::for_video(1280, 720), vec![], Cadence::Balanced, &[mark(t)], &[], DURATION_MS);
        frames.iter().map(|f| (f.t, f.reason, f.also.clone())).collect::<Vec<_>>()
    };
    use FrameReason as R;
    // The screen changes at 2.3 s and 4.6 s, so the mark at 2.15 s shows what the start did.
    assert_eq!(picked(2_150), [(2_150, R::Mark, vec![R::Start]), (2_500, R::SceneChange, vec![]), (5_000, R::SceneChange, vec![]), (7_500, R::End, vec![])]);
    // After the change it shows another screen, and the start stays.
    assert_eq!(picked(2_800), [(500, R::Start, vec![]), (2_800, R::Mark, vec![]), (5_000, R::SceneChange, vec![]), (7_500, R::End, vec![])]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 40 s of a 1280x720 screen that changes at 12 s and 25 s, under a 240x592 panel at (960, 64)
/// that shows more text every second, as the live transcript does.
fn video_with_a_live_transcript(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("showtell-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ink = |i: usize| if (i.wrapping_mul(0x9E37_79B9) >> 13) % 5 < 2 { 190 } else { 20 };
    let mut raw: Vec<u8> = vec![];
    for second in 0..40usize {
        let screen = [210, 130, 60][(second >= 12) as usize + (second >= 25) as usize];
        // The newest line is at the bottom and gains a word a second. A full one pushes the others up.
        let (lines, words) = (12 + second / 5 + second / 11, second % 5);
        let mut picture = vec![screen; 160 * 90];
        for (row, col) in (8..82usize).flat_map(|row| (120..150usize).map(move |col| (row, col))) {
            let (up, across) = ((81 - row) / 3, col - 120);
            let blank = row % 3 == 0 || up > lines || (up == 0 && across >= words * 6);
            picture[row * 160 + col] = if blank { 14 } else { ink((lines + 100 - up) * 1000 + across) };
        }
        raw.extend(picture);
    }
    std::fs::write(dir.join("screen.gray"), raw).unwrap();
    let out = dir.join("video.mp4");
    ffmpeg::run(&[
        "-f", "rawvideo", "-pix_fmt", "gray", "-s", "160x90", "-r", "1", "-i", &dir.join("screen.gray").to_string_lossy(),
        "-vf", "scale=1280:720:flags=neighbor,fps=30", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", &out.to_string_lossy(),
    ])
    .unwrap();
    (dir, out)
}

#[test]
fn text_in_showtells_own_window_makes_no_frames() {
    let (dir, video) = video_with_a_live_transcript("scene-own-window");
    // The recorded monitor is the right one of two, so the window's place on the desktop is not its place in the video.
    let s: RecordingSession = serde_json::from_value(serde_json::json!({
        "id": "1", "title": "t", "mode": "meeting", "created_at": "", "local_stamp": "", "work_dir": dir, "segments": [], "annotations": [],
        "cfg": { "display": ":1", "source_bounds": [1920, 0, 1280, 720], "width": 1280, "height": 720, "fps": 30, "mic": "", "mic_label": "", "system": null },
        "own_windows": [{ "area": [1920 + 960, 64, 240, 592], "from_us": 5_300_000, "to_us": 44_900_000 }],
    }))
    .unwrap();
    let tl = Timeline { spans: vec![(5_000_000, 45_000_000, 0)], segments: vec![0], video_short_ms: 0 };
    let grid = Grid::for_screen(1280, 720);
    let scenes = |covers| -> Vec<u64> {
        let (frames, _) = pipeline::pick_frames(&video, grid, covers, Cadence::Balanced, &[], &[], 40_000);
        frames.iter().filter(|f| f.reason == FrameReason::SceneChange).map(|f| f.t).collect()
    };
    let without = scenes(vec![]);
    assert!(without.len() > 4, "the text alone makes frames when the window is not known: {without:?}");
    assert_eq!(scenes(pipeline::own_window_covers(&s, &tl, grid)), [12_000, 25_000]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn screens_visited_between_two_drawings_are_pictured() {
    let dir = std::env::temp_dir().join(format!("showtell-scene-drawings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let video = dir.join("video.mp4");
    let screens: Vec<String> = [(200, 8), (120, 3), (40, 14)].iter().flat_map(|(grey, s)| ["-f".into(), "lavfi".into(), "-i".into(), format!("color=0x{grey:02x}{grey:02x}{grey:02x}:s=640x360:r=30:d={s}")]).collect();
    let args: Vec<&str> = screens.iter().map(String::as_str).chain(["-filter_complex", "concat=n=3", "-pix_fmt", "yuv420p"]).chain([video.to_str().unwrap()]).collect();
    ffmpeg::run(&args).unwrap();
    let mut s: RecordingSession = serde_json::from_value(serde_json::json!({
        "id": "1", "title": "t", "mode": "walkthrough", "created_at": "", "local_stamp": "", "work_dir": dir, "segments": [], "annotations": [],
        "cfg": { "display": ":1", "width": 640, "height": 360, "fps": 30, "mic": "", "mic_label": "", "system": null },
    }))
    .unwrap();
    // The draw surface covers the whole screen from 3 to 7 s and from 15 to 20 s.
    for ms in (0..25_000u64).step_by(250) {
        let drawing = (3_000..7_000).contains(&ms) || (15_000..20_000).contains(&ms);
        s.saw_own_windows(if drawing { &[[0, 0, 640, 360]] } else { &[] }, ms.saturating_sub(250) * 1000, ms * 1000);
    }
    let tl = Timeline { spans: vec![(0, 25_000_000, 0)], segments: vec![0], video_short_ms: 0 };
    let grid = Grid::for_screen(640, 360);
    let (frames, _) = pipeline::pick_frames(&video, grid, pipeline::own_window_covers(&s, &tl, grid), Cadence::Balanced, &[], &[], 25_000);
    let scenes: Vec<u64> = frames.iter().filter(|f| f.reason == FrameReason::SceneChange).map(|f| f.t).collect();
    assert_eq!(scenes, [8_000, 11_000]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_video_that_cannot_be_looked_through_still_gets_its_other_frames() {
    let mark = Annotation::Mark { id: "m1".into(), t: 2_800, label: None, at: None };
    let (frames, used) = pipeline::pick_frames(Path::new("/nonexistent.mp4"), Grid::for_video(1280, 720), vec![], Cadence::Lite, &[mark], &[], DURATION_MS);
    let got: Vec<_> = frames.iter().map(|f| (f.t, f.reason)).collect();
    assert_eq!(got, [(500, FrameReason::Start), (2_800, FrameReason::Mark), (7_500, FrameReason::End)]);
    assert_eq!(used, None, "nothing looked for scene changes");
}
