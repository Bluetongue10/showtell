//! A video with a picture only where the screen changed, as Zoom and some screen recorders write.
//! What was on screen at a time is the last picture before it, however long ago that was.

use std::path::{Path, PathBuf};

use showtell_core::bundle::read_bundle;
use showtell_core::FrameReason;
use showtell_media::{ffmpeg, importer};

const COLOURS: [&str; 3] = ["red", "lime", "blue"];

struct Scratch(PathBuf);

impl Scratch {
    /// Holds `video.mp4`: red, then green, then blue, each for `seconds` and each with one picture.
    /// The sound goes on to the end. It is lossless, because an AAC encoder may add some ms to it, as
    /// the one on macOS does.
    fn new(name: &str, seconds: u64) -> Scratch {
        let dir = std::env::temp_dir().join(format!("showtell-variable-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut args: Vec<String> = vec![];
        for colour in COLOURS {
            args.extend(["-f".into(), "lavfi".into(), "-i".into(), format!("color={colour}:s=320x200:r=1:d={seconds}")]);
        }
        args.extend(["-f".into(), "lavfi".into(), "-i".into(), format!("anullsrc=r=8000:d={}", seconds * 3)]);
        args.extend(["-filter_complex", &format!("concat=n=3,select=not(mod(n\\,{seconds}))[v]"), "-map", "[v]", "-map", "3:a", "-fps_mode", "vfr", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "alac"].map(String::from));
        args.push(dir.join("video.mp4").to_string_lossy().into_owned());
        ffmpeg::run(&args.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn colour(png: &Path) -> &'static str {
    let p = tiny_skia::Pixmap::load_png(png).unwrap().pixel(160, 100).unwrap();
    match [p.red() > 200, p.green() > 200, p.blue() > 200] {
        [true, false, false] => "red",
        [false, true, false] => "lime",
        [false, false, true] => "blue",
        _ => panic!("{}: {p:?}", png.display()),
    }
}

fn on_screen(t_ms: u64, seconds: u64) -> &'static str {
    COLOURS[(t_ms / 1000 / seconds).min(2) as usize]
}

#[test]
fn a_frame_is_the_picture_on_screen_at_its_time() {
    // Ten minutes between two pictures must take no longer than ten seconds do.
    for seconds in [10, 600] {
        let s = Scratch::new(&format!("frame-{seconds}"), seconds);
        let video = s.0.join("video.mp4");
        assert_eq!(ffmpeg::stream_span(&video, "v:0").unwrap(), Some((0.0, seconds as f64 * 2.0)), "when the first and the last picture are");
        let change = seconds * 1000;
        let began = std::time::Instant::now();
        for t in [0, 500, change / 2, change - 100, change, change + 500, change * 3 / 2, change * 2 - 100, change * 2, change * 5 / 2, change * 3] {
            let png = s.0.join(format!("{t}.png"));
            ffmpeg::extract_frame(&video, t, &png).unwrap();
            assert_eq!(colour(&png), on_screen(t, seconds), "at {t} ms");
        }
        assert!(began.elapsed().as_secs() < 30, "{:?}", began.elapsed());
    }
}

#[test]
fn a_picture_that_was_not_written_is_an_error() {
    let s = Scratch::new("none", 1);
    let png = s.0.join("f01.png");
    std::fs::write(&png, "the frame of an earlier run").unwrap();
    // ffmpeg succeeds here, and writes nothing.
    let err = ffmpeg::extract_filtered(&s.0.join("video.mp4"), 1500, "select=0", &png).unwrap_err();
    assert!(err.to_string().ends_with("video.mp4 has no picture at 1.500 s"), "{err}");
    assert!(!png.exists());
}

#[test]
fn an_import_gets_a_constant_rate_and_a_frame_of_every_screen() {
    let s = Scratch::new("import", 10);
    let srt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts/demo.srt");
    let dir = importer::import_media(&s.0.join("video.mp4"), &srt, &s.0, None, Default::default()).unwrap();
    let (m, _) = read_bundle(&dir).unwrap();
    assert_eq!((m.duration_ms, m.video.fps), (30_000, 30));
    for f in &m.frames {
        assert_eq!(colour(&dir.join(&f.file)), on_screen(f.t, 10), "{} at {} ms", f.id, f.t);
    }
    let new_screens: Vec<u64> = m.frames.iter().filter(|f| f.reason == FrameReason::SceneChange).map(|f| f.t).collect();
    assert_eq!(new_screens, [10_000, 20_000]);
    let (first, last) = ffmpeg::stream_span(&dir.join("video.mp4"), "v:0").unwrap().unwrap();
    assert!(first == 0.0 && last > 29.9, "the last picture is held to the end: {first} {last}");
}

#[test]
fn an_import_that_fails_says_which_file_and_why() {
    let s = Scratch::new("wrong-files", 1);
    let video = s.0.join("video.mp4");
    let srt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts/demo.srt");
    let text = s.0.join("notes.mp4");
    std::fs::write(&text, "not a video").unwrap();
    let said = |video: &Path, transcript: &Path| importer::import_media(video, transcript, &s.0, None, Default::default()).unwrap_err().to_string();
    assert!(said(&text, &srt).starts_with("notes.mp4 is not a video that can be read."), "{}", said(&text, &srt));
    assert!(said(&video, &text).starts_with("notes.mp4 is not a transcript that can be read."), "{}", said(&video, &text));
    let gone = s.0.join("gone.mp4");
    assert_eq!(said(&gone, &srt), format!("There is no file at {}", gone.display()));
}

#[test]
fn an_import_that_fails_leaves_no_folder_behind() {
    let s = Scratch::new("broken", 1);
    let video = s.0.join("video.mp4");
    // Its header can be read, and none of its pictures.
    let mut bytes = std::fs::read(&video).unwrap();
    let pictures = bytes.windows(4).position(|w| w == b"mdat").unwrap() + 4;
    let header = bytes.windows(4).position(|w| w == b"moov").unwrap() - 4;
    assert!(pictures < header);
    bytes[pictures..header].fill(0);
    std::fs::write(&video, bytes).unwrap();
    let srt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/transcripts/demo.srt");
    let library = s.0.join("library");
    for _ in 0..2 {
        let said = importer::import_media(&video, &srt, &library, None, Default::default()).unwrap_err().to_string();
        assert!(said.starts_with("video.mp4 could not be made into a recording"), "{said}");
        let left: Vec<_> = std::fs::read_dir(&library).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
