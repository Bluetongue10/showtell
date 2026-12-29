//! `showtell check`, run as an agent runs it: the answer on stdout, as JSON with `--json`, and an
//! exit code to branch on: 0 when the area changed, 4 when it did not, 5 when it cannot be checked.

mod common;

use common::{Lib, Out};
use serde_json::Value;
use showtell_core::bundle::{read_bundle, write_bundle_files};
use showtell_core::{Annotation, Manifest, Source, SourceKind};

impl Lib {
    /// `showtell check <args> --json` on the X display `display`, or with none.
    fn check(&self, args: &[&str], display: Option<&str>) -> Out {
        let mut c = self.command(&[&["check"], args, &["--json"]].concat());
        c.env_remove("XAUTHORITY");
        match display {
            Some(d) => c.env("DISPLAY", d),
            None => c.env_remove("DISPLAY"),
        };
        common::finish(c)
    }

    /// Why `at` cannot be checked, and what it says about it.
    fn cannot(&self, at: &str, display: Option<&str>) -> (String, String) {
        let o = self.check(&[at], display);
        assert_eq!(o.code, 5, "{at}: {} {}", o.out, o.err);
        let v = answer(&o);
        assert_eq!(v["result"], "cannot_check");
        (v["reason"].as_str().unwrap().to_owned(), v["message"].as_str().unwrap().to_owned())
    }

    /// Adds a whole copy of the walkthrough as the folder `name`, with its own id and the source `source`.
    fn recorded_from(&self, name: &str, source: Option<Source>) {
        self.edited_copy(name, |m| m.source = source);
    }

    fn edited_copy(&self, name: &str, edit: impl FnOnce(&mut Manifest)) {
        let dir = self.0.join(name);
        common::copy(&self.0.join("walkthrough.showtell"), &dir);
        let (mut m, t) = read_bundle(&dir).unwrap();
        m.id = format!("01JFBCHECK{:0>16}", name.to_uppercase());
        edit(&mut m);
        write_bundle_files(&dir, &m, &t).unwrap();
    }
}

fn answer(o: &Out) -> Value {
    serde_json::from_str(&o.out).unwrap_or_else(|e| panic!("{e}: {} {}", o.out, o.err))
}

fn display(id: &str, (width_px, height_px): (u32, u32)) -> Source {
    Source { kind: SourceKind::Display, name: id.into(), width_px, height_px, scale: None, id: Some(id.into()), app: None, title: None }
}

fn window(id: &str, app: &str, title: &str, (width_px, height_px): (u32, u32)) -> Source {
    Source { kind: SourceKind::Window, name: format!("{app} — {title}"), width_px, height_px, scale: None, id: Some(id.into()), app: Some(app.into()), title: Some(title.into()) }
}

#[test]
fn only_a_drawing_or_a_mark_can_be_checked() {
    let lib = Lib::new();
    for at in ["latest", "latest@0:05", "latest@f02"] {
        let o = lib.check(&[at], None);
        assert_eq!(o.code, 2, "{at}: {}", o.err);
        assert!(o.err.contains("check needs a drawing or mark after the @, such as latest@a1"), "{}", o.err);
    }
    assert_eq!(lib.check(&["nothing-like-this@a1"], None).code, 1);
    assert_eq!(lib.check(&["latest@a9"], None).code, 1);
}

#[test]
fn a_mark_set_from_the_keyboard_has_no_place_to_check() {
    let lib = Lib::new();
    lib.add("keys", |m| m.annotations.push(Annotation::Mark { id: "m9".into(), t: 3000, label: None, at: None }));
    let (reason, message) = lib.cannot("keys@m9", None);
    assert_eq!((reason.as_str(), message.as_str()), ("no_place", "mark m9 was set from the keyboard, so it has no place on the screen to check"));
    // The text says the same, and names the mark.
    let o = lib.command(&["check", "keys@m9"]).output().unwrap();
    assert_eq!(String::from_utf8(o.stdout).unwrap(), format!("cannot check m9: {message}\n"));
    assert_eq!(o.status.code(), Some(5));
}

#[test]
fn a_video_that_is_not_a_capture_of_a_screen_cannot_be_checked() {
    let lib = Lib::new();
    lib.recorded_from("imported", Some(Source { kind: SourceKind::File, name: "demo.mp4".into(), width_px: 1280, height_px: 800, scale: None, id: None, app: None, title: None }));
    lib.recorded_from("unnamed", None);
    let (reason, message) = lib.cannot("imported@a1", Some(":0"));
    assert_eq!(reason, "no_source");
    assert!(message.contains("imported video (demo.mp4)"), "{message}");
    assert_eq!(lib.cannot("unnamed@a1", Some(":0")).0, "no_source");
}

/// What only an X display can show: a private one per test, which no window manager runs.
#[cfg(target_os = "linux")]
mod on_x11 {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};

    use showtell_core::bundle::claim_dir;
    use showtell_core::check::Pixmap;
    use showtell_core::*;
    use showtell_media::{ffmpeg, pipeline};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::*;
    use x11rb::rust_connection::RustConnection;
    use x11rb::wrapper::ConnectionExt as _;

    /// An Xvfb server that ends with the test, and a connection to it that keeps its windows open.
    struct Xvfb {
        server: Child,
        display: String,
        conn: Option<RustConnection>,
    }

    impl Xvfb {
        fn start(width: u32, height: u32, more: &[&str]) -> Xvfb {
            let size = format!("{width}x{height}x24");
            let mut server = Command::new("Xvfb")
                .args(["-displayfd", "1", "-screen", "0", &size, "-nolisten", "tcp", "-noreset"])
                .args(more)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("the tests of showtell check need Xvfb");
            let mut number = String::new();
            BufReader::new(server.stdout.take().unwrap()).read_line(&mut number).unwrap();
            Xvfb { server, display: format!(":{}", number.trim()), conn: None }
        }

        fn display(&self) -> Option<&str> {
            Some(&self.display)
        }

        fn conn(&mut self) -> &RustConnection {
            let display = self.display.clone();
            self.conn.get_or_insert_with(|| x11rb::connect(Some(&display)).unwrap().0)
        }

        fn root(&mut self) -> Window {
            self.conn().setup().roots[0].root
        }

        fn atom(&mut self, name: &str) -> Atom {
            self.conn().intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom
        }

        /// Shows `picture` on the whole screen, as the desktop's background.
        fn show(&mut self, picture: &Pixmap) {
            let root = self.root();
            let conn = self.conn();
            let (w, h) = (picture.width() as u16, picture.height() as u16);
            let (pixmap, gc) = (conn.generate_id().unwrap(), conn.generate_id().unwrap());
            conn.create_pixmap(24, pixmap, root, w, h).unwrap();
            conn.create_gc(gc, pixmap, &CreateGCAux::new()).unwrap();
            let bgrx: Vec<u8> = picture.pixels().iter().flat_map(|p| [p.blue(), p.green(), p.red(), 0]).collect();
            for (i, rows) in bgrx.chunks(usize::from(w) * 4 * 64).enumerate() {
                conn.put_image(ImageFormat::Z_PIXMAP, pixmap, gc, w, (rows.len() / (usize::from(w) * 4)) as u16, 0, (i * 64) as i16, 0, 24, rows).unwrap();
            }
            conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixmap(pixmap)).unwrap();
            conn.clear_area(false, root, 0, 0, 0, 0).unwrap();
            conn.free_pixmap(pixmap).unwrap();
            conn.sync().unwrap();
        }

        /// Opens a window of `app` called `title`, as a window manager would list it.
        fn open(&mut self, app: &str, title: &str, [x, y, w, h]: [i16; 4]) -> Window {
            let (root, utf8, name) = (self.root(), self.atom("UTF8_STRING"), self.atom("_NET_WM_NAME"));
            let conn = self.conn();
            let id = conn.generate_id().unwrap();
            let look = CreateWindowAux::new().background_pixel(0x00c0_4040).override_redirect(1);
            conn.create_window(24, id, root, x, y, w as u16, h as u16, 0, WindowClass::INPUT_OUTPUT, 0, &look).unwrap();
            conn.change_property8(PropMode::REPLACE, id, AtomEnum::WM_CLASS, AtomEnum::STRING, format!("{}\0{app}\0", app.to_lowercase()).as_bytes()).unwrap();
            conn.change_property8(PropMode::REPLACE, id, name, utf8, title.as_bytes()).unwrap();
            conn.map_window(id).unwrap();
            conn.sync().unwrap();
            id
        }

        /// Says which windows are open, from the bottom one up, as a window manager does.
        fn stack(&mut self, windows: &[Window]) {
            let (root, list) = (self.root(), self.atom("_NET_CLIENT_LIST_STACKING"));
            let conn = self.conn();
            conn.change_property32(PropMode::REPLACE, root, list, AtomEnum::WINDOW, windows).unwrap();
            conn.sync().unwrap();
        }
    }

    impl Drop for Xvfb {
        fn drop(&mut self) {
            drop(self.conn.take());
            let _ = self.server.kill();
            let _ = self.server.wait();
        }
    }

    fn hex(id: Window) -> String {
        format!("0x{id:x}")
    }

    #[test]
    fn without_a_display_or_permission_to_read_it_there_is_nothing_to_check() {
        let lib = Lib::new();
        lib.recorded_from("screen", Some(display("screen", (1280, 800))));
        let (reason, message) = lib.cannot("screen@a1", None);
        assert_eq!(reason, "no_display");
        assert!(message.contains("DISPLAY is not set"), "{message}");
        let (reason, message) = lib.cannot("screen@a1", Some(":4917"));
        assert_eq!(reason, "no_display");
        assert!(message.contains("cannot open the X display :4917"), "{message}");

        // A server that only lets in clients with its cookie, which this one does not have.
        let cookie = std::env::temp_dir().join(format!("showtell-check-cookie-{}", std::process::id()));
        let field = |b: &[u8]| [&(b.len() as u16).to_be_bytes()[..], b].concat();
        std::fs::write(&cookie, [&0xffffu16.to_be_bytes()[..], &field(b""), &field(b""), &field(b"MIT-MAGIC-COOKIE-1"), &field(&[7; 16])].concat()).unwrap();
        let locked = Xvfb::start(640, 400, &["-auth", cookie.to_str().unwrap()]);
        let (reason, message) = lib.cannot("screen@a1", locked.display());
        let _ = std::fs::remove_file(&cookie);
        assert_eq!(reason, "no_permission");
        assert!(message.starts_with(&format!("the X server at {} does not let this process read the screen", locked.display)), "{message}");
    }

    #[test]
    fn a_monitor_that_is_gone_or_now_another_size_cannot_be_checked() {
        let lib = Lib::new();
        lib.recorded_from("hdmi", Some(display("HDMI-9", (1280, 800))));
        lib.recorded_from("screen", Some(display("screen", (1280, 800))));
        let x = Xvfb::start(800, 600, &[]);
        let (reason, message) = lib.cannot("hdmi@a1", x.display());
        assert_eq!(reason, "display_gone");
        assert_eq!(message, "display \"HDMI-9\" (HDMI-9) is not connected. Connected now: screen");
        let (reason, message) = lib.cannot("screen@a1", x.display());
        assert_eq!(reason, "size_changed");
        assert!(message.contains("is 800x600 pixels now and was 1280x800 when it was recorded"), "{message}");
    }

    #[test]
    fn a_window_that_is_closed_minimised_or_covered_cannot_be_checked_and_a_moved_one_can() {
        let lib = Lib::new();
        let mut x = Xvfb::start(1600, 1000, &[]);
        let shop = x.open("Firefox", "Checkout", [100, 100, 1280, 800]);
        let hidden = x.open("Firefox", "Docs", [100, 100, 1280, 800]);
        x.conn().unmap_window(hidden).unwrap();
        x.stack(&[shop, hidden]);

        lib.recorded_from("closed", Some(window("0x7fff001", "Firefox", "Settings", (1280, 800))));
        lib.recorded_from("minimised", Some(window(&hex(hidden), "Firefox", "Docs", (1280, 800))));
        lib.recorded_from("moved", Some(window(&hex(shop), "Firefox", "Checkout", (1280, 800))));
        lib.recorded_from("restarted", Some(window("0x7fff002", "Firefox", "Checkout", (1280, 800))));
        lib.recorded_from("resized", Some(window(&hex(shop), "Firefox", "Checkout", (1366, 800))));

        let (reason, message) = lib.cannot("closed@a1", x.display());
        assert_eq!((reason.as_str(), message.as_str()), ("window_closed", "window \"Firefox — Settings\" (0x7fff001) is closed. Open it at the same size and check again"));
        let (reason, message) = lib.cannot("minimised@a1", x.display());
        assert_eq!(reason, "window_minimised");
        assert_eq!(message, format!("window \"Firefox — Docs\" ({}) is minimised. Restore it and check again", hex(hidden)));
        assert_eq!(lib.cannot("resized@a1", x.display()).0, "size_changed");

        // The window is somewhere else now, at the same size, and the check is of the window. A window
        // of the same app and title stands in for one that closed, as after a restart.
        for name in ["moved", "restarted"] {
            let o = lib.check(&[&format!("{name}@a1")], x.display());
            let v = answer(&o);
            assert!(o.code == 0 || o.code == 4, "{name}: {} {}", o.out, o.err);
            assert_eq!(v["source"], serde_json::json!({ "kind": "window", "name": "Firefox — Checkout", "id": hex(shop) }), "{name}");
        }

        // a1's area is at the top right of the window. A terminal opened over it hides it.
        let terminal = x.open("Terminal", "zsh", [1100, 60, 400, 200]);
        x.stack(&[shop, hidden, terminal]);
        let (reason, message) = lib.cannot("moved@a1", x.display());
        assert_eq!(reason, "window_covered");
        assert_eq!(message, "window \"Terminal — zsh\" lies over the area in window \"Firefox — Checkout\". Bring \"Firefox — Checkout\" to the front and check again");
    }

    #[test]
    fn drawings_that_cover_the_area_in_the_recording_leave_nothing_to_compare() {
        let lib = Lib::new();
        // A spotlight elsewhere dims the whole screen around it, from the start and on the video.
        lib.edited_copy("dimmed", |m| {
            m.source = Some(display("screen", (1280, 800)));
            let stroke = Stroke { id: "a0".into(), t_start: 0, t_end: 300, t_cleared: None, color: None, bbox: [0, 700, 100, 50] };
            m.annotations.push(Annotation::Spotlight { stroke, shape: SpotShape::Rect });
        });
        let x = Xvfb::start(1280, 800, &[]);
        let (reason, message) = lib.cannot("dimmed@a1", x.display());
        assert_eq!(reason, "no_picture");
        assert_eq!(message, "drawings that were still on the screen at 0:04.95 cover most of the area in the recording's picture of it");
    }

    #[test]
    fn a_picture_that_is_not_the_size_of_the_video_is_refused() {
        // 200000 x 400000 px, which would take 320 GB.
        let huge = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x03\x0d@\x00\x06\x1a\x80\x08\x06\x00\x00\x00\x02J:\x9a\x00\x00\x00\x0bIDATx\x9cc`\x00\x02\x00\x00\x05\x00\x01z^\xab?\x00\x00\x00\x00IEND\xaeB`\x82";
        let lib = Lib::new();
        lib.edited_copy("huge", |m| {
            m.source = Some(display("screen", (1280, 800)));
            m.frames[1].before_file = Some("frames/a1.before.png".into());
        });
        std::fs::write(lib.0.join("huge/frames/a1.before.png"), huge).unwrap();
        lib.edited_copy("larger", |m| m.source = Some(display("screen", (1280, 720))));
        let x = Xvfb::start(1280, 800, &[]);
        let o = lib.check(&["huge@a1"], x.display());
        assert!(o.code == 3 && o.err.contains("a1.before.png is 200000x400000, not the video's 1280x800"), "{} {}", o.code, o.err);
        let o = lib.check(&["larger@a1"], x.display());
        assert!(o.code == 3 && o.err.contains("the video is 1280x800, larger than the 1280x720 it recorded"), "{} {}", o.code, o.err);
    }

    const SCREEN: (u32, u32) = (2560, 1600);
    const VIDEO: (u32, u32) = (1280, 800);

    /// The review screen of the design mockups, at 2560x1600.
    fn screen() -> Pixmap {
        Pixmap::load_png(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/mockups/png/d-review.png")).unwrap()
    }

    /// Records `seconds` of the X display `screen_of` as showtell records an X11 display at 720p, and makes a bundle
    /// of it in `library` with a box `bbox` drawn from `drawn_ms`.
    fn record(screen_of: &str, library: &Path, seconds: u32, bbox: BBox, drawn_ms: Ms) -> PathBuf {
        let video = library.join("capture.mp4");
        let grab = [
            "-f", "x11grab", "-framerate", "30", "-video_size", &format!("{}x{}", SCREEN.0, SCREEN.1), "-draw_mouse", "1",
            "-i", &format!("{screen_of}+0,0"), "-t", &seconds.to_string(), "-vf", &format!("scale={}:{}", VIDEO.0, VIDEO.1),
            "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency", "-crf", "23", "-pix_fmt", "yuv420p", "-g", "60",
        ];
        ffmpeg::run(&[&grab[..], &[video.to_str().unwrap()]].concat()).unwrap();

        let duration_ms = Ms::from(seconds) * 1000;
        let stroke = Stroke { id: "a1".into(), t_start: drawn_ms, t_end: drawn_ms + 400, t_cleared: None, color: None, bbox };
        let annotations = vec![Annotation::Box { stroke }];
        let mut m = Manifest {
            schema: BUNDLE_SCHEMA.into(),
            id: "01JFBCHECKONXVFB0000000000".into(),
            title: "Check".into(),
            created_at: "2026-12-29T12:00:00Z".into(),
            duration_ms,
            mode: Mode::Walkthrough,
            recorder: Recorder { version: String::new(), os: String::new(), capture: String::new(), extra: Default::default() },
            video: Video { file: "video.mp4".into(), width: VIDEO.0, height: VIDEO.1, fps: 30, overlay: Overlay::Burned, subtitles: None, extra: Default::default() },
            source: Some(display("screen", SCREEN)),
            audio: Audio::default(),
            transcript: TranscriptRef { file: "transcript.json".into(), language: "en".into(), granularity: Granularity::Word, error: None },
            captions: None,
            imports: vec![],
            pauses: vec![],
            frames: keyframes::select_frames(&annotations, &[], duration_ms, &[], 20, &keyframes::never_same),
            annotations,
            screenshot_cadence: None,
            contact_sheet: None,
            steps: vec![],
            steps_note: None,
            readme: "README.md".into(),
            extra: Default::default(),
        };
        let dir = claim_dir(library, "2026-12-29_1200", "Check", &m.id).unwrap();
        pipeline::render_and_write(&dir, &mut m, &Transcript::empty("en"), &video).unwrap();
        std::fs::remove_file(video).unwrap();
        dir
    }

    /// Every file in a folder and its size, to tell that nothing in it changed.
    fn files(dir: &Path) -> Vec<(PathBuf, u64)> {
        let mut out: Vec<(PathBuf, u64)> = std::fs::read_dir(dir).unwrap().flatten().flat_map(|e| match e.path() {
            p if p.is_dir() => files(&p),
            p => vec![(p.clone(), p.metadata().unwrap().len())],
        }).collect();
        out.sort();
        out
    }

    #[test]
    fn a_check_on_a_private_display_sees_a_fix_and_only_a_fix() {
        let mut x = Xvfb::start(SCREEN.0, SCREEN.1, &[]);
        let mut picture = screen();
        x.show(&picture);
        let lib = Lib::new();
        // A box around the Log in button, drawn 2 s in.
        let bundle = record(&x.display, &lib.0, 3, [655, 200, 100, 35], 2000);
        let kept = files(&bundle);
        assert!(bundle.join("frames/a1.before.png").is_file() && bundle.join("frames/a1.crop.png").is_file());

        let out = lib.0.join("pictures");
        let at = format!("{}@a1", bundle.display());
        let same = lib.check(&[&at, "--out", out.to_str().unwrap()], x.display());
        assert_eq!(same.code, 4, "{} {}", same.out, same.err);
        let v = answer(&same);
        assert_eq!((v["result"].as_str(), v["changed_pixels"].as_u64()), (Some("unchanged"), Some(0)), "{v}");
        assert_eq!(v["area"], serde_json::json!([591, 136, 228, 163]));
        assert_eq!(v["source"], serde_json::json!({ "kind": "display", "name": "screen", "id": "screen" }));
        assert_eq!(v["before_ms"], 1750);
        for (key, size) in [("before", (228, 163)), ("now", (228, 163)), ("picture", (228 * 3 + 16, 163))] {
            let path = v[key].as_str().unwrap();
            assert!(path.starts_with(out.to_str().unwrap()), "{key}: {path}");
            let p = Pixmap::load_png(path).unwrap();
            assert_eq!((p.width(), p.height()), size, "{key}");
        }

        // The fix: the button turns green.
        let green = tiny_skia::Paint { shader: tiny_skia::Shader::SolidColor(tiny_skia::Color::from_rgba8(22, 163, 74, 255)), ..Default::default() };
        picture.fill_rect(tiny_skia::Rect::from_xywh(1320.0, 407.0, 108.0, 50.0).unwrap(), &green, tiny_skia::Transform::identity(), None);
        x.show(&picture);
        let fixed = lib.check(&[&at], x.display());
        assert_eq!(fixed.code, 0, "{} {}", fixed.out, fixed.err);
        let v = answer(&fixed);
        assert_eq!(v["result"], "changed");
        assert!(v["changed_pixels"].as_u64().unwrap() > 1000, "{v}");
        let [cx, cy, cw, ch] = [0, 1, 2, 3].map(|i| v["changes"][i].as_i64().unwrap());
        assert!(cx >= 658 && cy >= 201 && cx + cw <= 716 && cy + ch <= 231, "the changes are the button's: {v}");
        assert!(!v["picture"].as_str().unwrap().starts_with(out.to_str().unwrap()), "a new folder unless --out is given");

        let text = lib.command(&["check", &at]).env("DISPLAY", &x.display).output().unwrap();
        let text = String::from_utf8(text.stdout).unwrap();
        assert!(text.starts_with("changed: "), "{text}");
        assert!(text.contains("Compared 228x163 at (591, 136) with display \"screen\" now, and the recording at 0:01.75\n"), "{text}");
        assert_eq!(files(&bundle), kept, "the recording is left as it was");
    }
}
