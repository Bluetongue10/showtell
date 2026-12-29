//! Repro steps: which app is in front with which window title, and each mouse button pressed, while
//! a recording runs. Linux asks the X server, macOS the `showtell-sck watch` helper. Both write what
//! they see to `steps.jsonl` in the work folder, a line at a time, so a capture kept after a crash
//! still has it. Processing turns it into the bundle's steps, in video pixels.
//!
//! Keys are never asked for. The X server is asked for mouse buttons only, and so is macOS.

use crate::capture::{sck, wall_us, Backend, CaptureConfig};
use crate::process::spawn_tied;
use crate::session::Timeline;
use serde::{Deserialize, Serialize};
use showtell_core::{MouseButton, Point, SourceKind, Step};
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const FILE: &str = "steps.jsonl";

/// How often the app in front is looked at.
const SAMPLE: Duration = Duration::from_millis(250);

/// What was seen while recording, on the wall clock and where the screen has it: X11 pixels or
/// macOS points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Seen {
    Focus {
        wall_us: u64,
        app: String,
        #[serde(default)]
        title: Option<String>,
    },
    Click {
        wall_us: u64,
        button: MouseButton,
        at: [i32; 2],
        #[serde(default)]
        app: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    /// Where the recorded window is from now on. ScreenCaptureKit follows a window that moves.
    Area { wall_us: u64, area: [i32; 4] },
    /// What cannot be recorded, and why.
    Missing { why: String },
}

impl Seen {
    fn wall_us(&self) -> u64 {
        match self {
            Seen::Focus { wall_us, .. } | Seen::Click { wall_us, .. } | Seen::Area { wall_us, .. } => *wall_us,
            Seen::Missing { .. } => 0,
        }
    }
}

/// `steps.jsonl`. A line that cannot be written is lost, never the recording.
struct Log(Option<File>);

impl Log {
    fn open(work_dir: &Path) -> Log {
        let path = work_dir.join(FILE);
        match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            Ok(f) => Log(Some(f)),
            Err(e) => {
                eprintln!("showtell: warning: no repro steps, because {} cannot be written: {e}", path.display());
                Log(None)
            }
        }
    }

    fn add(&mut self, seen: &Seen) {
        let Some(f) = &mut self.0 else { return };
        let line = serde_json::to_string(seen).unwrap_or_default() + "\n";
        if let Err(e) = f.write_all(line.as_bytes()) {
            eprintln!("showtell: warning: repro steps stop here, because they cannot be written: {e}");
            self.0 = None;
        }
    }
}

/// What was seen during the capture in `work_dir`. A line that cannot be read, such as one cut short
/// by a crash, is skipped.
pub fn read(work_dir: &Path) -> Vec<Seen> {
    let Ok(text) = std::fs::read_to_string(work_dir.join(FILE)) else { return vec![] };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The bundle's steps from the capture in `work_dir`, and why some are missing.
pub fn for_bundle(work_dir: &Path, tl: &Timeline, cfg: &CaptureConfig) -> (Vec<Step>, Option<String>) {
    to_steps(read(work_dir), tl, cfg)
}

/// Times into the video and positions in video pixels. A click outside the recorded area or while
/// paused is left out. An app that came to the front while paused is in front from the resume on.
pub fn to_steps(mut seen: Vec<Seen>, tl: &Timeline, cfg: &CaptureConfig) -> (Vec<Step>, Option<String>) {
    seen.sort_by_key(Seen::wall_us);
    let end = tl.spans.last().map_or(0, |s| s.1);
    let recording = |wall: u64| tl.spans.iter().any(|&(first, stop, _)| (first..=stop).contains(&wall));
    let (mut steps, mut note, mut area) = (vec![], None, cfg.logical_bounds());
    for s in seen {
        match s {
            Seen::Missing { why } => {
                note.get_or_insert(why);
            }
            Seen::Area { area: now, .. } => area = now,
            Seen::Focus { wall_us, app, title } if wall_us <= end => {
                let t = tl.to_ms(wall_us);
                // Of two apps in front at one time of the video, as during a pause, the second is what it shows.
                if matches!(steps.last(), Some(Step::Focus { t: last, .. }) if *last == t) {
                    steps.pop();
                }
                let front = steps.iter().rev().find_map(|s| match s {
                    Step::Focus { app, title, .. } => Some((app, title)),
                    Step::Click { .. } => None,
                });
                if front != Some((&app, &title)) {
                    steps.push(Step::Focus { t, app, title });
                }
            }
            Seen::Click { wall_us, button, at, app, title } if recording(wall_us) => {
                if let Some(at) = to_video(at, area, (cfg.width, cfg.height)) {
                    steps.push(Step::Click { t: tl.to_ms(wall_us), button, at, app, title });
                }
            }
            Seen::Focus { .. } | Seen::Click { .. } => {}
        }
    }
    (steps, note)
}

/// A point on the screen in the video of `area`, `[x, y, width, height]` on the same screen, recorded
/// at `video` pixels. `None` when the point is outside the area.
fn to_video([x, y]: [i32; 2], [ax, ay, aw, ah]: [i32; 4], (vw, vh): (u32, u32)) -> Option<Point> {
    let (dx, dy) = (i64::from(x) - i64::from(ax), i64::from(y) - i64::from(ay));
    if dx < 0 || dy < 0 || dx >= i64::from(aw) || dy >= i64::from(ah) {
        return None;
    }
    Some([(dx * i64::from(vw) / i64::from(aw)) as i32, (dy * i64::from(vh) / i64::from(ah)) as i32])
}

/// Watches the screen of a recording until dropped.
pub struct Watch {
    stop: Arc<AtomicBool>,
    helper: Option<Child>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    /// Watches what the recording `cfg` describes, into `work_dir`. Nothing here fails the recording:
    /// what cannot be watched is written down as missing.
    pub fn start(cfg: &CaptureConfig, work_dir: &Path) -> Watch {
        let me = std::process::id();
        match cfg.backend {
            Backend::X11 => Watch::x11(&cfg.display, me, work_dir),
            Backend::ScreenCaptureKit => {
                let mut args = vec!["watch".to_string(), "--exclude-pid".into(), me.to_string()];
                if let (SourceKind::Window, Some(id)) = (cfg.source_kind, &cfg.source_id) {
                    args.extend(["--window".into(), id.clone()]);
                }
                Watch::helper(&sck::helper(), &args, work_dir)
            }
        }
    }

    /// Asks the X server on `display`. Windows of the process `exclude_pid` are showtell's own: clicks
    /// on them are not steps, and while one is in front, the app before it still is.
    pub fn x11(display: &str, exclude_pid: u32, work_dir: &Path) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let mut log = Log::open(work_dir);
        let (display, stopped) = (display.to_owned(), stop.clone());
        let thread = std::thread::spawn(move || {
            #[cfg(target_os = "linux")]
            if let Err(e) = x11::run(&display, exclude_pid, &stopped, &mut log) {
                log.add(&Seen::Missing { why: format!("Steps stop early, because the X display could not be watched: {e:#}.") });
            }
            #[cfg(not(target_os = "linux"))]
            let _ = (display, exclude_pid, stopped, &mut log);
        });
        Watch { stop, helper: None, thread: Some(thread) }
    }

    /// Runs `program` with `args`, which prints a line of JSON for each thing it sees, until stdin closes.
    pub fn helper(program: &Path, args: &[String], work_dir: &Path) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let mut log = Log::open(work_dir);
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = match spawn_tied(cmd) {
            Ok(child) => child,
            Err(e) => {
                log.add(&Seen::Missing { why: format!("Steps are not recorded, because {} could not start: {e}.", program.display()) });
                return Watch { stop, helper: None, thread: None };
            }
        };
        let out = child.stdout.take();
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            for line in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok) {
                match serde_json::from_str::<Said>(&line) {
                    Ok(said) => log.add(&said.seen(wall_us())),
                    Err(e) => eprintln!("showtell: warning: the watch helper said something unknown: {e}: {line}"),
                }
            }
            if !stopped.load(Ordering::Relaxed) {
                log.add(&Seen::Missing { why: "Steps stop early, because the helper that watches the screen ended.".into() });
            }
        });
        Watch { stop, helper: Some(child), thread: Some(thread) }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mut child) = self.helper.take() {
            drop(child.stdin.take());
            let until = Instant::now() + Duration::from_millis(500);
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A line of `showtell-sck watch`.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Said {
    Focus {
        app: String,
        #[serde(default)]
        title: Option<String>,
    },
    Click {
        button: MouseButton,
        at: [i32; 2],
        #[serde(default)]
        app: Option<String>,
        #[serde(default)]
        title: Option<String>,
    },
    Area([i32; 4]),
    NoClicks(String),
}

impl Said {
    fn seen(self, wall_us: u64) -> Seen {
        match self {
            Said::Focus { app, title } => Seen::Focus { wall_us, app, title },
            Said::Click { button, at, app, title } => Seen::Click { wall_us, button, at, app, title },
            Said::Area(area) => Seen::Area { wall_us, area },
            Said::NoClicks(why) => Seen::Missing { why },
        }
    }
}

#[cfg(target_os = "linux")]
pub mod x11 {
    use super::{Log, Seen, SAMPLE};
    use crate::capture::wall_us;
    use anyhow::{Context, Result};
    use showtell_core::MouseButton;
    use std::os::fd::AsRawFd;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use x11rb::connection::{Connection, RequestConnection as _};
    use x11rb::protocol::xinput::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, Window};
    use x11rb::protocol::Event;
    use x11rb::rust_connection::RustConnection;
    use x11rb::NONE;

    /// All that is asked of the X server: a mouse button went down. Never a key.
    pub fn selection() -> Vec<xinput::EventMask> {
        vec![xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![xinput::XIEventMask::RAW_BUTTON_PRESS] }]
    }

    const NO_XINPUT: &str = "Clicks are not recorded, because this X server has no XInput2.";

    /// The app and title of a window: `WM_CLASS` and `_NET_WM_NAME` or `WM_NAME`.
    type Named = (String, Option<String>);

    struct X {
        conn: RustConnection,
        root: Window,
        active: Atom,
        pid: Atom,
        net_name: Atom,
        utf8: Atom,
        compound: Atom,
        exclude_pid: u32,
    }

    pub(super) fn run(display: &str, exclude_pid: u32, stop: &AtomicBool, log: &mut Log) -> Result<()> {
        let (conn, screen) = x11rb::connect(Some(display)).with_context(|| format!("cannot open {display}"))?;
        let root = conn.setup().roots[screen].root;
        let atom = |name: &[u8]| -> Result<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
        let (active, pid, net_name) = (atom(b"_NET_ACTIVE_WINDOW")?, atom(b"_NET_WM_PID")?, atom(b"_NET_WM_NAME")?);
        let (utf8, compound) = (atom(b"UTF8_STRING")?, atom(b"COMPOUND_TEXT")?);
        let x = X { conn, root, active, pid, net_name, utf8, compound, exclude_pid };
        if let Err(why) = x.select_buttons() {
            log.add(&Seen::Missing { why });
        }
        let (mut front, mut next) = (Front::default(), Instant::now());
        while !stop.load(Ordering::Relaxed) {
            while let Some(event) = x.conn.poll_for_event()? {
                if let Event::XinputRawButtonPress(e) = event {
                    if let Some(click) = x.click(e.detail) {
                        log.add(&click);
                    }
                }
            }
            if Instant::now() >= next {
                if let Some(seen) = front.sample(x.front()) {
                    log.add(&seen);
                }
                next = Instant::now() + SAMPLE;
            }
            x.conn.flush()?;
            let wait = next.saturating_duration_since(Instant::now()).min(Duration::from_millis(50));
            let mut fd = libc::pollfd { fd: x.conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one pollfd that lives across the call.
            unsafe { libc::poll(&mut fd, 1, wait.as_millis() as libc::c_int) };
        }
        Ok(())
    }

    /// The app in front, written down once it has been in front for two looks in a row, at the first.
    #[derive(Default)]
    struct Front {
        written: Option<Named>,
        seen: Option<(u64, Named)>,
    }

    impl Front {
        /// `None` when nothing is in front or it is showtell's own window: then what was in front stays.
        fn sample(&mut self, now: Option<Named>) -> Option<Seen> {
            let now = now?;
            if self.written.as_ref() == Some(&now) {
                self.seen = None;
                return None;
            }
            match self.seen.take() {
                Some((wall_us, seen)) if seen == now => {
                    self.written = Some(now.clone());
                    Some(Seen::Focus { wall_us, app: now.0, title: now.1 })
                }
                _ => {
                    self.seen = Some((wall_us(), now));
                    None
                }
            }
        }
    }

    impl X {
        fn select_buttons(&self) -> std::result::Result<(), String> {
            if self.conn.extension_information(xinput::X11_EXTENSION_NAME).ok().flatten().is_none() {
                return Err(NO_XINPUT.into());
            }
            let version = self.conn.xinput_xi_query_version(2, 2).ok().and_then(|c| c.reply().ok());
            if version.is_none_or(|v| v.major_version < 2) {
                return Err(NO_XINPUT.into());
            }
            let selected = self.conn.xinput_xi_select_events(self.root, &selection()).map_err(|e| e.to_string()).and_then(|c| c.check().map_err(|e| e.to_string()));
            selected.map_err(|e| format!("Clicks are not recorded, because the X server refused to report them: {e}."))
        }

        fn click(&self, detail: u32) -> Option<Seen> {
            let button = match detail {
                1 => MouseButton::Left,
                2 => MouseButton::Middle,
                3 => MouseButton::Right,
                8 => MouseButton::Back,
                9 => MouseButton::Forward,
                // 4 to 7 turn the wheel.
                _ => return None,
            };
            let wall_us = wall_us();
            let (at, under) = self.pointer()?;
            if under != NONE && self.card(under, self.pid) == Some(self.exclude_pid) {
                return None;
            }
            let (app, title) = match (under != NONE).then(|| self.named(under)).flatten() {
                Some((app, title)) => (Some(app), title),
                None => (None, None),
            };
            Some(Seen::Click { wall_us, button, at, app, title })
        }

        /// Where the pointer is, and the window an app made under it, or `NONE` over the desktop.
        fn pointer(&self) -> Option<([i32; 2], Window)> {
            let pointer = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
            let mut under = pointer.child;
            for _ in 0..8 {
                if under == NONE || self.prop(under, AtomEnum::WM_CLASS.into()).is_some() {
                    break;
                }
                under = self.conn.query_pointer(under).ok()?.reply().ok()?.child;
            }
            Some(([pointer.root_x.into(), pointer.root_y.into()], under))
        }

        /// The window in front: the one the window manager says is active, else the one with the keyboard.
        fn front(&self) -> Option<Named> {
            let window = match self.card(self.root, self.active).filter(|&w| w != NONE) {
                Some(w) => w,
                None => match self.conn.get_input_focus().ok()?.reply().ok()?.focus {
                    // The keyboard follows the pointer.
                    1 => self.pointer().map(|(_, w)| w).filter(|&w| w != NONE)?,
                    w => self.client_of(w)?,
                },
            };
            if self.card(window, self.pid) == Some(self.exclude_pid) {
                return None;
            }
            self.named(window)
        }

        /// The window an app made that `w` is or is inside of.
        fn client_of(&self, mut w: Window) -> Option<Window> {
            for _ in 0..8 {
                if w == NONE || w == self.root {
                    return None;
                }
                if self.prop(w, AtomEnum::WM_CLASS.into()).is_some() {
                    return Some(w);
                }
                w = self.conn.query_tree(w).ok()?.reply().ok()?.parent;
            }
            None
        }

        fn named(&self, w: Window) -> Option<Named> {
            let class = self.text(w, AtomEnum::WM_CLASS.into())?;
            let mut names = class.split('\0').map(str::trim).filter(|n| !n.is_empty());
            let (instance, class) = (names.next(), names.next());
            let app = class.or(instance)?.to_owned();
            let title = self.text(w, self.net_name).or_else(|| self.text(w, AtomEnum::WM_NAME.into())).map(|t| t.trim_matches('\0').trim().to_owned());
            Some((app, title.filter(|t| !t.is_empty())))
        }

        fn prop(&self, w: Window, prop: Atom) -> Option<Vec<u8>> {
            let r = self.conn.get_property(false, w, prop, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?;
            (r.type_ != NONE && r.format == 8).then_some(r.value)
        }

        fn text(&self, w: Window, prop: Atom) -> Option<String> {
            let r = self.conn.get_property(false, w, prop, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?;
            let encoding = match r.type_ {
                t if t == self.utf8 => Encoding::Utf8,
                t if t == self.compound => Encoding::Compound,
                _ => Encoding::Latin1,
            };
            (r.type_ != NONE && r.format == 8).then(|| decode(encoding, &r.value))
        }

        fn card(&self, w: Window, prop: Atom) -> Option<u32> {
            self.conn.get_property(false, w, prop, AtomEnum::ANY, 0, 1).ok()?.reply().ok()?.value32()?.next()
        }
    }

    /// How a text property is written: `UTF8_STRING`, `STRING` (Latin-1), or `COMPOUND_TEXT`, which is
    /// Latin-1 that holds UTF-8 between `ESC % G` and `ESC % @`, as Xt apps write a title with a dash.
    #[derive(Clone, Copy)]
    enum Encoding {
        Utf8,
        Latin1,
        Compound,
    }

    fn decode(encoding: Encoding, bytes: &[u8]) -> String {
        match encoding {
            Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Encoding::Latin1 => latin1(bytes),
            Encoding::Compound => {
                let mut parts = split(bytes, b"\x1b%G").into_iter();
                let mut out = latin1(parts.next().unwrap_or_default());
                for part in parts {
                    let mut inner = split(part, b"\x1b%@").into_iter();
                    out += &String::from_utf8_lossy(inner.next().unwrap_or_default());
                    inner.for_each(|rest| out += &latin1(rest));
                }
                out
            }
        }
    }

    /// Latin-1 text, leaving out the escape sequences that switch character sets.
    fn latin1(bytes: &[u8]) -> String {
        let (mut out, mut i) = (String::new(), 0);
        while i < bytes.len() {
            if bytes[i] == 0x1b {
                i += 1 + bytes[i + 1..].iter().take_while(|b| (0x20..=0x2f).contains(*b)).count() + 1;
                continue;
            }
            out.push(char::from(bytes[i]));
            i += 1;
        }
        out
    }

    fn split<'a>(bytes: &'a [u8], at: &[u8]) -> Vec<&'a [u8]> {
        let mut parts = vec![];
        let mut rest = bytes;
        while let Some(i) = rest.windows(at.len()).position(|w| w == at) {
            parts.push(&rest[..i]);
            rest = &rest[i + at.len()..];
        }
        parts.push(rest);
        parts
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn titles_read_in_each_way_x_writes_them() {
            assert_eq!(decode(Encoding::Utf8, "zsh — cargo test".as_bytes()), "zsh — cargo test");
            assert_eq!(decode(Encoding::Latin1, b"Login \xb7 Acme"), "Login · Acme");
            assert_eq!(decode(Encoding::Compound, b"Caf\xe9 \x1b%Gzsh \xe2\x80\x94 cargo\x1b%@ \xb7 1"), "Café zsh — cargo · 1");
            assert_eq!(decode(Encoding::Compound, b"\x1b-Aa\xb7b\x1b"), "a·b", "other character sets are not decoded, and their escapes are left out");
        }
    }
}
