use crate::actions::{self, core, dispatch, emit_state};
use crate::state::{AppState, Settings};
use showtell_core::library::{QueryError, Recording};
use showtell_core::{align, attach, bundle, import, Annotation, Import, SourceKind};
use showtell_media::capture::{CaptureConfig, Probe, Resolution};
use showtell_media::pipeline::library_dir;
use showtell_media::recorder::{Input, Phase};
use showtell_media::sources::{self, DiscoveredSources};

use serde::Serialize;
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
#[derive(Serialize)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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

/// A still of `area`, the `[x, y, width, height]` of a discovered display or
/// window, at most `max_edge` pixels on its long edge. `known` is the tag of the
/// still the panel shows, whose image is not sent again. Only while the panel
/// shows the setup screen, so a recording or a hidden panel grabs nothing.
#[tauri::command(async)]
pub fn preview_source(app: AppHandle, area: [i32; 4], max_edge: u32, known: Option<String>) -> Result<SourceStill, PreviewError> {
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
    grab_still(area, max_edge.clamp(64, 1600), known)
}

#[cfg(target_os = "linux")]
fn grab_still(area: [i32; 4], max_edge: u32, known: Option<String>) -> Result<SourceStill, PreviewError> {
    use showtell_media::preview;
    if std::env::var_os("DISPLAY").is_none() {
        return Err(PreviewError::Unsupported("Live preview needs an X11 display.".into()));
    }
    let still = preview::grab_x11(area, max_edge).map_err(|err| match err.downcast_ref::<preview::Unsupported>() {
        Some(why) => PreviewError::Unsupported(why.to_string()),
        None => PreviewError::Failed(format!("{err:#}")),
    })?;
    let (width, height, taken_ms, tag) = (still.width, still.height, still.taken_ms, format!("{:016x}", still.tag));
    let image = match known {
        Some(known) if known == tag => None,
        _ => Some(jpeg_url(still).map_err(|err| PreviewError::Failed(format!("the still could not be encoded: {err}")))?),
    };
    Ok(SourceStill { image, tag, width, height, taken_ms })
}

/// The still as a JPEG data URL, encoded by the image library GTK already loads.
#[cfg(target_os = "linux")]
fn jpeg_url(still: showtell_media::preview::Still) -> Result<String, gdk_pixbuf::glib::Error> {
    use base64::Engine;
    let (width, height) = (still.width as i32, still.height as i32);
    let pixels = gdk_pixbuf::Pixbuf::from_mut_slice(still.rgb, gdk_pixbuf::Colorspace::Rgb, false, 8, width, height, width * 3);
    let jpeg = pixels.save_to_bufferv("jpeg", &[("quality", "80")])?;
    Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg)))
}

#[cfg(not(target_os = "linux"))]
fn grab_still(_: [i32; 4], _: u32, _: Option<String>) -> Result<SourceStill, PreviewError> {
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
    let cfg = probe.as_ref().ok().and_then(|p| CaptureConfig::from_probe(p, &settings.source, true, settings.resolution, false).ok()).map(|(c, _)| c);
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
    let keys = |k: &str| if cfg!(target_os = "macos") { json!(["⌃", "⌥", "⇧", k]) } else { json!(["Ctrl", "Alt", "Shift", k]) };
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
        "mic": { "device": cfg.as_ref().map(|c| c.mic_label.clone()).unwrap_or_default() },
        "system": { "device": cfg.as_ref().and_then(|c| c.system.clone()).unwrap_or_default() },
        "transcriber": { "engine": showtell_media::transcribe::ENGINE, "model": showtell_media::transcribe::MODEL_ID, "backend": if cfg!(target_os = "macos") { "metal" } else { "cpu" } },
        "permissions": permissions(&probe),
        "library_dir": library_dir(),
        "free_gb": free_gb,
        "settings": settings,
        "shortcuts": [
            { "action": "toggle", "keys": keys("Space"), "label": "start/stop" },
            { "action": "draw", "keys": keys("D"), "label": "draw" },
            { "action": "pause", "keys": keys("P"), "label": "pause" },
            { "action": "mark", "keys": keys("M"), "label": "mark" },
            { "action": "overlay", "keys": keys("T"), "label": "transcript" },
            { "action": "panel", "keys": keys("A"), "label": "panel" }
        ],
        "shortcut_errors": crate::hotkeys::errors(),
    })
}

#[tauri::command]
pub fn set_settings(app: AppHandle, settings: Settings) {
    settings.save();
    core(&app).lock().unwrap().settings = settings;
    emit_state(&app);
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

#[tauri::command(async)]
pub fn load_bundle(path: String) -> R<Value> {
    let (m, t) = bundle::read_bundle(Path::new(&path)).map_err(e)?;
    Ok(json!({ "path": path, "manifest": m, "transcript": t }))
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
    dispatch(&app, Input::Cancel)
}
#[tauri::command]
pub fn mark(app: AppHandle, at: Option<[i32; 2]>) -> bool {
    actions::mark(&app, at)
}
#[tauri::command]
pub fn go_idle(app: AppHandle) -> bool {
    dispatch(&app, Input::GoIdle)
}
#[tauri::command]
pub fn retry(app: AppHandle) -> bool {
    dispatch(&app, Input::Retry)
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

pub fn agent_prompt(bundle: &str, target: &str, task: &str) -> String {
    let prompt = format!(
        "Read {bundle}/README.md first. It turns a screen recording into text and images:\nwhat was said and by whom, what was drawn and marked, and key frames.\nTimes are ms into video.mp4. Coordinates are pixels in the frame images.\n\n{task}"
    );
    let quoted = || prompt.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`");
    match target {
        "claude" => format!("claude \"{}\"", quoted()),
        "codex" => format!("codex \"{}\"", quoted()),
        _ => prompt,
    }
}

#[tauri::command]
pub fn copy_for_agent(app: AppHandle, path: String, target: String, task: String) -> R<String> {
    let task = if task.trim().is_empty() { "Fix the issues marked in the recording.".to_string() } else { task };
    let text = agent_prompt(&path, &target, &task);
    set_clipboard(&text)?;
    let name = match target.as_str() {
        "claude" => "Claude Code",
        "codex" => "Codex",
        _ => "Cursor",
    };
    let _ = (&app, name);
    Ok(text)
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
