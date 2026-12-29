//! The X11 watcher on a real X server: Xvfb with two app windows and one of showtell's own, a mouse
//! and a keyboard driven by xdotool. Without Xvfb or xdotool it says so and checks nothing.
#![cfg(target_os = "linux")]

use showtell_core::MouseButton;
use showtell_media::steps::{self, Seen, Watch};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, InputFocus, PropMode, WindowClass};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

fn installed(tool: &str) -> bool {
    Command::new("sh").args(["-c", &format!("command -v {tool}")]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// An X server of this test's own, gone when dropped.
struct Xvfb {
    child: Child,
    display: String,
}

impl Xvfb {
    fn start() -> Xvfb {
        // Xvfb takes a free display itself, and says which once it is ready. Without -noreset it starts over
        // when its last client leaves, and refuses the next one meanwhile.
        let mut child = Command::new("Xvfb").args(["-displayfd", "1", "-noreset", "-screen", "0", "1280x800x24", "-nolisten", "tcp"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let mut said = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut said).unwrap();
        let display = format!(":{}", said.trim());
        assert!(x11rb::connect(Some(&display)).is_ok(), "Xvfb said {said:?}");
        Xvfb { child, display }
    }

    fn xdotool(&self, args: &str) {
        let ok = Command::new("xdotool").args(args.split(' ')).env("DISPLAY", &self.display).status().unwrap().success();
        assert!(ok, "xdotool {args}");
        std::thread::sleep(Duration::from_millis(150));
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A mapped window at `area` with `WM_CLASS` `class`, a title, and `pid` as `_NET_WM_PID` if given. A
/// title in Latin-1 is only in `WM_NAME`, as older apps write it, and another is in `_NET_WM_NAME`.
fn window(conn: &RustConnection, area: [i16; 4], class: &str, title: &str, pid: Option<u32>) -> u32 {
    let screen = &conn.setup().roots[0];
    let w = conn.generate_id().unwrap();
    let aux = CreateWindowAux::new().background_pixel(screen.white_pixel).event_mask(EventMask::BUTTON_PRESS | EventMask::KEY_PRESS);
    let [x, y, width, height] = area;
    conn.create_window(0, w, screen.root, x, y, width as u16, height as u16, 0, WindowClass::INPUT_OUTPUT, 0, &aux).unwrap();
    conn.change_property8(PropMode::REPLACE, w, AtomEnum::WM_CLASS, AtomEnum::STRING, format!("{}\0{class}\0", class.to_lowercase()).as_bytes()).unwrap();
    let latin1: Option<Vec<u8>> = title.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    match latin1 {
        Some(bytes) => conn.change_property8(PropMode::REPLACE, w, AtomEnum::WM_NAME, AtomEnum::STRING, &bytes).unwrap(),
        None => {
            let utf8 = conn.intern_atom(false, b"UTF8_STRING").unwrap().reply().unwrap().atom;
            let name = conn.intern_atom(false, b"_NET_WM_NAME").unwrap().reply().unwrap().atom;
            conn.change_property8(PropMode::REPLACE, w, name, utf8, title.as_bytes()).unwrap()
        }
    };
    if let Some(pid) = pid {
        let atom = conn.intern_atom(false, b"_NET_WM_PID").unwrap().reply().unwrap().atom;
        conn.change_property32(PropMode::REPLACE, w, atom, AtomEnum::CARDINAL, &[pid]).unwrap();
    }
    conn.map_window(w).unwrap();
    conn.flush().unwrap();
    w
}

fn focus(conn: &RustConnection, w: u32) {
    conn.set_input_focus(InputFocus::PARENT, w, x11rb::CURRENT_TIME).unwrap();
    conn.flush().unwrap();
    // Two looks a quarter of a second apart, and room for a busy machine.
    std::thread::sleep(Duration::from_millis(1000));
}

#[test]
fn the_x11_watcher_records_clicks_and_the_app_in_front_and_never_keys() {
    if !installed("Xvfb") || !installed("xdotool") {
        eprintln!("skipped: the X11 watcher test needs Xvfb and xdotool");
        return;
    }
    let x = Xvfb::start();
    let (conn, _) = x11rb::connect(Some(&x.display)).unwrap();
    let firefox = window(&conn, [100, 100, 500, 400], "Firefox", "Login · Acme", Some(4242));
    let terminal = window(&conn, [700, 100, 400, 300], "Terminal", "zsh — cargo test", None);
    let me = std::process::id();
    let own = window(&conn, [700, 500, 300, 200], "Showtell-app", "showtell capsule", Some(me));
    std::thread::sleep(Duration::from_millis(300));

    let work = std::env::temp_dir().join(format!("showtell-steps-x11-{me}"));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    let watch = Watch::x11(&x.display, me, &work);
    focus(&conn, firefox);
    x.xdotool("mousemove 150 160 click 1");
    x.xdotool("click 3");
    x.xdotool("type --delay 20 hunter2");
    x.xdotool("key ctrl+a Return");
    x.xdotool("click 4");
    x.xdotool("mousemove 800 600 click 1");
    focus(&conn, own);
    x.xdotool("mousemove 1200 750 click 2");
    focus(&conn, terminal);
    x.xdotool("mousemove 710 120 click 1");
    // With no window manager to say which is active, the keyboard can follow the pointer.
    focus(&conn, 1);
    x.xdotool("mousemove 200 200");
    std::thread::sleep(Duration::from_millis(1000));
    drop(watch);

    let file = std::fs::read_to_string(work.join(steps::FILE)).unwrap();
    let seen = steps::read(&work);
    let got: Vec<String> = seen
        .iter()
        .map(|s| match s {
            Seen::Focus { app, title, .. } => format!("focus {app} {title:?}"),
            Seen::Click { button, at, app, title, .. } => format!("{button:?} {at:?} {app:?} {title:?}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        got,
        [
            r#"focus Firefox Some("Login · Acme")"#,
            r#"Left [150, 160] Some("Firefox") Some("Login · Acme")"#,
            r#"Right [150, 160] Some("Firefox") Some("Login · Acme")"#,
            r#"Middle [1200, 750] None None"#,
            r#"focus Terminal Some("zsh — cargo test")"#,
            r#"Left [710, 120] Some("Terminal") Some("zsh — cargo test")"#,
            r#"focus Firefox Some("Login · Acme")"#,
        ],
        "the wheel, a click on showtell's own window and showtell in front are not steps:\n{file}"
    );
    assert!(matches!(seen[1], Seen::Click { button: MouseButton::Left, .. }));
    for typed in ["hunter2", "Return", "ctrl"] {
        assert!(!file.to_lowercase().contains(&typed.to_lowercase()), "{typed:?} was written down:\n{file}");
    }
    std::fs::remove_dir_all(&work).unwrap();
}
