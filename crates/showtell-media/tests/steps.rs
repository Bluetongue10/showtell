//! Repro steps: what was seen while recording becomes the bundle's steps, at times into the video and in
//! video pixels, and keys are never part of it.

use showtell_core::{MouseButton, Source, SourceKind, Step};
use showtell_media::capture::{Backend, CaptureConfig};
use showtell_media::session::Timeline;
use showtell_media::steps::{self, Seen, Watch};
use std::path::PathBuf;

const T0: u64 = 1_800_000_000_000_000;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("showtell-steps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    /// The steps file as a capture leaves it: one line each, the last one cut short by a crash.
    fn saw(&self, seen: &[Seen]) -> &Self {
        let mut text: String = seen.iter().map(|s| serde_json::to_string(s).unwrap() + "\n").collect();
        text.push_str(r#"{"kind":"click","wall_us":18"#);
        std::fs::write(self.0.join(steps::FILE), text).unwrap();
        self
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `[x, y, width, height]` of the recorded area on the screen, its pixels and the video's.
fn cfg(backend: Backend, kind: SourceKind, bounds: [i32; 4], px: [u32; 2], video: [u32; 2]) -> CaptureConfig {
    serde_json::from_value(serde_json::json!({
        "backend": backend, "display": ":1", "source_kind": kind, "source_id": "4127", "source_bounds": bounds, "source_px": px,
        "width": video[0], "height": video[1], "fps": 30, "mic": "", "mic_label": "", "system": null,
    }))
    .unwrap()
}

/// One stretch of recording from `T0`, `ms` long.
fn recorded(ms: u64) -> Timeline {
    Timeline { spans: vec![(T0, T0 + ms * 1000, 0)], segments: vec![0], video_short_ms: 0 }
}

fn at(ms: u64) -> u64 {
    T0 + ms * 1000
}

fn focus(ms: u64, app: &str, title: &str) -> Seen {
    Seen::Focus { wall_us: at(ms), app: app.into(), title: Some(title.into()) }
}

fn click(ms: u64, button: MouseButton, x: i32, y: i32) -> Seen {
    Seen::Click { wall_us: at(ms), button, at: [x, y], app: Some("Firefox".into()), title: Some("Login · Acme".into()) }
}

/// The clicks among `steps`, as time and place.
fn clicks(steps: &[Step]) -> Vec<(u64, [i32; 2])> {
    steps.iter().filter_map(|s| if let Step::Click { t, at, .. } = s { Some((*t, *at)) } else { None }).collect()
}

#[test]
fn a_monitor_capture_has_clicks_in_video_pixels_and_leaves_out_the_other_monitor() {
    // X11 records the right of two monitors, 2560x1440 at 1920, into a 1920x1080 video.
    let cfg = cfg(Backend::X11, SourceKind::Display, [1920, 0, 2560, 1440], [2560, 1440], [1920, 1080]);
    let dir = Dir::new("monitor");
    dir.saw(&[
        focus(0, "Firefox", "Login · Acme"),
        click(1_000, MouseButton::Left, 1920 + 1280, 720),
        click(2_000, MouseButton::Left, 100, 720),
        click(3_000, MouseButton::Right, 1920, 0),
        click(4_000, MouseButton::Left, 1920 + 2559, 1439),
        click(5_000, MouseButton::Left, 1920 + 2560, 1439),
    ]);
    let (steps, note) = steps::for_bundle(&dir.0, &recorded(10_000), &cfg);
    assert_eq!(note, None);
    assert_eq!(steps[0], Step::Focus { t: 0, app: "Firefox".into(), title: Some("Login · Acme".into()) });
    assert_eq!(clicks(&steps), [(1_000, [960, 540]), (3_000, [0, 0]), (4_000, [1919, 1079])], "the left monitor and past the edge are not in the video");
    let Step::Click { button, app, title, .. } = &steps[2] else { panic!("{steps:?}") };
    assert_eq!((button, app.as_deref(), title.as_deref()), (&MouseButton::Right, Some("Firefox"), Some("Login · Acme")));
    assert_eq!(cfg.manifest_source().scale, Some(1.0));
}

#[test]
fn a_retina_display_says_its_scale_so_video_pixels_turn_into_css_pixels() {
    // macOS has the display as 1440x900 points of 2880x1800 pixels, recorded at 1920x1200.
    let cfg = cfg(Backend::ScreenCaptureKit, SourceKind::Display, [0, 0, 1440, 900], [2880, 1800], [1920, 1200]);
    let dir = Dir::new("retina");
    dir.saw(&[click(1_000, MouseButton::Left, 720, 450), click(2_000, MouseButton::Left, 1439, 0)]);
    let (steps, _) = steps::for_bundle(&dir.0, &recorded(10_000), &cfg);
    assert_eq!(clicks(&steps), [(1_000, [960, 600]), (2_000, [1918, 0])]);
    let source: Source = cfg.manifest_source();
    assert_eq!((source.width_px, source.scale), (2880, Some(2.0)));
    // What a page sees: video pixels times the source's pixels per video pixel, over the scale.
    let css = |v: i32| f64::from(v) * f64::from(source.width_px) / f64::from(cfg.width) / source.scale.unwrap();
    assert_eq!((css(960), css(600)), (720.0, 450.0), "the point the user clicked, in points");
}

#[test]
fn a_window_capture_follows_the_window_where_it_moves() {
    // A 960x640 window at 300,200 recorded at its size. On macOS it moves at 3 s, and the video follows it.
    let cfg = cfg(Backend::ScreenCaptureKit, SourceKind::Window, [300, 200, 960, 640], [1920, 1280], [960, 640]);
    let dir = Dir::new("window");
    dir.saw(&[
        click(1_000, MouseButton::Left, 310, 210),
        click(2_000, MouseButton::Left, 100, 100),
        Seen::Area { wall_us: at(3_000), area: [500, 300, 960, 640] },
        click(4_000, MouseButton::Left, 510, 310),
        click(5_000, MouseButton::Left, 310, 210),
    ]);
    let (steps, _) = steps::for_bundle(&dir.0, &recorded(10_000), &cfg);
    assert_eq!(clicks(&steps), [(1_000, [10, 10]), (4_000, [10, 10])], "outside the window, before and after it moved, is left out");
    assert_eq!(cfg.manifest_source().scale, Some(2.0));
}

#[test]
fn a_pause_keeps_no_clicks_and_the_app_in_front_counts_from_the_resume() {
    let cfg = cfg(Backend::X11, SourceKind::Display, [0, 0, 1280, 800], [1280, 800], [1280, 800]);
    // 0 to 4 s recorded, paused for 6 s, then 4 s more from 4 s of the video.
    let tl = Timeline { spans: vec![(T0, at(4_000), 0), (at(10_000), at(14_000), 4_000)], segments: vec![0, 1], video_short_ms: 0 };
    let dir = Dir::new("pause");
    dir.saw(&[
        focus(0, "Firefox", "Login · Acme"),
        click(1_000, MouseButton::Left, 10, 10),
        click(6_000, MouseButton::Left, 20, 20),
        focus(7_000, "Terminal", "zsh"),
        focus(8_000, "Code", "app.js"),
        click(11_000, MouseButton::Left, 30, 30),
        focus(15_000, "Slack", "general"),
        click(15_000, MouseButton::Left, 40, 40),
    ]);
    let (steps, _) = steps::for_bundle(&dir.0, &tl, &cfg);
    let times: Vec<(u64, &str)> = steps
        .iter()
        .map(|s| match s {
            Step::Focus { t, app, .. } => (*t, app.as_str()),
            Step::Click { t, .. } => (*t, "click"),
        })
        .collect();
    assert_eq!(times, [(0, "Firefox"), (1_000, "click"), (4_000, "Code"), (5_000, "click")]);
}

#[test]
fn the_same_app_in_front_again_is_no_step_and_a_recording_without_steps_has_none() {
    let cfg = cfg(Backend::X11, SourceKind::Display, [0, 0, 1280, 800], [1280, 800], [1280, 800]);
    let dir = Dir::new("same");
    dir.saw(&[focus(0, "Firefox", "Login · Acme"), focus(2_000, "Firefox", "Login · Acme"), focus(3_000, "Firefox", "Dashboard · Acme")]);
    let (steps, _) = steps::for_bundle(&dir.0, &recorded(10_000), &cfg);
    assert_eq!(steps.iter().map(Step::t).collect::<Vec<_>>(), [0, 3_000]);

    let none = Dir::new("none");
    assert_eq!(steps::for_bundle(&none.0, &recorded(10_000), &cfg), (vec![], None), "steps turned off write no file");
}

#[cfg(unix)]
mod helper {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in for `showtell-sck watch` that says `lines`, then waits for its stdin to close.
    fn helper(dir: &Dir, lines: &[&str]) -> PathBuf {
        let script = dir.0.join("showtell-sck");
        let said: String = lines.iter().flat_map(|l| ["echo '", l, "'\n"]).collect();
        std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" > \"$(dirname \"$0\")/args\"\n{said}cat > /dev/null\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    fn watch(dir: &Dir, program: &std::path::Path, args: &[&str]) {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let w = Watch::helper(program, &args, &dir.0);
        // What the helper says arrives while the recording runs.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while steps::read(&dir.0).len() < 4 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        drop(w);
    }

    #[test]
    fn what_the_macos_helper_sees_is_written_down_as_it_comes() {
        let dir = Dir::new("helper");
        let program = helper(
            &dir,
            &[
                r#"{"focus":{"app":"Safari","title":"Checkout"}}"#,
                r#"{"click":{"app":"Safari","at":[700,420],"button":"left","title":"Checkout"}}"#,
                r#"{"click":{"at":[5,5],"button":"right"}}"#,
                r#"{"area":[100,80,1200,800]}"#,
                r#"{"no_clicks":"Clicks are not recorded, because macOS does not let showtell watch the mouse."}"#,
                r#"{"scroll":{"at":[1,1]}}"#,
            ],
        );
        watch(&dir, &program, &["watch", "--exclude-pid", "77", "--window", "4127"]);
        assert_eq!(std::fs::read_to_string(dir.0.join("args")).unwrap().trim(), "watch --exclude-pid 77 --window 4127");
        let seen = steps::read(&dir.0);
        let kinds: Vec<String> = seen.iter().map(|s| serde_json::to_value(s).unwrap()["kind"].as_str().unwrap().to_owned()).collect();
        assert_eq!(kinds, ["focus", "click", "click", "area", "missing"], "a line it does not know is skipped: {seen:?}");
        let Seen::Click { button, at, app, title, .. } = &seen[1] else { panic!("{seen:?}") };
        assert_eq!((button, at, app.as_deref(), title.as_deref()), (&MouseButton::Left, &[700, 420], Some("Safari"), Some("Checkout")));
        assert!(matches!(&seen[2], Seen::Click { app: None, title: None, button: MouseButton::Right, .. }));
        assert!(matches!(&seen[4], Seen::Missing { why } if why.starts_with("Clicks are not recorded")));

        let cfg = cfg(Backend::ScreenCaptureKit, SourceKind::Window, [100, 80, 1200, 800], [2400, 1600], [1200, 800]);
        let wall = |s: &Seen| match s {
            Seen::Focus { wall_us, .. } | Seen::Click { wall_us, .. } | Seen::Area { wall_us, .. } => *wall_us,
            Seen::Missing { .. } => u64::MAX,
        };
        let first = seen.iter().map(wall).min().unwrap();
        let tl = Timeline { spans: vec![(first, first + 60_000_000, 0)], segments: vec![0], video_short_ms: 0 };
        let (steps, note) = steps::to_steps(seen, &tl, &cfg);
        assert_eq!(note.as_deref(), Some("Clicks are not recorded, because macOS does not let showtell watch the mouse."));
        assert_eq!(clicks(&steps).iter().map(|c| c.1).collect::<Vec<_>>(), [[600, 340]], "the click at 5,5 is outside the window");
    }

    #[test]
    fn a_helper_that_cannot_start_or_ends_early_is_a_note_and_never_an_error() {
        let dir = Dir::new("no-helper");
        drop(Watch::helper(std::path::Path::new("/nonexistent/showtell-sck"), &["watch".into()], &dir.0));
        let seen = steps::read(&dir.0);
        assert!(matches!(&seen[..], [Seen::Missing { why }] if why.contains("could not start")), "{seen:?}");

        let early = Dir::new("early");
        let script = early.0.join("showtell-sck");
        std::fs::write(&script, "#!/bin/sh\necho 'showtell-sck: usage' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let w = Watch::helper(&script, &["watch".into()], &early.0);
        std::thread::sleep(std::time::Duration::from_millis(500));
        drop(w);
        assert!(matches!(&steps::read(&early.0)[..], [Seen::Missing { why }] if why.contains("ended")));
    }
}

/// showtell never asks for keys: the X server is asked for mouse buttons only, and so is macOS.
#[test]
fn neither_the_x_server_nor_macos_is_asked_for_keys() {
    #[cfg(target_os = "linux")]
    {
        use x11rb::protocol::xinput::XIEventMask;
        let keys = [XIEventMask::KEY_PRESS, XIEventMask::KEY_RELEASE, XIEventMask::RAW_KEY_PRESS, XIEventMask::RAW_KEY_RELEASE, XIEventMask::FOCUS_IN, XIEventMask::FOCUS_OUT];
        let key_bits = keys.into_iter().fold(0u32, |all, k| all | u32::from(k));
        for asked in steps::x11::selection() {
            let words: Vec<u32> = asked.mask.into_iter().map(u32::from).collect();
            assert_eq!(words.first().map(|w| w & key_bits), Some(0), "a key event is asked for: {words:x?}");
            assert_eq!(words, [u32::from(XIEventMask::RAW_BUTTON_PRESS)], "only a mouse button going down");
        }
    }
    let helper = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sck/main.swift")).unwrap();
    for key in [".keyDown", ".keyUp", ".flagsChanged", "addGlobalMonitorForEvents", "CGRequestListenEventAccess"] {
        assert!(!helper.contains(key), "the macOS helper names {key}");
    }
    assert!(helper.contains("[.leftMouseDown, .rightMouseDown, .otherMouseDown]"), "the helper's event tap asks for mouse buttons going down");
}
