use crate::actions::{self, core, dispatch, emit_state};
use crate::hotkeys;
use crate::shortcuts::{Entry, Refusal, Shortcuts};
use crate::state::{AppState, Settings};
use showtell_core::library::{QueryError, Recording};
use showtell_core::{align, attach, bundle, import, Annotation, Import, SourceKind};
use showtell_media::capture::{CaptureConfig, Probe, Resolution};
use showtell_media::models::{Models, NewModel};
use showtell_media::pipeline::{self, library_dir};
use showtell_media::session::RecordingSession;
use showtell_media::recorder::{Input, Phase};
use showtell_media::sources::{self, DiscoveredSources};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{AppHandle, Emitter, Manager};

type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    format!("{err:#}")
}

fn repo_path(p: &str) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() || path.exists() {
        return path;
    }
    std::env::var_os("SHOWTELL_REPO").map(|r| PathBuf::from(r).join(p)).unwrap_or(path)
}

/// `{ displays, windows, notes }` for the panel's source picker.
fn sources_json(found: Result<&DiscoveredSources, &anyhow::Error>) -> Value {
    match found {
        Ok(f) => json!({ "displays": f.displays, "windows": f.windows, "notes": f.notes }),
        Err(err) => json!({ "displays": [], "windows": [], "notes": [format!("Sources cannot be listed: {err:#}")] }),
    }
}

#[tauri::command]
pub fn get_state(app: AppHandle) -> AppState {
    core(&app).lock().unwrap().snapshot()
}

/// Discovery spawns processes, so these run off the main thread.
#[tauri::command(async)]
pub fn list_sources() -> Value {
    sources_json(sources::discover().as_ref())
}

/// One still of a source for the setup screen's live preview. The image is a
/// `data:image/jpeg;base64,` URL, so no file is written and nothing new is served.
#[derive(Debug, Serialize)]
pub struct SourceStill {
    /// `None` when the still looks the same as the one the panel already shows.
    image: Option<String>,
    /// Names what the still looks like. The panel sends it back with its next request.
    tag: String,
    width: u32,
    height: u32,
    /// Wall-clock milliseconds when the still was grabbed.
    taken_ms: u64,
}

/// Why there is no still. The panel stops asking after `Unsupported`, waits
/// after `Paused`, and says what went wrong after `Failed`.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub enum PreviewError {
    Unsupported(String),
    Paused(String),
    Failed(String),
}

/// Stills being grabbed right now, across all sources.
static GRABS: AtomicUsize = AtomicUsize::new(0);
const MAX_GRABS: usize = 2;

struct GrabSlot;
impl GrabSlot {
    fn take() -> Option<Self> {
        if GRABS.fetch_add(1, Ordering::SeqCst) < MAX_GRABS {
            return Some(GrabSlot);
        }
        GRABS.fetch_sub(1, Ordering::SeqCst);
        None
    }
}
impl Drop for GrabSlot {
    fn drop(&mut self) {
        GRABS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The display or window a still is of, as discovery listed it. X11 records an
/// area, so Linux ignores this; ScreenCaptureKit names a source by its ID.
#[derive(Debug, Deserialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct StillSource {
    kind: SourceKind,
    id: String,
}

/// A still of `source`, whose `area` is `[x, y, width, height]` as discovery
/// listed it, at most `max_edge` pixels on its long edge. `known` is the tag of the
/// still the panel shows, whose image is not sent again. Only while the panel
/// shows the setup screen, so a recording or a hidden panel grabs nothing.
#[tauri::command(async)]
pub fn preview_source(app: AppHandle, area: [i32; 4], max_edge: u32, known: Option<String>, source: Option<StillSource>) -> Result<SourceStill, PreviewError> {
    if core(&app).lock().unwrap().phase != Phase::Idle {
        return Err(PreviewError::Paused("The preview is off outside the setup screen.".into()));
    }
    let shown = app.get_webview_window("panel").is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false));
    if !shown {
        return Err(PreviewError::Paused("The panel is hidden.".into()));
    }
    let Some(_slot) = GrabSlot::take() else {
        return Err(PreviewError::Paused("Other stills are being grabbed.".into()));
    };
    let still = grab_still(area, max_edge.clamp(64, 1600), source)?;
    still_answer(still, known)
}

/// What the panel gets for `still`: the image only if it differs from the one tagged `known`.
fn still_answer(still: showtell_media::preview::Still, known: Option<String>) -> Result<SourceStill, PreviewError> {
    use base64::Engine;
    let tag = still.tag_text();
    let image = match known {
        Some(known) if known == tag => None,
        _ => {
            let jpeg = still.jpeg().map_err(|err| PreviewError::Failed(format!("the still could not be encoded: {err:#}")))?;
            Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg)))
        }
    };
    Ok(SourceStill { image, tag, width: still.width, height: still.height, taken_ms: still.taken_ms })
}

#[cfg(target_os = "linux")]
fn grab_still(area: [i32; 4], max_edge: u32, _: Option<StillSource>) -> Result<showtell_media::preview::Still, PreviewError> {
    use showtell_media::preview;
    if std::env::var_os("DISPLAY").is_none() {
        return Err(PreviewError::Unsupported("Live preview needs an X11 display.".into()));
    }
    preview::grab_x11(area, max_edge).map_err(|err| match err.downcast_ref::<preview::Unsupported>() {
        Some(why) => PreviewError::Unsupported(why.to_string()),
        None => PreviewError::Failed(format!("{err:#}")),
    })
}

/// ScreenCaptureKit shrinks the display or window itself, in the `showtell-sck` helper that recording uses.
/// Without Screen Recording access the helper says so, and the panel shows how to turn it on.
#[cfg(target_os = "macos")]
fn grab_still(area: [i32; 4], max_edge: u32, source: Option<StillSource>) -> Result<showtell_media::preview::Still, PreviewError> {
    use showtell_media::preview::sck;
    let Some(StillSource { kind, id }) = source else {
        return Err(PreviewError::Failed("The preview was not told which display or window to show.".into()));
    };
    let target = sck::Target::parse(kind, &id).map_err(|err| PreviewError::Failed(format!("{err:#}")))?;
    sck::grab(target, area, max_edge).map_err(|err| PreviewError::Failed(format!("{err:#}")))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn grab_still(_: [i32; 4], _: u32, _: Option<StillSource>) -> Result<showtell_media::preview::Still, PreviewError> {
    Err(PreviewError::Unsupported("Live preview is not available on this system yet.".into()))
}

fn resolutions_for(sw: u32, sh: u32) -> Vec<Value> {
    Resolution::ALL
        .into_iter()
        .map(|r| {
            let (w, h) = if sw == 0 || sh == 0 { (0, 0) } else { r.video_size(sw, sh) };
            json!({ "id": r, "width": w, "height": h })
        })
        .collect()
}

#[tauri::command(async)]
pub fn get_setup(app: AppHandle) -> Value {
    let settings = core(&app).lock().unwrap().settings.clone();
    let probe = Probe::take();
    let env_display = std::env::var("SHOWTELL_DISPLAY").ok();
    let resolved = probe.as_ref().ok().and_then(|p| sources::resolve_source(&p.sources, &settings.source, env_display.as_deref()).ok());
    let mut cfg = probe.as_ref().ok().and_then(|p| CaptureConfig::from_probe(p, &settings.source, true, settings.resolution, false).ok()).map(|(c, _)| c);
    let mics = probe.as_ref().map(|p| p.mics.clone()).unwrap_or_default();
    let default_mic = cfg.as_ref().map(|c| c.mic_label.clone());
    let mic_fallback = cfg.as_mut().and_then(|c| c.choose_mic(settings.mic.as_ref(), &mics));
    let (kind, id, name, w, h, (sw, sh), fallback) = match &resolved {
        Some(res) => {
            let (pw, ph) = res.target.pixel_size();
            let (vw, vh) = settings.resolution.video_size(pw, ph);
            (res.target.kind(), Some(res.target.id().to_string()), res.target.name(), vw, vh, (pw, ph), res.fallback_reason.clone())
        }
        None => (SourceKind::Display, None, "No display".into(), 0, 0, (0, 0), None),
    };
    let resolutions = resolutions_for(sw, sh);
    let free_gb = Command::new("df")
        .arg("-Pk")
        .arg(library_dir().parent().unwrap_or(Path::new("/")))
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().nth(1).and_then(|l| l.split_whitespace().nth(3)?.parse::<u64>().ok()))
        .map(|kb| kb / 1_048_576)
        .unwrap_or(0);
    json!({
        "display": {
            "kind": kind,
            "id": id,
            "name": name, "width": w, "height": h, "fps": 30,
            "source": { "width": sw, "height": sh },
            "resolutions": resolutions,
        },
        "sources": sources_json(probe.as_ref().map(|p| &p.sources)),
        "source_fallback": fallback,
        "mic": { "device": cfg.as_ref().map(|c| c.mic_label.clone()).unwrap_or_default(), "default": default_mic, "devices": mics, "fallback": mic_fallback },
        "system": { "device": cfg.as_ref().and_then(|c| c.system.clone()).unwrap_or_default() },
        "transcriber": { "engine": showtell_media::transcribe::ENGINE, "model": models_json()["transcribes_with"], "backend": if cfg!(target_os = "macos") { "metal" } else { "cpu" } },
        "models": models_json(),
        "permissions": permissions(&probe),
        "library_dir": library_dir(),
        "free_gb": free_gb,
        "settings": settings,
        "shortcuts": hotkeys::entries(&app),
        "shortcut_errors": hotkeys::errors(),
    })
}

/// `{ selected, transcribes_with, override, models }` for the panel's model list. `transcribes_with` is the id that goes
/// into `transcript.json`: the selected one, or what `SHOWTELL_MODEL` names.
fn models_json() -> Value {
    let models = Models::system();
    let transcribes_with = models.resolve().map(|r| r.id).unwrap_or_else(|_| models.selected_id());
    json!({ "selected": models.selected_id(), "transcribes_with": transcribes_with, "override": models.override_path(), "models": models.list() })
}

#[tauri::command(async)]
pub fn list_models() -> Value {
    models_json()
}

/// Choose the model. It loads once in the background, downloading first when it must, so a model that cannot
/// transcribe is refused now and not at the next recording. The panel shows "loading transcriber" meanwhile. Unused,
/// it leaves memory again after the idle time.
#[tauri::command(async)]
pub fn set_model(app: AppHandle, id: String) -> R<Value> {
    Models::system().select(&id).map_err(e)?;
    emit_state(&app);
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Err(err) = actions::engine(&handle) {
            actions::toast(&handle, "Model not ready", &format!("{err:#}"));
        }
        emit_state(&handle);
    });
    Ok(models_json())
}

#[tauri::command(async)]
pub fn add_model(model: NewModel) -> R<Value> {
    Models::system().add(model).map_err(e)?;
    Ok(models_json())
}

#[tauri::command(async)]
pub fn remove_model(app: AppHandle, id: String) -> R<Value> {
    let models = Models::system();
    let was_chosen = models.selected_id() == id;
    models.remove(&id).map_err(e)?;
    if was_chosen {
        // The choice fell back to the default.
        return set_model(app, models.selected_id());
    }
    Ok(models_json())
}

#[tauri::command]
pub fn set_settings(app: AppHandle, mut settings: Settings) {
    {
        let shared = core(&app);
        let mut c = shared.lock().unwrap();
        // Only set_shortcuts changes these, because it also registers them.
        settings.shortcuts = c.settings.shortcuts.clone();
        settings.save();
        c.settings = settings;
    }
    emit_state(&app);
}

#[tauri::command]
pub fn get_shortcuts(app: AppHandle) -> Vec<Entry> {
    hotkeys::entries(&app)
}

/// Registers and saves the shortcuts, or explains which one to fix and changes nothing.
#[tauri::command]
pub fn set_shortcuts(app: AppHandle, shortcuts: Shortcuts) -> Result<(), Refusal> {
    let shortcuts = hotkeys::change(&app, &shortcuts)?;
    {
        let shared = core(&app);
        let mut c = shared.lock().unwrap();
        c.settings.shortcuts = shortcuts;
        c.settings.save();
    }
    let _ = app.emit("shortcuts", hotkeys::entries(&app));
    Ok(())
}

/// The panel holds the shortcuts while it records a new combination, which may be one in use.
#[tauri::command]
pub fn hold_shortcuts(app: AppHandle, held: bool) {
    if held {
        hotkeys::release(&app);
    } else {
        hotkeys::register(&app);
    }
}

#[tauri::command(async)]
pub fn list_library() -> Vec<Value> {
    library_rows(&library_dir())
}

/// The finished recordings, newest first. One that reaches outside its folder is left out, as the
/// CLI does.
fn library_rows(library: &Path) -> Vec<Value> {
    let mut items: Vec<Value> = std::fs::read_dir(library)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.path().extension().is_some_and(|x| x == "showtell"))
        .filter_map(|d| {
            let path = d.path();
            let m = match Recording::load(&path) {
                Ok(rec) => rec.manifest,
                // Still being made.
                Err(QueryError::NotFound(_)) => return None,
                Err(why) => {
                    eprintln!("showtell: left out of the library: {why}");
                    return None;
                }
            };
            let thumb = m.frames.first().map(|f| path.join(&f.file));
            Some(json!({
                "path": path, "title": m.title, "mode": m.mode, "duration_ms": m.duration_ms,
                "created_at": m.created_at, "thumb": thumb,
            }))
        })
        .collect();
    items.sort_by(|a, b| b["created_at"].as_str().cmp(&a["created_at"].as_str()));
    items
}

#[tauri::command]
pub fn open_bundle(app: AppHandle, path: String) -> R<()> {
    actions::open_bundle(&app, PathBuf::from(path));
    Ok(())
}

/// A recording, what it lacks and why, and whether the capture it was made from is still there to process again.
#[tauri::command(async)]
pub fn load_bundle(path: String) -> R<Value> {
    let (m, t) = bundle::read_bundle(Path::new(&path)).map_err(e)?;
    let kept = kept_capture(&m.id).is_some();
    Ok(json!({ "path": path, "manifest": m, "transcript": t, "gaps": showtell_core::readme::gaps(&m), "kept": kept }))
}

/// The work folder of the recording `id`, while it still holds the capture.
fn kept_capture(id: &str) -> Option<PathBuf> {
    let dir = pipeline::work_dir(id);
    RecordingSession::load(&dir).ok().filter(|s| s.id == id).map(|_| dir)
}

#[tauri::command]
pub fn start_recording(app: AppHandle) -> bool {
    dispatch(&app, Input::Start)
}
#[tauri::command]
pub fn stop_recording(app: AppHandle) -> bool {
    dispatch(&app, Input::Stop)
}
#[tauri::command]
pub fn toggle_pause(app: AppHandle) -> bool {
    dispatch(&app, Input::TogglePause)
}
#[tauri::command]
pub fn toggle_draw(app: AppHandle) -> bool {
    dispatch(&app, Input::ToggleDraw)
}
#[tauri::command]
pub fn toggle_overlay(app: AppHandle) {
    actions::toggle_overlay(&app)
}
#[tauri::command]
pub fn cancel_countdown(app: AppHandle) -> bool {
    actions::cancel(&app)
}
#[tauri::command]
pub fn mark(app: AppHandle, at: Option<[i32; 2]>) -> bool {
    actions::mark(&app, at)
}
#[tauri::command]
pub fn go_idle(app: AppHandle) -> bool {
    dispatch(&app, Input::GoIdle)
}
/// Process the saved capture again: the one that failed, or the one of the recording at `path`, as when its
/// transcription failed.
#[tauri::command]
pub fn retry(app: AppHandle, path: Option<String>) -> R<bool> {
    if let Some(path) = path {
        let (m, _) = bundle::read_bundle(Path::new(&path)).map_err(e)?;
        let dir = kept_capture(&m.id).ok_or("The capture of this recording is gone, so it cannot be processed again.")?;
        core(&app).lock().unwrap().last_session_dir = Some(dir);
    }
    Ok(dispatch(&app, Input::Retry))
}
#[tauri::command]
pub fn draw_ready(window: tauri::WebviewWindow) {
    actions::reveal_draw(&window);
}

#[tauri::command]
pub fn draw_commit(app: AppHandle, ann: Value) -> R<()> {
    actions::draw_commit(&app, ann).map_err(e)
}
#[tauri::command]
pub fn draw_undo(app: AppHandle) -> R<()> {
    actions::draw_undo(&app).map_err(e)
}
#[tauri::command]
pub fn draw_clear(app: AppHandle) -> R<()> {
    actions::draw_clear(&app).map_err(e)
}

/// What the panel's first-run card needs on macOS, from the helper run that
/// also listed the sources. `null` elsewhere.
#[cfg(target_os = "macos")]
fn permissions(probe: &anyhow::Result<Probe>) -> Value {
    let ffmpeg = Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    match probe {
        Ok(p) => json!({ "screen": p.info.screen, "mic": p.info.mic, "ffmpeg": ffmpeg }),
        Err(err) => json!({ "screen": false, "mic": "unknown", "ffmpeg": ffmpeg, "error": err.to_string() }),
    }
}

#[cfg(not(target_os = "macos"))]
fn permissions(_: &anyhow::Result<Probe>) -> Value {
    Value::Null
}

#[tauri::command]
pub fn request_permissions() -> R<Value> {
    showtell_media::capture::sck::request().map_err(e)?;
    Ok(permissions(&Probe::take()))
}

#[tauri::command]
pub fn open_privacy(pane: String) -> R<()> {
    #[cfg(target_os = "macos")]
    crate::macos::open_privacy(&pane).map_err(e)?;
    let _ = pane;
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn set_clipboard(text: &str) -> R<()> {
    let mut child = Command::new("pbcopy").stdin(Stdio::piped()).spawn().map_err(|err| format!("pbcopy: {err}"))?;
    child.stdin.take().unwrap().write_all(text.as_bytes()).map_err(e)?;
    child.wait().map_err(e)?;
    Ok(())
}

/// Both X selections, so `xclip -o` and Ctrl+V both see it.
#[cfg(not(target_os = "macos"))]
pub fn set_clipboard(text: &str) -> R<()> {
    for sel in ["clipboard", "primary"] {
        let mut child = Command::new("xclip")
            .args(["-selection", sel])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("xclip: {err}"))?;
        child.stdin.take().unwrap().write_all(text.as_bytes()).map_err(e)?;
        child.wait().map_err(e)?;
    }
    Ok(())
}

#[tauri::command]
pub fn copy_text(app: AppHandle, text: String) -> R<()> {
    set_clipboard(&text)?;
    let _ = app;
    Ok(())
}

#[tauri::command]
pub fn reveal(path: String) -> R<()> {
    let mut open = if cfg!(target_os = "macos") { Command::new("open") } else { Command::new("xdg-open") };
    open.arg(&path).spawn().map_err(e)?;
    Ok(())
}

#[tauri::command]
pub fn export_captions(path: String) -> R<String> {
    captions_to(&PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads"), Path::new(&path))
}

fn captions_to(folder: &Path, bundle: &Path) -> R<String> {
    Recording::load(bundle).map_err(e)?;
    let name = bundle.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "captions".into());
    std::fs::create_dir_all(folder).map_err(e)?;
    let dest = folder.join(format!("{name}.vtt"));
    std::fs::copy(bundle.join("captions.vtt"), &dest).map_err(e)?;
    Ok(dest.to_string_lossy().into_owned())
}

fn rewrite(path: &Path, f: impl FnOnce(&mut showtell_core::Manifest, &mut showtell_core::Transcript) -> anyhow::Result<()>) -> R<()> {
    let (mut m, mut t) = bundle::read_bundle(path).map_err(e)?;
    f(&mut m, &mut t).map_err(e)?;
    bundle::write_bundle_files(path, &m, &t).map_err(e)
}

#[tauri::command]
pub fn set_title(app: AppHandle, path: String, title: String) -> R<()> {
    rewrite(Path::new(&path), |m, _| {
        m.title = title;
        Ok(())
    })?;
    let _ = app.emit("library", ());
    Ok(())
}

#[tauri::command]
pub fn set_mark_label(path: String, id: String, label: String) -> R<()> {
    rewrite(Path::new(&path), |m, _| {
        for a in m.annotations.iter_mut() {
            if let Annotation::Mark { id: i, label: l, .. } = a {
                if *i == id {
                    *l = (!label.trim().is_empty()).then(|| label.clone());
                }
            }
        }
        Ok(())
    })
}

pub fn attach_file(path: &Path, file: &Path) -> anyhow::Result<align::Alignment> {
    let bytes = std::fs::read(file)?;
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "transcript.txt".into());
    let imported = import::parse_transcript(&bytes, &name)?;
    let (mut m, mut t) = bundle::read_bundle(path)?;
    std::fs::create_dir_all(path.join("imports"))?;
    let rel = format!("imports/{name}");
    std::fs::copy(file, path.join(&rel))?;
    let al = align::align(&imported.cues, &t.words);
    attach::apply_import(&mut t, &imported, &al, &rel);
    m.transcript.granularity = t.granularity;
    m.transcript.language = t.language.clone();
    m.imports.retain(|i| i.file != rel);
    m.imports.push(Import { file: rel, format: imported.format.clone(), offset_ms: al.offset_ms, matched_words: al.matched_words, confidence: al.confidence });
    let video = path.join(&m.video.file);
    let plain = path.join("video.nosubs.mp4");
    let copy = ["-i", &video.to_string_lossy(), "-map", "0:v", "-map", "0:a?", "-c", "copy", &plain.to_string_lossy()];
    showtell_media::ffmpeg::run(&[&showtell_media::ffmpeg::BUNDLE_VIDEO[..], &copy].concat())?;
    showtell_media::pipeline::write_captioned(path, &mut m, &t, &plain)?;
    std::fs::remove_file(plain)?;
    Ok(al)
}

#[tauri::command]
pub fn attach_transcript(app: AppHandle, path: String, file: String) -> R<Value> {
    let al = attach_file(Path::new(&path), &repo_path(&file)).map_err(e)?;
    let _ = app;
    Ok(json!({ "offset_ms": al.offset_ms, "matched_words": al.matched_words, "confidence": al.confidence }))
}

#[tauri::command(async)]
pub fn import_media(app: AppHandle, video: String, transcript: String) -> R<String> {
    let cadence = core(&app).lock().unwrap().settings.screenshot_cadence;
    let import = || showtell_media::importer::import_media(&repo_path(&video), &repo_path(&transcript), &library_dir(), None, cadence);
    let dir = actions::importing(&app, import).map_err(|why| {
        eprintln!("showtell: import failed: {why:#}");
        format!("{why}.")
    })?;
    let _ = app.emit("library", ());
    Ok(dir.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn media_base() -> String {
    crate::media::base()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A library with the fixture bundle `meeting`, next to a private file.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let root = std::env::temp_dir().join(format!("showtell-commands-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles/meeting.showtell"), &root.join("library/meeting.showtell"));
            std::fs::write(root.join("private"), "secret").unwrap();
            Scratch(root)
        }

        fn bundle(&self) -> PathBuf {
            self.0.join("library/meeting.showtell")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
            let at = to.join(entry.file_name());
            if entry.path().is_dir() { copy(&entry.path(), &at) } else { std::fs::copy(entry.path(), at).map(drop).unwrap() }
        }
    }

    fn still(width: u32, height: u32, shade: u8) -> showtell_media::preview::Still {
        let rgb = vec![shade; (width * height * 3) as usize];
        showtell_media::preview::Still { tag: showtell_media::preview::tag_of(width, &rgb), rgb, width, height, taken_ms: 1_700_000_000_000 }
    }

    #[test]
    fn a_new_still_goes_to_the_panel_as_a_jpeg_data_url() {
        use base64::Engine;
        let answer = still_answer(still(64, 48, 90), None).unwrap();
        let url = answer.image.as_deref().unwrap();
        let jpeg = base64::engine::general_purpose::STANDARD.decode(url.strip_prefix("data:image/jpeg;base64,").expect("a JPEG data URL")).unwrap();
        assert_eq!((jpeg[..2].to_vec(), jpeg[jpeg.len() - 2..].to_vec()), (vec![0xff, 0xd8], vec![0xff, 0xd9]));
        assert_eq!((answer.width, answer.height, answer.taken_ms), (64, 48, 1_700_000_000_000));
        assert_eq!(answer.tag, still(64, 48, 90).tag_text());
    }

    #[test]
    fn a_still_the_panel_already_has_is_not_sent_again() {
        let tag = still(64, 48, 90).tag_text();
        let same = still_answer(still(64, 48, 90), Some(tag.clone())).unwrap();
        assert_eq!((same.image, same.tag.as_str(), same.width, same.height), (None, tag.as_str(), 64, 48));
        // A change, or a tag from some other still, sends the image.
        assert!(still_answer(still(64, 48, 91), Some(tag)).unwrap().image.is_some());
        assert!(still_answer(still(64, 48, 90), Some("0000000000000000".into())).unwrap().image.is_some());
    }

    #[test]
    fn a_still_that_cannot_be_encoded_is_a_failure_the_panel_can_show() {
        let mut broken = still(8, 8, 0);
        broken.rgb.truncate(10);
        let err = still_answer(broken, None).unwrap_err();
        assert!(matches!(&err, PreviewError::Failed(why) if why.starts_with("the still could not be encoded")), "{err:?}");
        let sent = serde_json::to_value(&err).unwrap();
        assert_eq!(sent["kind"], "failed");
    }

    #[test]
    fn the_panel_names_the_source_by_kind_and_id() {
        let source = |v: Value| serde_json::from_value::<StillSource>(v);
        let display = source(json!({ "kind": "display", "id": "69733632" })).unwrap();
        assert_eq!((display.kind, display.id.as_str()), (SourceKind::Display, "69733632"));
        assert_eq!(source(json!({ "kind": "window", "id": "4127" })).unwrap().kind, SourceKind::Window);
        assert!(source(json!({ "kind": "window" })).is_err());
        assert!(source(json!({ "kind": "monitor", "id": "1" })).is_err());
    }

    #[test]
    fn a_recording_opens_lists_and_exports() {
        let s = Scratch::new("good");
        let path = s.bundle().to_string_lossy().into_owned();
        let on_disk = |file: &str| serde_json::from_slice::<Value>(&std::fs::read(s.bundle().join(file)).unwrap()).unwrap();
        let opened = load_bundle(path.clone()).unwrap();
        assert_eq!((&opened["path"], &opened["manifest"], &opened["transcript"]), (&json!(path), &on_disk("manifest.json"), &on_disk("transcript.json")));
        let rows = library_rows(&s.0.join("library"));
        assert_eq!(rows.len(), 1);
        assert_eq!((&rows[0]["title"], &rows[0]["mode"]), (&opened["manifest"]["title"], &json!("meeting")));
        assert!(Path::new(rows[0]["thumb"].as_str().unwrap()).is_file());
        let vtt = captions_to(&s.0.join("out"), &s.bundle()).unwrap();
        assert_eq!(std::fs::read(vtt).unwrap(), std::fs::read(s.bundle().join("captions.vtt")).unwrap());
    }

    #[test]
    fn a_bundle_that_reaches_outside_its_folder_is_refused() {
        let frame = |s: &Scratch, file: &str| {
            let at = s.bundle().join("manifest.json");
            let mut m: Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
            m["frames"][0]["file"] = json!(file);
            std::fs::write(at, m.to_string()).unwrap();
        };
        let link = |s: &Scratch, file: &str| {
            let at = s.bundle().join(file);
            let _ = std::fs::remove_file(&at);
            symlink(s.0.join("private"), at).unwrap();
        };
        let check = |name: &str, break_it: &dyn Fn(&Scratch), why: &str| {
            let s = Scratch::new("bad");
            break_it(&s);
            let opened = load_bundle(s.bundle().to_string_lossy().into_owned());
            assert!(opened.as_ref().is_err_and(|e| e.contains(why)), "{name}: opened {:?}", opened.map(|o| o["path"].clone()));
            assert_eq!(library_rows(&s.0.join("library")), [] as [Value; 0], "{name}: listed");
            let vtt = captions_to(&s.0.join("out"), &s.bundle());
            assert!(vtt.as_ref().is_err_and(|e| e.contains(why)), "{name}: exported {vtt:?}");
        };
        for file in ["README.md", "frames/f01.png", "captions.vtt", "extra"] {
            check(file, &|s| link(s, file), "leads out of the recording");
        }
        for file in ["../../private", "/etc/hostname"] {
            check(file, &|s| frame(s, file), "points outside the bundle");
        }
    }
}
