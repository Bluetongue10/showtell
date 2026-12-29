use crate::state::*;
use showtell_core::{Mode, Overlay, SourceKind};
use showtell_media::capture::{self, tail_raw, wall_us, Backend, Capture, CaptureConfig, FfmpegCapture, Probe};
use showtell_media::ffmpeg::rms_db;
use showtell_media::importer::{new_id, now_stamps};
use showtell_media::keeper::{self, Keeper};
use showtell_media::live::{self, LiveSource};
use showtell_media::making;
use showtell_media::pipeline::{self, library_dir};
use showtell_media::process::{end_now, say};
use showtell_media::recorder::{is_capturing, next, Input, Phase};
use showtell_media::session::{RecordingSession, WallAnnotation};
use showtell_media::sources::{self, DiscoveredSources, SourceSelection};
use showtell_media::steps::Watch;
use showtell_media::models::Models;
use showtell_media::transcribe::Engine;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub type Shared = Arc<Mutex<Core>>;

/// The speech model, in memory while the live pass or processing uses it and for this long after. Choosing another
/// model makes the next `engine()` load that one, and a recording that holds the old one keeps it.
static MODEL: Keeper<Engine> = Keeper::new(MODEL_IDLE);
const MODEL_IDLE: Duration = Duration::from_secs(120);

/// The chosen model, loaded when it is not in memory. A load takes seconds and tells the panel when it starts and
/// ends, so call this off the main thread and without the core lock.
pub fn engine(app: &AppHandle) -> Result<Engine> {
    let models = Models::system();
    let want = models.resolve()?.id;
    let mut loaded = false;
    let engine = MODEL.get(&want, || {
        loaded = true;
        emit_state(app);
        Engine::load_from(&models)
    });
    if loaded {
        emit_state(app);
    }
    engine
}

/// Load the model now, for a recording that will need it, without holding it.
fn load_engine_soon(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = engine(&app) {
            eprintln!("showtell: transcriber not ready: {e:#}");
        }
    });
}

pub fn transcriber() -> keeper::Status {
    match Models::system().resolve() {
        Ok(chosen) => MODEL.status(&chosen.id),
        Err(_) => keeper::Status::Unloaded,
    }
}

/// Let the model go when it has not been used for `MODEL_IDLE`.
pub fn spawn_model_sweeper(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        if MODEL.sweep(Instant::now()) {
            showtell_media::transcribe::release_freed_memory();
            emit_state(&app);
        }
    });
}

pub fn core(app: &AppHandle) -> Shared {
    app.state::<Shared>().inner().clone()
}

pub fn emit_state(app: &AppHandle) {
    let s = core(app).lock().unwrap().snapshot();
    let _ = app.emit("state", s);
}

pub fn toast(app: &AppHandle, text: &str, detail: &str) {
    let _ = app.emit("toast", json!({ "text": text, "detail": detail }));
}

fn win(app: &AppHandle, label: &str) -> Option<tauri::WebviewWindow> {
    app.get_webview_window(label)
}

pub fn show_panel(app: &AppHandle) {
    if let Some(w) = win(app, "panel") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Logical `[x, y, width, height]` of the monitor under the middle of `bounds`,
/// else the main monitor, else `bounds` itself.
fn host_monitor(found: &DiscoveredSources, bounds: [i32; 4]) -> [i32; 4] {
    let [x, y, w, h] = bounds;
    let (cx, cy) = (x + w / 2, y + h / 2);
    found
        .displays
        .iter()
        .find(|d| cx >= d.x && cx < d.x + d.width as i32 && cy >= d.y && cy < d.y + d.height as i32)
        .or_else(|| found.main_display())
        .map(|d| [d.x, d.y, d.width as i32, d.height as i32])
        .unwrap_or(bounds)
}

#[cfg(target_os = "macos")]
fn float(w: &tauri::WebviewWindow, level: isize) {
    crate::macos::float_everywhere(w, level);
}

#[cfg(not(target_os = "macos"))]
fn float(_: &tauri::WebviewWindow, _: isize) {}

/// The X server's own time. GNOME compares it with the last click or key in the window in use.
#[cfg(target_os = "linux")]
fn x11_now(w: &gtk::gdk::Window) -> Option<(gdkx11::X11Window, u32)> {
    use gtk::prelude::*;
    w.set_events(w.events() | gtk::gdk::EventMask::PROPERTY_CHANGE_MASK);
    let w = w.clone().downcast::<gdkx11::X11Window>().ok()?;
    let now = gdkx11::functions::x11_get_server_time(&w);
    Some((w, now))
}

/// Show the capsule or the transcript above the other windows. Neither accepts the keyboard, so
/// the app in use keeps it. A window that looks older than the last key in that app is held to
/// be refused the focus: GNOME puts it underneath and may say it "is ready", hence the time.
/// GNOME also forgets what a window asked for when it is shown right after it was hidden,
/// hence asking again once it is shown.
#[cfg(target_os = "linux")]
fn show_floating(w: &tauri::WebviewWindow) {
    use gtk::prelude::*;
    let shown = w.clone();
    let _ = w.run_on_main_thread(move || {
        let Ok(win) = shown.gtk_window() else { return };
        win.realize();
        if let Some((w, now)) = win.window().as_ref().and_then(x11_now) {
            w.set_user_time(now);
        }
        win.show_all();
        win.set_keep_above(true);
        win.stick();
        win.set_skip_taskbar_hint(true);
    });
}

#[cfg(not(target_os = "linux"))]
fn show_floating(w: &tauri::WebviewWindow) {
    let _ = w.show();
}

/// NSScreenSaverWindowLevel: above the menu bar, the Dock and full-screen apps.
const DRAW_LEVEL: isize = 1000;
/// The capsule and transcript stay clickable above the draw surface.
const FLOAT_LEVEL: isize = 1001;

fn ensure_capsule(app: &AppHandle, mon: [i32; 4]) {
    if win(app, "capsule").is_some() {
        return;
    }
    let [mx, my, mw, _] = mon;
    let x = mx as f64 + ((mw as f64 - 760.0) / 2.0).max(0.0);
    let y = my as f64 + 16.0;
    let capsule = WebviewWindowBuilder::new(app, "capsule", WebviewUrl::App("capsule.html".into()))
        .title("showtell capsule")
        .inner_size(760.0, 64.0)
        .min_inner_size(760.0, 64.0)
        .max_inner_size(760.0, 64.0)
        .position(x, y)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true);
    // On Linux the app being recorded keeps the keyboard, and `hotkeys::escape_cancels` hears Esc.
    #[cfg(target_os = "linux")]
    let capsule = capsule.focusable(false).focused(false).visible(false);
    #[cfg(not(target_os = "linux"))]
    let capsule = capsule.focused(true);
    if let Ok(w) = capsule.build() {
        float(&w, FLOAT_LEVEL);
        show_floating(&w);
    }
}

fn ensure_overlay(app: &AppHandle, layout: &str, mon: [i32; 4]) {
    if win(app, "overlay").is_some() {
        return;
    }
    let [mx, my, mw, mh] = mon;
    let (url, w, h, x, y) = if layout == "caption" {
        ("overlay.html?layout=caption", 960.0, 120.0, mx as f64 + (mw as f64 - 960.0) / 2.0, my as f64 + mh as f64 - 220.0)
    } else {
        ("overlay.html", 360.0, (mh as f64 - 140.0).max(200.0), mx as f64 + mw as f64 - 376.0, my as f64 + 96.0)
    };
    let overlay = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App(url.into()))
        .title("showtell transcript")
        .inner_size(w, h)
        .min_inner_size(w, h)
        .max_inner_size(w, h)
        .position(x, y)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focusable(false)
        .focused(false)
        .visible(cfg!(not(target_os = "linux")))
        .visible_on_all_workspaces(true)
        .build();
    if let Ok(w) = overlay {
        float(&w, FLOAT_LEVEL);
        show_floating(&w);
    }
}

fn close(app: &AppHandle, label: &str) {
    if let Some(w) = win(app, label) {
        let _ = w.close();
    }
}

fn draw_windows(app: &AppHandle) -> impl Iterator<Item = tauri::WebviewWindow> {
    app.webview_windows().into_iter().filter(|(label, _)| label.starts_with("draw-")).map(|(_, w)| w)
}

fn close_draw_windows(app: &AppHandle) {
    for w in draw_windows(app) {
        // `close` only asks, and the answer to that is to end the drawing.
        let _ = w.destroy();
    }
}

/// Esc, or Cancel on the capsule, during the countdown. The recording takes a moment to start, and what
/// is asked for meanwhile arrives when it runs. Then it is undone.
pub fn cancel(app: &AppHandle) -> bool {
    if dispatch(app, Input::Cancel) {
        return true;
    }
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    let just_started = |r: &mut Recording| r.session.segments.len() == 1 && r.elapsed_ms() < 1000;
    if c.phase != Phase::Recording {
        return false;
    }
    let Some(mut rec) = c.rec.take_if(just_started) else { return false };
    let _ = stop_segment(&mut rec);
    let _ = std::fs::remove_dir_all(&rec.session.work_dir);
    c.phase = Phase::Idle;
    c.active_source_name = None;
    c.source_fallback = None;
    close(app, "capsule");
    close(app, "overlay");
    close_draw_windows(app);
    show_panel(app);
    drop(c);
    emit_state(app);
    true
}

/// Apply one state-machine input. Returns false when the current phase ignores it.
pub fn dispatch(app: &AppHandle, input: Input) -> bool {
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    // A capture that has ended cannot be paused. Stopping keeps what it has.
    let ended = input == Input::TogglePause && c.rec.as_mut().is_some_and(|r| r.capture.ended().is_some());
    let Some(mut to) = next(c.phase, if ended { Input::Stop } else { input }) else { return false };
    // Without a countdown, a start goes straight to recording.
    if to == Phase::Countdown && c.settings.countdown_s.secs() == 0 {
        to = Phase::Recording;
    }
    let from = c.phase;
    c.notice = None;
    #[cfg(target_os = "linux")]
    if to == Phase::Countdown {
        crate::hotkeys::escape_cancels(app, true);
    }
    let res = match (from, to) {
        (_, Phase::Countdown) => start_countdown(app, &mut c),
        (Phase::Countdown, Phase::Recording) => begin_recording(app, &mut c),
        (Phase::Idle | Phase::Review | Phase::Error, Phase::Recording) => prepare(app, &mut c).and_then(|()| begin_recording(app, &mut c)),
        (Phase::Countdown, Phase::Idle) => {
            c.countdown_gen += 1;
            c.prepared = None;
            c.active_source_name = None;
            c.source_fallback = None;
            close(app, "capsule");
            show_panel(app);
            Ok(())
        }
        (Phase::Recording, Phase::Drawing) => open_draw(app, &mut c),
        (Phase::Drawing, Phase::Recording) => {
            close_draw(app, &mut c);
            Ok(())
        }
        (Phase::Recording | Phase::Drawing, Phase::Paused) => {
            if from == Phase::Drawing {
                close_draw(app, &mut c);
            }
            pause(&mut c)
        }
        (Phase::Paused, Phase::Recording) => resume(&mut c),
        (_, Phase::Processing) if is_capturing(from) => {
            if from == Phase::Drawing {
                close_draw(app, &mut c);
            }
            stop_and_process(app, &mut c)
        }
        (Phase::Error | Phase::Review, Phase::Processing) => retry(app, &mut c),
        (_, Phase::Idle) => {
            c.review_path = None;
            c.error = None;
            c.processing = None;
            Ok(())
        }
        _ => Ok(()),
    };
    #[cfg(target_os = "linux")]
    if from == Phase::Countdown {
        release_escape(app.clone());
    }
    // A failed Draw or Resume leaves the recording as it was and says so.
    let keeps_recording = matches!((from, to), (Phase::Recording, Phase::Drawing) | (Phase::Paused, Phase::Recording));
    match res {
        Ok(()) => {
            c.phase = to;
            if let Some(rec) = c.rec.as_ref().filter(|_| to == Phase::Recording) {
                prepare_draw(app, rec);
            }
        }
        Err(e) if keeps_recording => {
            eprintln!("showtell: {from:?} to {to:?} failed: {e:#}");
            let notice = if to == Phase::Drawing {
                "Drawing could not start, so the recording goes on without it."
            } else {
                "The recording could not resume and is still paused. Try again, or stop to keep what you have."
            };
            c.notice = Some(notice.into());
            close_draw_windows(app);
            toast(app, notice, &format!("{e:#}"));
        }
        Err(e) => {
            let starting_or_capturing = [from, to].iter().any(|&p| p == Phase::Countdown || is_capturing(p));
            c.error = Some(ErrorInfo { step: if starting_or_capturing { "screen capture".into() } else { format!("{from:?} to {to:?}") }, message: format!("{e:#}") });
            c.phase = Phase::Error;
            c.prepared = None;
            c.active_source_name = None;
            c.source_fallback = None;
            if let Some(mut r) = c.rec.take() {
                let _ = r.capture.stop_segment();
                c.last_session_dir = Some(r.session.work_dir);
            }
            close(app, "capsule");
            close(app, "overlay");
            close_draw_windows(app);
            show_panel(app);
        }
    }
    drop(c);
    emit_state(app);
    true
}

/// Give Esc back a moment after the countdown. One that comes while the recording starts still means the
/// countdown, and giving a key back loses what is typed on it for up to 100 ms.
#[cfg(target_os = "linux")]
fn release_escape(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        let shared = core(&app);
        let c = shared.lock().unwrap();
        if c.phase != Phase::Countdown {
            crate::hotkeys::escape_cancels(&app, false);
        }
    });
}

/// Look at the screen once for this start, before any countdown: what records, and where the capsule goes.
fn prepare(app: &AppHandle, c: &mut Core) -> Result<()> {
    c.closing = false;
    c.last_session_dir = None;
    c.review_path = None;
    c.error = None;
    c.processing = None;
    let probe = Probe::take()?;
    let (mut cfg, fallback) = CaptureConfig::from_probe(&probe, &c.settings.source, c.settings.system_audio, c.settings.resolution, false)?;
    let mic_fallback = cfg.choose_mic(c.settings.mic.as_ref(), &probe.mics);
    let monitor = host_monitor(&probe.sources, cfg.logical_bounds());
    if let Some(reason) = &fallback {
        toast(app, &format!("Recording {}", cfg.source_name()), reason);
        // A window found again is the one the user chose, so later starts find it under its new id. The
        // main display in place of a source that is gone is for this recording only.
        if cfg.source_kind == SourceKind::Window {
            c.settings.source = SourceSelection::window(cfg.source_id.clone().unwrap_or_default(), cfg.source_app.clone(), cfg.source_title.clone());
            c.settings.save();
            let _ = app.emit("settings", &c.settings);
        }
    }
    c.active_source_name = Some(cfg.source_name());
    c.source_fallback = fallback;
    // The countdown, when there is one, hides the load.
    load_engine_soon(app);
    ensure_capsule(app, monitor);
    if let Some(w) = win(app, "panel") {
        let _ = w.hide();
    }
    c.prepared = Some(Prepared { cfg, monitor, mic_fallback });
    Ok(())
}

fn start_countdown(app: &AppHandle, c: &mut Core) -> Result<()> {
    prepare(app, c)?;
    c.countdown_gen += 1;
    let gen = c.countdown_gen;
    let from = c.settings.countdown_s.secs();
    c.countdown = from;
    let app = app.clone();
    std::thread::spawn(move || {
        for n in (0..from).rev() {
            std::thread::sleep(Duration::from_secs(1));
            let shared = core(&app);
            let mut c = shared.lock().unwrap();
            if c.countdown_gen != gen || c.phase != Phase::Countdown {
                return;
            }
            c.countdown = n;
            drop(c);
            if n > 0 {
                emit_state(&app);
            }
        }
        dispatch(&app, Input::CountdownDone);
    });
    Ok(())
}

fn begin_recording(app: &AppHandle, c: &mut Core) -> Result<()> {
    #[cfg(not(target_os = "linux"))]
    if let Some(cap) = win(app, "capsule") {
        cap.hide()?;
        cap.set_focusable(false)?;
        cap.show()?;
    }
    let meeting = c.settings.mode == Mode::Meeting;
    let Prepared { cfg, monitor: mon, mic_fallback } = c.prepared.take().context("the recording was not prepared")?;
    let id = new_id();
    let (created_at, stamp) = now_stamps();
    let work_dir = pipeline::work_dir(&id);
    std::fs::create_dir_all(&work_dir)?;
    let hhmm = stamp.rsplit('_').next().unwrap_or("").to_string();
    let title = format!("{} {}:{}", if meeting { "Meeting" } else { "Walkthrough" }, &hhmm[..2.min(hhmm.len())], &hhmm[2.min(hhmm.len())..]);
    let session = RecordingSession {
        id,
        title,
        mode: c.settings.mode,
        created_at,
        local_stamp: stamp,
        cfg: cfg.clone(),
        screenshot_cadence: c.settings.screenshot_cadence,
        work_dir: work_dir.clone(),
        segments: vec![],
        annotations: vec![],
        own_windows: vec![],
    };
    let watch = c.settings.steps.then(|| Watch::start(&cfg, &work_dir));
    let capture = FfmpegCapture::new(cfg, work_dir.join("ffmpeg.log"));
    let mut rec = Recording {
        session,
        capture,
        undo: vec![],
        live: None,
        live_src: Arc::new(Mutex::new(LiveSource::default())),
        last_call_sound_us: wall_us(),
        last_mic_sound_us: wall_us(),
        last_look_us: 0,
        drawings: 0,
        monitor: mon,
        watch,
    };
    start_segment(&mut rec)?;
    let no_mic = rec.session.running().and_then(|s| s.files.mic_missing.as_ref());
    c.notice = no_mic.map(|why| format!("No mic audio: {why}. The screen records on.")).or(mic_fallback);
    c.overlay_visible = c.settings.live;
    if c.overlay_visible {
        start_live(app, &mut rec);
        ensure_overlay(app, &c.settings.overlay_layout.clone(), mon);
    }
    c.no_call_audio = false;
    c.no_mic_audio = None;
    c.rec = Some(rec);
    Ok(())
}

fn start_live(app: &AppHandle, rec: &mut Recording) {
    let (app1, app2) = (app.clone(), app.clone());
    rec.live = Some(live::spawn(
        move || engine(&app1),
        rec.live_src.clone(),
        move |lines| {
            let marks: Vec<Value> = {
                let shared = core(&app2);
                let c = shared.lock().unwrap();
                c.rec
                    .as_ref()
                    .map(|r| {
                        r.session
                            .annotations
                            .iter()
                            .filter_map(|a| match a {
                                WallAnnotation::Mark { wall_us, label, .. } => Some(json!({ "t_ms": r.session.recorded_ms(*wall_us), "label": label })),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let _ = app2.emit("live", json!({ "lines": lines, "marks": marks }));
        },
    ));
}

fn start_segment(rec: &mut Recording) -> Result<()> {
    let seg_offset_ms = rec.elapsed_ms();
    rec.last_call_sound_us = wall_us();
    rec.last_mic_sound_us = wall_us();
    rec.session.start_segment(&mut rec.capture)?;
    let files = &rec.session.running().context("the segment did not start")?.files;
    *rec.live_src.lock().unwrap() = LiveSource { mic: Some(files.live_mic.clone()), system: files.live_system.clone(), seg_offset_ms, paused: false };
    Ok(())
}

fn stop_segment(rec: &mut Recording) -> Result<()> {
    rec.live_src.lock().unwrap().paused = true;
    rec.session.stop_segment(&mut rec.capture)
}

/// The panel was closed. While a bundle is being made, the app waits for it and the panel says so.
/// Like `leave`, never call this on the main thread.
pub fn panel_closed(app: &AppHandle) {
    let shared = core(app);
    let mut c = shared.lock().unwrap_or_else(|e| e.into_inner());
    let wait = c.is_making();
    c.closing = wait;
    drop(c);
    if !wait {
        return leave(app);
    }
    emit_state(app);
    // Closing also works from the taskbar.
    show_panel(app);
}

/// Leave when the panel was closed while a bundle was being made and none is now.
fn leave_if_closed(app: &AppHandle) {
    let shared = core(app);
    let c = shared.lock().unwrap();
    let done = c.closing && !c.is_making();
    drop(c);
    if done {
        leave(app);
    }
}

/// Run an import. The app does not close meanwhile, and when the import fails it stays open to say why.
pub fn importing<T>(app: &AppHandle, import: impl FnOnce() -> Result<T>) -> Result<T> {
    let shared = core(app);
    shared.lock().unwrap().imports += 1;
    let made = import();
    let mut c = shared.lock().unwrap();
    c.imports -= 1;
    c.closing &= made.is_ok();
    drop(c);
    emit_state(app);
    leave_if_closed(app);
    made
}

/// How long the app may take to leave before it just ends, which ends the capture too.
const LEAVE_WITHIN: Duration = Duration::from_secs(12);

/// Stop the capture, keep it for `showtell process`, and exit. A bundle that is being made is given up. This waits for the core lock, and
/// who holds that may be waiting for the main thread, so never call it there.
pub fn leave(app: &AppHandle) {
    std::thread::spawn(|| {
        std::thread::sleep(LEAVE_WITHIN);
        end_now(1);
    });
    let shared = core(app);
    let mut c = shared.lock().unwrap_or_else(|e| e.into_inner());
    let kept = c.last_session_dir.take().filter(|_| c.phase == Phase::Processing);
    c.phase = Phase::Idle;
    if let Some(mut rec) = c.rec.take() {
        if let Err(e) = stop_segment(&mut rec) {
            say(&format!("showtell: stopping the capture failed: {e:#}"));
        }
        say(&format!("showtell: recording stopped. Make its bundle with: showtell process {}", rec.session.work_dir.display()));
    }
    making::give_up();
    if let Some(dir) = kept {
        say(&format!("showtell: closed before the bundle was made. Make it with: showtell process {}", dir.display()));
    }
    if c.imports > 0 {
        say("showtell: closed before an import was done. Import the video again.");
    }
    // The lock is still held, so the thread that made the bundle cannot report that it failed.
    end_now(0);
}

fn pause(c: &mut Core) -> Result<()> {
    let rec = c.rec.as_mut().context("no recording")?;
    stop_segment(rec)
}

fn resume(c: &mut Core) -> Result<()> {
    let rec = c.rec.as_mut().context("no recording")?;
    start_segment(rec)
}

/// Every drawing gets a window of its own.
fn draw_label(rec: &Recording) -> String {
    format!("draw-{}", rec.drawings)
}

/// The still of the screen that an X11 drawing is made on.
fn freeze_path(rec: &Recording) -> PathBuf {
    rec.session.work_dir.join(format!("freeze-{:02}.png", rec.drawings + 1))
}

/// A new window takes about a second to react to the pointer, and strokes made
/// before that are lost. So on X11 the surface for the next drawing is made
/// ahead of time and stays hidden until it is needed.
fn prepare_draw(app: &AppHandle, rec: &Recording) {
    if rec.session.cfg.backend == Backend::X11 {
        if let Err(e) = ensure_draw(app, rec) {
            eprintln!("showtell: the next draw surface could not be made ahead of time: {e:#}");
        }
    }
}

/// X11 freezes the screen and draws on a still grabbed from the recorded source,
/// which is burned into the video. ScreenCaptureKit leaves showtell out of the
/// video, so the draw surface is a transparent window aligned to the recorded
/// display or window. Both canvases are sized in video pixels, so annotations
/// land in video pixels at every resolution and on Retina.
fn ensure_draw(app: &AppHandle, rec: &Recording) -> Result<tauri::WebviewWindow> {
    let label = draw_label(rec);
    if let Some(w) = win(app, &label) {
        return Ok(w);
    }
    let d = &rec.session.cfg;
    // ScreenCaptureKit follows a moved window. X11 records the area the window
    // had when recording started, so the surface goes there.
    let [bx, by, bw, bh] = if d.backend == Backend::ScreenCaptureKit && d.source_kind == SourceKind::Window {
        d.source_id.as_deref().and_then(sources::window_bounds).unwrap_or_else(|| d.logical_bounds())
    } else {
        d.logical_bounds()
    };
    let bw = bw.max(1) as f64;
    let bh = bh.max(1) as f64;
    let url = format!("draw.html?w={}&h={}", d.width, d.height);
    let builder = match d.backend {
        Backend::X11 => {
            let url = format!("{url}&shot={}", urlenc(&freeze_path(rec).to_string_lossy()));
            let full_x_screen = d.source_kind == SourceKind::Display
                && bx == 0
                && by == 0
                && capture::display_size(&d.display) == Some(d.source_size());
            let b = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into())).inner_size(bw, bh).visible(false);
            if full_x_screen {
                b.fullscreen(true)
            } else {
                b
            }
        }
        Backend::ScreenCaptureKit => {
            let b = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()))
                .inner_size(bw, bh)
                .visible_on_all_workspaces(true);
            #[cfg(target_os = "macos")]
            let b = b.transparent(true).shadow(false);
            b
        }
    };
    let w = builder
        .title("showtell draw")
        .position(bx as f64, by as f64)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true)
        .build()?;
    if d.backend == Backend::ScreenCaptureKit {
        float(&w, DRAW_LEVEL);
        let _ = w.set_ignore_cursor_events(false);
    }
    Ok(w)
}

/// Show a window made ahead of time and give it the keyboard. GNOME keeps the
/// keyboard with the app the user last typed in unless the request carries a
/// newer time, and Esc would go there. Tauri sends the time of the last click or
/// key in showtell itself, so this sends the X server's.
#[cfg(target_os = "linux")]
fn show_with_keyboard(w: &tauri::WebviewWindow) -> tauri::Result<()> {
    use gtk::prelude::*;
    let shown = w.clone();
    w.run_on_main_thread(move || {
        let Ok(win) = shown.gtk_window() else { return };
        conceal(&win, true);
        win.show_all();
        let now = win.window().as_ref().and_then(x11_now).map_or(0, |(_, now)| now);
        win.present_with_time(now);
    })?;
    // A page that cannot say that it is ready must not hold the keyboard unseen.
    let shown = w.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        reveal_draw(&shown);
    });
    Ok(())
}

/// Cut the window down to one pixel of the screen, or give it all of itself back. A window that was
/// just shown is white and then black until its page is painted, and that would be in the video.
#[cfg(target_os = "linux")]
fn conceal(win: &gtk::ApplicationWindow, on: bool) {
    use gtk::cairo::{RectangleInt, Region};
    use gtk::prelude::*;
    let pixel = on.then(|| Region::create_rectangle(&RectangleInt::new(0, 0, 1, 1)));
    win.shape_combine_region(pixel.as_ref());
}

/// The page shows the still of the screen, so its window can be seen.
#[cfg(target_os = "linux")]
pub fn reveal_draw(w: &tauri::WebviewWindow) {
    let shown = w.clone();
    let _ = w.run_on_main_thread(move || {
        if let Ok(win) = shown.gtk_window() {
            conceal(&win, false);
        }
    });
}

#[cfg(not(target_os = "linux"))]
pub fn reveal_draw(_: &tauri::WebviewWindow) {}

#[cfg(not(target_os = "linux"))]
fn show_with_keyboard(w: &tauri::WebviewWindow) -> tauri::Result<()> {
    w.show()?;
    w.set_focus()
}

fn open_draw(app: &AppHandle, c: &mut Core) -> Result<()> {
    let rec = c.rec.as_ref().context("no recording")?;
    let w = ensure_draw(app, rec)?;
    let d = &rec.session.cfg;
    if d.backend == Backend::X11 {
        let (sw, sh) = d.source_size();
        let [bx, by, ..] = d.logical_bounds();
        let inp = format!("{}+{},{}", d.display, bx.max(0), by.max(0));
        showtell_media::ffmpeg::run(&[
            "-f", "x11grab", "-video_size", &format!("{sw}x{sh}"), "-i", &inp,
            "-frames:v", "1", "-update", "1", &freeze_path(rec).to_string_lossy(),
        ])?;
        show_with_keyboard(&w)?;
    } else {
        let _ = w.set_focus();
    }
    if let Some(cap) = win(app, "capsule") {
        let _ = cap.set_always_on_top(true);
    }
    Ok(())
}

fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Freeze-and-mark: leaving draw mode clears the marks, and `t_cleared` records it.
fn close_draw(app: &AppHandle, c: &mut Core) {
    close_draw_windows(app);
    if let Some(rec) = c.rec.as_mut() {
        rec.drawings += 1;
        let now = wall_us();
        for a in rec.session.annotations.iter_mut() {
            if let WallAnnotation::Drawn { cleared_us, .. } = a {
                cleared_us.get_or_insert(now);
            }
        }
        rec.undo.clear();
        let _ = rec.session.save();
    }
}

pub fn draw_commit(app: &AppHandle, mut ann: Value) -> Result<()> {
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    let rec = c.rec.as_mut().context("not recording")?;
    let end = wall_us();
    let dur = ann.get("duration_ms").and_then(|v| v.as_u64()).unwrap_or(0);
    let id = rec.session.next_annotation_id("a");
    if let Some(o) = ann.as_object_mut() {
        if let Some(b) = o.get("bbox").and_then(|b| b.as_array()).cloned() {
            o.insert("bbox".into(), Value::Array(b.into_iter().map(|v| json!(v.as_f64().unwrap_or(0.0).round() as i64)).collect()));
        }
    }
    rec.session.annotations.push(WallAnnotation::Drawn { id: id.clone(), ann, start_us: end.saturating_sub(dur * 1000), end_us: end, cleared_us: None });
    rec.undo.push(UndoStep::Commit(id));
    rec.session.save()
}

pub fn draw_undo(app: &AppHandle) -> Result<()> {
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    let rec = c.rec.as_mut().context("not recording")?;
    match rec.undo.pop() {
        Some(UndoStep::Commit(id)) => rec.session.annotations.retain(|a| !matches!(a, WallAnnotation::Drawn { id: i, .. } if *i == id)),
        Some(UndoStep::Clear(ids)) => {
            for a in rec.session.annotations.iter_mut() {
                if let WallAnnotation::Drawn { id, cleared_us, .. } = a {
                    if ids.contains(id) {
                        *cleared_us = None;
                    }
                }
            }
        }
        None => {}
    }
    rec.session.save()
}

pub fn draw_clear(app: &AppHandle) -> Result<()> {
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    let rec = c.rec.as_mut().context("not recording")?;
    let now = wall_us();
    let mut ids = vec![];
    for a in rec.session.annotations.iter_mut() {
        if let WallAnnotation::Drawn { id, cleared_us: cl @ None, .. } = a {
            *cl = Some(now);
            ids.push(id.clone());
        }
    }
    rec.undo.push(UndoStep::Clear(ids));
    rec.session.save()
}

pub fn mark(app: &AppHandle, at: Option<[i32; 2]>) -> bool {
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    if !is_capturing(c.phase) {
        return false;
    }
    let Some(rec) = c.rec.as_mut() else { return false };
    let id = rec.session.next_annotation_id("m");
    rec.session.annotations.push(WallAnnotation::Mark { id, wall_us: wall_us(), at, label: None });
    let _ = rec.session.save();
    drop(c);
    toast(app, "Marked this moment", "key frame added");
    true
}

pub fn toggle_overlay(app: &AppHandle) {
    let shared = core(app);
    let mut c = shared.lock().unwrap();
    if !is_capturing(c.phase) { return; }
    if let Some(rec) = c.rec.as_mut() {
        if rec.live.is_none() { start_live(app, rec); }
    }
    let Some(mon) = c.rec.as_ref().map(|r| r.monitor) else { return };
    c.overlay_visible = !c.overlay_visible;
    let layout = c.settings.overlay_layout.clone();
    let visible = c.overlay_visible;
    drop(c);
    if visible {
        ensure_overlay(app, &layout, mon);
        if let Some(w) = win(app, "overlay") {
            show_floating(&w);
        }
    } else if let Some(w) = win(app, "overlay") {
        let _ = w.hide();
    }
    emit_state(app);
}

fn stop_and_process(app: &AppHandle, c: &mut Core) -> Result<()> {
    let mut rec = c.rec.take().context("no recording")?;
    let ended = rec.capture.ended();
    let stopped = if rec.session.running().is_some() { stop_segment(&mut rec) } else { Ok(()) };
    // Every step is written down before processing reads them.
    drop(rec.watch.take());
    if let Some(live) = rec.live.take() {
        let path = rec.session.work_dir.join("live-latency.json");
        live.stop(move |lat| {
            let mut sorted = lat.clone();
            sorted.sort();
            let q = |f: f32| sorted.get(((sorted.len() as f32 - 1.0) * f) as usize).copied();
            let v = json!({ "words": lat.len(), "median_ms": q(0.5), "p90_ms": q(0.9), "max_ms": sorted.last(), "all_ms": lat });
            let _ = std::fs::write(path, serde_json::to_vec_pretty(&v).unwrap_or_default());
        });
    }
    if let Some(why) = ended {
        if let Err(e) = pipeline::measure_timeline(&rec.session) {
            eprintln!("showtell: the capture in {} is empty: {e:#}", rec.session.work_dir.display());
            bail!("It ended by itself before anything was recorded. {why}");
        }
        c.notice = Some(format!("The screen capture ended by itself, so the recording stopped there. The bundle has what was recorded until then. {why}"));
        c.last_session_dir = Some(rec.session.work_dir.clone());
    } else {
        c.last_session_dir = Some(rec.session.work_dir.clone());
        stopped?;
    }
    rec.session.save()?;
    close(app, "capsule");
    close(app, "overlay");
    close_draw_windows(app);
    show_panel(app);
    c.active_source_name = None;
    c.source_fallback = None;
    spawn_processing(app, c, rec.session);
    Ok(())
}

fn retry(app: &AppHandle, c: &mut Core) -> Result<()> {
    let dir = c.last_session_dir.clone().context("nothing to retry")?;
    let session = RecordingSession::load(&dir)?;
    c.error = None;
    spawn_processing(app, c, session);
    Ok(())
}

fn spawn_processing(app: &AppHandle, c: &mut Core, session: RecordingSession) {
    let progress = pipeline::Progress::new(&session.title);
    c.processing = Some(progress);
    let app = app.clone();
    std::thread::spawn(move || {
        let app2 = app.clone();
        let res = pipeline::process(&|| engine(&app), &session, &library_dir(), move |p| {
            core(&app2).lock().unwrap().processing = Some(p.clone());
            emit_state(&app2);
        });
        let shared = core(&app);
        let mut c = shared.lock().unwrap();
        match res {
            Ok(dir) => {
                c.review_path = Some(dir);
                drop(c);
                dispatch(&app, Input::Processed);
                let _ = app.emit("library", ());
                leave_if_closed(&app);
            }
            Err(f) => {
                c.error = Some(ErrorInfo { step: f.step, message: format!("{:#}", f.error) });
                c.closing = false;
                drop(c);
                dispatch(&app, Input::Failed);
            }
        }
    });
}

pub fn open_bundle(app: &AppHandle, path: PathBuf) -> bool {
    {
        let shared = core(app);
        let mut c = shared.lock().unwrap();
        if next(c.phase, Input::Open).is_none() {
            return false;
        }
        c.review_path = Some(path);
    }
    dispatch(app, Input::Open)
}

/// Where the windows that float over the recorded screen are, in physical pixels. Asking waits for
/// the main thread, so call it without holding the core lock.
fn floating_areas(app: &AppHandle) -> Vec<[i32; 4]> {
    let area = |w: tauri::WebviewWindow| {
        if !w.is_visible().unwrap_or(false) {
            return None;
        }
        let (at, size) = (w.inner_position().ok()?, w.inner_size().ok()?);
        Some([at.x, at.y, size.width as i32, size.height as i32])
    };
    ["capsule", "overlay"].into_iter().filter_map(|label| win(app, label)).chain(draw_windows(app)).filter_map(area).collect()
}

/// Quieter than this, a mic is taken to give nothing: muted, unplugged or the wrong input. A live mic in a quiet
/// room stays above it.
const MIC_SOUND_DB: f32 = -70.0;

/// Meters, the "No call audio" and "No mic audio" watches, where showtell's own windows are in the video, and
/// whether the capture still runs, four times a second.
pub fn spawn_ticker(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        let shared = core(&app);
        let in_video = {
            let c = shared.lock().unwrap();
            is_capturing(c.phase) && c.rec.as_ref().is_some_and(|r| r.session.cfg.backend.overlay() == Overlay::Burned)
        };
        let own_windows = if in_video { floating_areas(&app) } else { vec![] };
        let mut c = shared.lock().unwrap();
        if !is_capturing(c.phase) {
            continue;
        }
        let meeting_like = c.rec.as_ref().map(|r| r.session.cfg.system.is_some()).unwrap_or(false);
        let sound = |p: Option<&PathBuf>| p.map_or(-120.0, |p| rms_db(&tail_raw(p, 150)));
        let level = |db: f32| ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let Some(rec) = c.rec.as_mut() else { continue };
        if rec.capture.ended().is_some() {
            drop(c);
            dispatch(&app, Input::Stop);
            continue;
        }
        let now = wall_us();
        rec.session.saw_own_windows(&own_windows, std::mem::replace(&mut rec.last_look_us, now), now);
        let (mic_db, sys) = match rec.session.running() {
            Some(s) => (sound(Some(&s.files.live_mic)), level(sound(s.files.live_system.as_ref()))),
            None => (-120.0, 0.0),
        };
        if sys > 0.12 {
            rec.last_call_sound_us = now;
        }
        if mic_db > MIC_SOUND_DB {
            rec.last_mic_sound_us = now;
        }
        let silent_for = now.saturating_sub(rec.last_call_sound_us);
        let paused = rec.session.running().is_none();
        let quiet_mic = now.saturating_sub(rec.last_mic_sound_us) > 10_000_000;
        let no_mic = rec.session.running().and_then(|s| s.files.mic_missing.clone()).or_else(|| {
            quiet_mic.then(|| "Nothing has come from the mic for 10 s. Check that it is on and not muted.".to_owned())
        });
        c.levels = Levels { mic: level(mic_db), system: sys };
        c.no_call_audio = meeting_like && !paused && silent_for > 10_000_000;
        c.no_mic_audio = no_mic.filter(|_| !paused);
        drop(c);
        emit_state(&app);
    });
}
