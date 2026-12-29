//! A microphone that cannot be recorded leaves the mic track silent, and the screen records on. The bundle
//! says why. Linux records the screen with x11grab, so these tests run an X server of their own.
#![cfg(target_os = "linux")]

use showtell_core::validate::validate_bundle;
use showtell_media::capture::{Backend, CaptureConfig, FfmpegCapture};
use showtell_media::ffmpeg;
use showtell_media::session::RecordingSession;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const GONE: &str = "showtell-no-such-mic";
/// One test at a time, because they change `PATH` and `PULSE_SERVER`.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An Xvfb display that ends with the test.
struct Display(Child, String);

impl Display {
    fn start() -> Display {
        let n = (300 + std::process::id() % 600..).find(|n| !Path::new(&format!("/tmp/.X{n}-lock")).exists()).unwrap();
        let name = format!(":{n}");
        let child = Command::new("Xvfb")
            .args([&name, "-screen", "0", "320x240x24", "-nolisten", "tcp"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb, which the X11 capture tests need (apt install xvfb)");
        let socket = PathBuf::from(format!("/tmp/.X11-unix/X{n}"));
        let began = Instant::now();
        while !socket.exists() {
            assert!(began.elapsed() < Duration::from_secs(10), "Xvfb {name} did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        Display(child, name)
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A PulseAudio server of the test's own, with one null sink and no microphone called `GONE`, so the test
/// does not depend on the sound server of the machine it runs on. `PULSE_SERVER` points at it while it lives.
struct Sound(Child, PathBuf);

impl Sound {
    fn start() -> Sound {
        let dir = std::env::temp_dir().join(format!("showtell-mic-gone-pulse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("native");
        let child = Command::new("pulseaudio")
            .args(["-n", "--daemonize=no", "--exit-idle-time=-1", "--use-pid-file=no", "--disable-shm", "--log-target=stderr"])
            .arg(format!("--load=module-native-protocol-unix socket={} auth-anonymous=1", socket.display()))
            .arg("--load=module-null-sink sink_name=speakers")
            .env("HOME", &dir)
            .env("XDG_RUNTIME_DIR", &dir)
            .env("XDG_CONFIG_HOME", &dir)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("pulseaudio, which this test runs as its own sound server (apt install pulseaudio)");
        let server = format!("unix:{}", socket.display());
        let began = Instant::now();
        while !Command::new("pactl").args(["--server", &server, "info"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
            assert!(began.elapsed() < Duration::from_secs(10), "pulseaudio did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        std::env::set_var("PULSE_SERVER", &server);
        Sound(child, dir)
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        std::env::remove_var("PULSE_SERVER");
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

fn session(dir: &Path, display: &str) -> RecordingSession {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let cfg = CaptureConfig {
        backend: Backend::X11,
        display: display.into(),
        display_name: Some(display.into()),
        source_kind: showtell_core::SourceKind::Display,
        source_id: Some(display.into()),
        source_app: None,
        source_title: None,
        source_bounds: Some([0, 0, 320, 240]),
        width: 320,
        height: 240,
        source_px: Some([320, 240]),
        fps: 30,
        mic: GONE.into(),
        mic_label: GONE.into(),
        fake_mic: None,
        system: None,
    };
    RecordingSession {
        id: "MICGONE".into(),
        title: "mic gone".into(),
        mode: showtell_core::Mode::Walkthrough,
        created_at: "2026-12-29T00:00:00Z".into(),
        local_stamp: "2026-12-29_0000".into(),
        cfg,
        screenshot_cadence: Default::default(),
        work_dir: dir.to_path_buf(),
        segments: vec![],
        annotations: vec![],
        own_windows: vec![],
    }
}

/// Two seconds of the screen with the mic that is gone, as the app records them. Gives the session as it was kept.
fn record(dir: &Path, display: &str) -> RecordingSession {
    let mut s = session(dir, display);
    let mut capture = FfmpegCapture::new(s.cfg.clone(), dir.join("ffmpeg.log"));
    s.start_segment(&mut capture).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(showtell_media::capture::Capture::ended(&mut capture), None, "{}", std::fs::read_to_string(dir.join("ffmpeg.log")).unwrap_or_default());
    s.stop_segment(&mut capture).unwrap();
    RecordingSession::load(dir).unwrap()
}

fn check_screen_only(kept: &RecordingSession) {
    let files = &kept.segments[0].files;
    let why = files.mic_missing.as_deref().expect("the session says the mic was not recorded");
    assert!(why.contains(&format!("\"{GONE}\"")), "{why}");
    let (v0, v1) = ffmpeg::stream_span(&files.video, "v:0").unwrap().expect("the screen was recorded");
    assert!(v1 - v0 > 1.5, "{:.3} s of screen", v1 - v0);
    let (a0, a1) = ffmpeg::stream_span(&files.video, "a:0").unwrap().expect("the mic keeps its track");
    // The silence starts once ffmpeg has opened it, after the screen, and runs to the end with it.
    assert!(a0 - v0 < 1.0 && (a1 - v1).abs() < 0.25, "mic track {a0:.3}..{a1:.3}, screen {v0:.3}..{v1:.3}");
    let live = std::fs::read(&files.live_mic).unwrap();
    assert!(live.len() > 32_000 && live.iter().all(|&b| b == 0), "{} bytes of live mic, all silence", live.len());
}

#[test]
fn a_mic_that_is_gone_records_the_screen_only_and_the_bundle_says_why() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let _sound = Sound::start();
    let x = Display::start();
    let dir = std::env::temp_dir().join(format!("showtell-mic-gone-{}", std::process::id()));
    let kept = record(&dir, &x.1);
    check_screen_only(&kept);

    let no_model = || -> anyhow::Result<showtell_media::transcribe::Engine> { panic!("a silent mic is not transcribed") };
    let bundle = showtell_media::pipeline::process(&no_model, &kept, &dir, |_| {}).unwrap_or_else(|f| panic!("{}: {:#}", f.step, f.error));
    let report = validate_bundle(&bundle);
    assert!(report.ok(), "{:?}", report.errors);
    let readme = std::fs::read_to_string(bundle.join("README.md")).unwrap();
    let said = format!("No mic audio: {}.", kept.segments[0].files.mic_missing.as_deref().unwrap());
    assert!(readme.contains(&said) && report.warnings == [said.clone()], "{said}\n{readme}\n{:?}", report.warnings);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Without `pactl` to ask, ffmpeg itself finds that the mic cannot be opened, and the capture starts again without it.
#[test]
fn a_mic_that_ffmpeg_cannot_open_records_the_screen_only() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let x = Display::start();
    let tools = std::env::temp_dir().join(format!("showtell-no-pactl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tools);
    std::fs::create_dir_all(&tools).unwrap();
    let ffmpeg = Command::new("sh").args(["-c", "command -v ffmpeg"]).output().unwrap();
    std::os::unix::fs::symlink(String::from_utf8(ffmpeg.stdout).unwrap().trim(), tools.join("ffmpeg")).unwrap();
    let dir = std::env::temp_dir().join(format!("showtell-mic-refused-{}", std::process::id()));
    let mut s = session(&dir, &x.1);
    let mut capture = FfmpegCapture::new(s.cfg.clone(), dir.join("ffmpeg.log"));
    let path = std::env::var_os("PATH");
    std::env::set_var("PATH", &tools);
    let started = s.start_segment(&mut capture);
    std::env::set_var("PATH", path.unwrap_or_default());
    started.unwrap();
    std::thread::sleep(Duration::from_secs(2));
    s.stop_segment(&mut capture).unwrap();
    let kept = RecordingSession::load(&dir).unwrap();
    check_screen_only(&kept);
    let why = kept.segments[0].files.mic_missing.clone().unwrap();
    assert!(why.starts_with(&format!("the microphone \"{GONE}\" could not be opened (")), "{why}");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&tools).unwrap();
}

/// A sound server that hangs does not hold up the start: after two seconds without an answer from `pactl` the
/// screen records on its own, and the session says why.
#[test]
fn a_sound_server_that_does_not_answer_records_the_screen_only_without_waiting_for_it() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let x = Display::start();
    let tools = std::env::temp_dir().join(format!("showtell-hung-pactl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tools);
    std::fs::create_dir_all(&tools).unwrap();
    let ffmpeg = Command::new("sh").args(["-c", "command -v ffmpeg"]).output().unwrap();
    std::os::unix::fs::symlink(String::from_utf8(ffmpeg.stdout).unwrap().trim(), tools.join("ffmpeg")).unwrap();
    let sleep = Command::new("sh").args(["-c", "command -v sleep"]).output().unwrap();
    std::fs::write(tools.join("pactl"), format!("#!/bin/sh\nexec {} 60\n", String::from_utf8(sleep.stdout).unwrap().trim())).unwrap();
    std::fs::set_permissions(tools.join("pactl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let dir = std::env::temp_dir().join(format!("showtell-mic-hung-{}", std::process::id()));
    let mut s = session(&dir, &x.1);
    let mut capture = FfmpegCapture::new(s.cfg.clone(), dir.join("ffmpeg.log"));
    let path = std::env::var_os("PATH");
    std::env::set_var("PATH", &tools);
    let began = Instant::now();
    let started = s.start_segment(&mut capture);
    let waited = began.elapsed();
    std::env::set_var("PATH", path.unwrap_or_default());
    started.unwrap();
    assert!(waited < Duration::from_secs(4), "the start waited {waited:?} for the sound server");
    std::thread::sleep(Duration::from_secs(2));
    s.stop_segment(&mut capture).unwrap();
    let kept = RecordingSession::load(&dir).unwrap();
    let why = kept.segments[0].files.mic_missing.clone().expect("the session says the mic was not recorded");
    assert_eq!(why, "no sound server answered (pactl: no answer in 2 s)");
    let (v0, v1) = ffmpeg::stream_span(&kept.segments[0].files.video, "v:0").unwrap().expect("the screen was recorded");
    assert!(v1 - v0 > 1.5, "{:.3} s of screen", v1 - v0);
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&tools).unwrap();
}
