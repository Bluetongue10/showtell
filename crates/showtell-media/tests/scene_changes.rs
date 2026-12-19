//! Probing a real video finds its cuts, and the frames picked show the new screens.

use showtell_core::{scenes::Grid, Annotation, Cadence, FrameReason};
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
        let (frames, used) = pipeline::pick_frames(&video, Grid::for_video(1280, 720), cadence, &[], &[], DURATION_MS).unwrap();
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
    let mark = Annotation::Mark { id: "m1".into(), t: 2_800, label: None, at: None };
    let (frames, _) = pipeline::pick_frames(&video, Grid::for_video(1280, 720), Cadence::Balanced, &[mark], &[], DURATION_MS).unwrap();
    let got: Vec<_> = frames.iter().map(|f| (f.t, f.reason)).collect();
    assert_eq!(got, [(500, FrameReason::Start), (2_800, FrameReason::Mark), (5_000, FrameReason::SceneChange), (7_500, FrameReason::End)]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_video_that_cannot_be_read_is_an_error() {
    let err = pipeline::pick_frames(Path::new("/nonexistent.mp4"), Grid::for_video(1280, 720), Cadence::Lite, &[], &[], 1_000).unwrap_err();
    assert!(err.to_string().contains("could not probe /nonexistent.mp4"), "{err:#}");
}
