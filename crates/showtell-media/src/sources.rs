//! Automatic discovery of available monitors and application windows on macOS
//! (ScreenCaptureKit via `showtell-sck`) and Linux (X11 via `xrandr`, `xprop`,
//! and `xwininfo`), plus selection resolution and fallback.

use crate::capture::sck;
use showtell_core::{Source, SourceKind};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::process::Command;

pub const MIN_WINDOW_WIDTH: u32 = 120;
pub const MIN_WINDOW_HEIGHT: u32 = 80;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplaySource {
    pub id: String,
    pub name: String,
    pub main: bool,
    pub x: i32,
    pub y: i32,
    /// Size in logical window coordinates (macOS points, Linux X11 pixels).
    pub width: u32,
    pub height: u32,
    /// Size in physical pixels (macOS backing pixels, Linux X11 pixels).
    pub pixel_width: u32,
    pub pixel_height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSource {
    pub id: String,
    pub app: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    /// Size in logical window coordinates (macOS points, Linux X11 pixels).
    pub width: u32,
    pub height: u32,
    /// Size in physical capture pixels (macOS backing pixels, Linux X11 pixels).
    pub pixel_width: u32,
    pub pixel_height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

impl WindowSource {
    pub fn label(&self) -> String {
        let app = self.app.trim();
        let title = self.title.trim();
        if app.is_empty() {
            title.to_string()
        } else if title.is_empty() || title.eq_ignore_ascii_case(app) {
            app.to_string()
        } else {
            format!("{app} — {title}")
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredSources {
    pub displays: Vec<DisplaySource>,
    pub windows: Vec<WindowSource>,
    /// Plain sentences about what discovery could not do, such as a missing tool.
    #[serde(default)]
    pub notes: Vec<String>,
}

impl DiscoveredSources {
    pub fn main_display(&self) -> Option<&DisplaySource> {
        self.displays.iter().find(|d| d.main).or(self.displays.first())
    }

    pub fn find_display(&self, id: &str) -> Option<&DisplaySource> {
        self.displays
            .iter()
            .find(|d| d.id == id)
            .or_else(|| self.displays.iter().find(|d| d.name.eq_ignore_ascii_case(id)))
    }

    pub fn find_window(&self, id: &str) -> Option<&WindowSource> {
        if let Some(w) = self.windows.iter().find(|w| w.id == id) {
            return Some(w);
        }
        let target_num = normalize_window_id(id)?;
        self.windows.iter().find(|w| normalize_window_id(&w.id) == Some(target_num))
    }

    /// The window saved or recorded as `id` of `app` with `title`, among the open ones. Window ids are reused
    /// after an app or the machine restarts, so the id is that window only while the app is the same. When the
    /// id is gone, the one window of the app (any case) with the same title is it. A title that changed, or
    /// two windows of the app with the title, are not guessed between. Without an app only the id matches.
    pub fn find_window_again(&self, id: &str, app: Option<&str>, title: Option<&str>) -> WindowNow<'_> {
        let app = app.map(str::trim).filter(|a| !a.is_empty());
        let same_app = |w: &&WindowSource| app.is_none_or(|a| a.eq_ignore_ascii_case(w.app.trim()));
        if let Some(w) = self.find_window(id).filter(same_app) {
            return WindowNow::AsSaved(w);
        }
        let (Some(app), Some(title)) = (app, title.map(str::trim).filter(|t| !t.is_empty())) else { return WindowNow::Gone };
        let titled: Vec<&WindowSource> = self.windows.iter().filter(|w| w.app.trim().eq_ignore_ascii_case(app) && w.title.trim() == title).collect();
        match titled[..] {
            [] => WindowNow::Gone,
            [w] => WindowNow::Reopened(w),
            [w, ..] => WindowNow::Several(titled.len(), w.app.trim()),
        }
    }

    /// The display or window a recording captured, as it is listed now, by the rule of `find_window_again`.
    pub fn find_again(&self, source: &Source) -> Option<ResolvedTarget> {
        let id = source.id.as_deref()?;
        match source.kind {
            SourceKind::Display => self.find_display(id).cloned().map(ResolvedTarget::Display),
            SourceKind::Window => self.find_window_again(id, source.app.as_deref(), source.title.as_deref()).window().cloned().map(ResolvedTarget::Window),
            SourceKind::Region | SourceKind::File => None,
        }
    }
}

/// Persisted user selection in settings (or CLI request).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceSelection {
    Display {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Window {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
}

impl Default for SourceSelection {
    fn default() -> Self {
        SourceSelection::Display { id: None, name: None }
    }
}

impl SourceSelection {
    pub fn main_display() -> Self {
        Self::default()
    }

    pub fn display(id: impl Into<String>, name: Option<String>) -> Self {
        SourceSelection::Display { id: Some(id.into()), name }
    }

    pub fn window(id: impl Into<String>, app: Option<String>, title: Option<String>) -> Self {
        SourceSelection::Window { id: id.into(), app, title }
    }

    pub fn kind(&self) -> SourceKind {
        match self {
            SourceSelection::Display { .. } => SourceKind::Display,
            SourceSelection::Window { .. } => SourceKind::Window,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedTarget {
    Display(DisplaySource),
    Window(WindowSource),
}

impl ResolvedTarget {
    pub fn kind(&self) -> SourceKind {
        match self {
            ResolvedTarget::Display(_) => SourceKind::Display,
            ResolvedTarget::Window(_) => SourceKind::Window,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            ResolvedTarget::Display(d) => &d.id,
            ResolvedTarget::Window(w) => &w.id,
        }
    }

    pub fn name(&self) -> String {
        match self {
            ResolvedTarget::Display(d) => d.name.clone(),
            ResolvedTarget::Window(w) => w.label(),
        }
    }

    pub fn pixel_size(&self) -> (u32, u32) {
        match self {
            ResolvedTarget::Display(d) => (d.pixel_width, d.pixel_height),
            ResolvedTarget::Window(w) => (w.pixel_width, w.pixel_height),
        }
    }

    pub fn logical_bounds(&self) -> [i32; 4] {
        match self {
            ResolvedTarget::Display(d) => [d.x, d.y, d.width as i32, d.height as i32],
            ResolvedTarget::Window(w) => [w.x, w.y, w.width as i32, w.height as i32],
        }
    }

    pub fn app(&self) -> Option<&str> {
        match self {
            ResolvedTarget::Display(_) => None,
            ResolvedTarget::Window(w) => (!w.app.is_empty()).then_some(w.app.as_str()),
        }
    }

    pub fn title(&self) -> Option<&str> {
        match self {
            ResolvedTarget::Display(_) => None,
            ResolvedTarget::Window(w) => (!w.title.is_empty()).then_some(w.title.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceResolution {
    pub target: ResolvedTarget,
    /// Set when the requested display or window disappeared and we fell back to the main display.
    pub fallback_reason: Option<String>,
}

/// Resolve a saved selection against currently discovered sources, falling back
/// to the main display if the saved display or window is gone.
pub fn resolve_source(sources: &DiscoveredSources, selection: &SourceSelection, env_display: Option<&str>) -> Result<SourceResolution> {
    let main = sources.main_display().context("no display found")?;
    match selection {
        SourceSelection::Display { id: None, .. } => {
            if let Some(env_id) = env_display.map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(d) = sources.find_display(env_id) {
                    return Ok(SourceResolution { target: ResolvedTarget::Display(d.clone()), fallback_reason: None });
                }
                return Ok(SourceResolution {
                    target: ResolvedTarget::Display(main.clone()),
                    fallback_reason: Some(format!("Display \"{env_id}\" is unavailable; recording {} instead.", main.name)),
                });
            }
            Ok(SourceResolution { target: ResolvedTarget::Display(main.clone()), fallback_reason: None })
        }
        SourceSelection::Display { id: Some(id), name } => {
            if let Some(d) = sources.find_display(id) {
                return Ok(SourceResolution { target: ResolvedTarget::Display(d.clone()), fallback_reason: None });
            }
            let label = name.as_deref().filter(|s| !s.is_empty()).unwrap_or(id);
            Ok(SourceResolution {
                target: ResolvedTarget::Display(main.clone()),
                fallback_reason: Some(format!("Display \"{label}\" is no longer connected; recording {} instead.", main.name)),
            })
        }
        SourceSelection::Window { id, app, title } => {
            let label = format_saved_window(id, app.as_deref(), title.as_deref());
            let instead = |why: String| Ok(SourceResolution { target: ResolvedTarget::Display(main.clone()), fallback_reason: Some(why) });
            match sources.find_window_again(id, app.as_deref(), title.as_deref()) {
                WindowNow::AsSaved(w) => Ok(SourceResolution { target: ResolvedTarget::Window(w.clone()), fallback_reason: None }),
                WindowNow::Reopened(w) => Ok(SourceResolution {
                    target: ResolvedTarget::Window(w.clone()),
                    fallback_reason: Some(format!("Window \"{label}\" was closed and opened again; recording it.")),
                }),
                WindowNow::Several(n, app) => instead(format!("Window \"{label}\" is no longer open, and {n} {app} windows have its title; recording {} instead.", main.name)),
                WindowNow::Gone => instead(format!("Window \"{label}\" is no longer open; recording {} instead.", main.name)),
            }
        }
    }
}

/// Where a saved or recorded window is among the windows open now.
#[derive(Debug, PartialEq)]
pub enum WindowNow<'a> {
    /// Under its id, and of the same app.
    AsSaved(&'a WindowSource),
    /// Its id is gone, as after its app restarted, and one window of the app has its title.
    Reopened(&'a WindowSource),
    /// Its id is gone, and this many windows of the app have its title, so none is taken for it.
    Several(usize, &'a str),
    Gone,
}

impl<'a> WindowNow<'a> {
    pub fn window(&self) -> Option<&'a WindowSource> {
        match self {
            WindowNow::AsSaved(w) | WindowNow::Reopened(w) => Some(w),
            WindowNow::Several(..) | WindowNow::Gone => None,
        }
    }
}

/// Resolve an explicit CLI request without silent fallback.
pub fn resolve_strict(sources: &DiscoveredSources, selection: &SourceSelection) -> Result<ResolvedTarget> {
    match selection {
        SourceSelection::Display { id: None, .. } => {
            let env = std::env::var("SHOWTELL_DISPLAY").ok();
            Ok(resolve_source(sources, selection, env.as_deref())?.target)
        }
        SourceSelection::Display { id: Some(id), .. } => sources
            .find_display(id)
            .cloned()
            .map(ResolvedTarget::Display)
            .with_context(|| format!("display \"{id}\" not found; run `showtell sources` to list available displays")),
        SourceSelection::Window { id, .. } => sources
            .find_window(id)
            .cloned()
            .map(ResolvedTarget::Window)
            .with_context(|| format!("window \"{id}\" not found; run `showtell sources` to list available windows")),
    }
}

fn format_saved_window(id: &str, app: Option<&str>, title: Option<&str>) -> String {
    match (app.map(str::trim).filter(|s| !s.is_empty()), title.map(str::trim).filter(|s| !s.is_empty())) {
        (Some(a), Some(t)) if !a.eq_ignore_ascii_case(t) => format!("{a} — {t}"),
        (_, Some(t)) => t.to_string(),
        (Some(a), None) => a.to_string(),
        (None, None) => id.to_string(),
    }
}

pub fn normalize_window_id(id: &str) -> Option<u64> {
    let s = id.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<u64>().ok()
    }
}

/// Discover all connected displays and open application windows on the current OS.
pub fn discover() -> Result<DiscoveredSources> {
    #[cfg(target_os = "macos")]
    {
        let info = sck::info()?;
        Ok(sources_from_sck_info(&info, Some(std::process::id())))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
        Ok(discover_x11(&display, Some(std::process::id())))
    }
}

/// Current logical bounds `[x, y, width, height]` of a window. ScreenCaptureKit
/// follows a moved window, so the macOS draw surface asks for this. X11 records
/// a fixed area and never needs it.
pub fn window_bounds(window_id: &str) -> Option<[i32; 4]> {
    let sources = discover().ok()?;
    sources.find_window(window_id).map(|w| [w.x, w.y, w.width as i32, w.height as i32])
}

// ------------------------------------------------------------ ScreenCaptureKit

fn is_showtell_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    low == "showtell" || low == "showtell-app" || low.starts_with("showtell ") || low.starts_with("showtell ·")
}

/// Convert `showtell-sck info` output into `DiscoveredSources`, applying defensive
/// filtering for own windows, tiny windows, and desktop/panel windows.
pub fn sources_from_sck_info(info: &sck::Info, exclude_pid: Option<u32>) -> DiscoveredSources {
    let displays = info
        .displays
        .iter()
        .map(|d| DisplaySource {
            id: d.id.to_string(),
            name: d.name.clone(),
            main: d.main,
            x: d.x,
            y: d.y,
            width: d.width,
            height: d.height,
            pixel_width: d.pixel_width,
            pixel_height: d.pixel_height,
        })
        .collect();

    let windows = info
        .windows
        .iter()
        .filter(|w| {
            if w.width < MIN_WINDOW_WIDTH || w.height < MIN_WINDOW_HEIGHT {
                return false;
            }
            if exclude_pid.is_some() && w.pid == exclude_pid {
                return false;
            }
            if is_showtell_name(&w.app) || is_showtell_name(&w.title) {
                return false;
            }
            let title = w.title.trim();
            if title.is_empty() {
                return false;
            }
            true
        })
        .map(|w| WindowSource {
            id: w.id.to_string(),
            app: w.app.trim().to_string(),
            title: w.title.trim().to_string(),
            x: w.x,
            y: w.y,
            width: w.width,
            height: w.height,
            pixel_width: w.pixel_width.max(1),
            pixel_height: w.pixel_height.max(1),
            pid: w.pid,
        })
        .collect();

    DiscoveredSources { displays, windows, notes: vec![] }
}

// ------------------------------------------------------------------- Linux X11

pub fn discover_x11(display: &str, exclude_pid: Option<u32>) -> DiscoveredSources {
    discover_x11_with(display, exclude_pid, &|tool, args| Command::new(tool).args(args).output())
}

/// Runs one X tool and returns its output. Tests pass recorded output instead.
pub type RunTool<'a> = &'a dyn Fn(&str, &[&str]) -> std::io::Result<std::process::Output>;

/// The stdout of a tool that ran and succeeded, or the note to show when it could not be spawned.
fn tool_stdout(run: RunTool, tool: &str, args: &[&str]) -> std::result::Result<Option<String>, String> {
    match run(tool, args) {
        Ok(o) if o.status.success() => Ok(Some(String::from_utf8_lossy(&o.stdout).into_owned())),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("{tool} is not installed")),
        Err(e) => Err(format!("{tool} could not run ({e})")),
    }
}

pub fn discover_x11_with(display: &str, exclude_pid: Option<u32>, run: RunTool) -> DiscoveredSources {
    let mut notes = vec![];
    let xrandr = tool_stdout(run, "xrandr", &["--display", display, "--listmonitors"]);
    let mut displays = match &xrandr {
        Ok(Some(out)) => parse_xrandr_monitors(out),
        _ => vec![],
    };
    if displays.is_empty() {
        let why = match xrandr {
            Err(e) => e,
            Ok(_) => "xrandr listed no monitors".into(),
        };
        let size = match tool_stdout(run, "xdpyinfo", &["-display", display]) {
            Ok(Some(out)) => parse_xdpyinfo_dimensions(&out),
            _ => None,
        };
        let (w, h) = match size {
            Some(wh) => {
                notes.push(format!("Monitors are not listed one by one because {why}, so the whole X screen shows as one display."));
                wh
            }
            None => {
                notes.push(format!("The screen size is a guess of 1920x1080 because {why} and xdpyinfo could not report it."));
                (1920, 1080)
            }
        };
        displays.push(DisplaySource {
            id: display.to_string(),
            name: format!("Display {display}"),
            main: true,
            x: 0,
            y: 0,
            width: w,
            height: h,
            pixel_width: w,
            pixel_height: h,
        });
    }
    // x11grab can only read inside the X screen, which spans every monitor.
    let screen = (
        displays.iter().map(|d| d.x + d.width as i32).max().unwrap_or(0).max(0) as u32,
        displays.iter().map(|d| d.y + d.height as i32).max().unwrap_or(0).max(0) as u32,
    );

    let mut windows = Vec::new();
    match x11_client_window_ids(display, run) {
        Err(e) => notes.push(format!("Windows cannot be listed because {e}.")),
        Ok(ids) => {
            for wid in ids {
                let props = ["-display", display, "-id", wid.as_str(), "_NET_WM_NAME", "WM_NAME", "WM_CLASS", "_NET_WM_WINDOW_TYPE", "_NET_WM_STATE", "_NET_WM_PID", "_GTK_FRAME_EXTENTS"];
                let xp = match tool_stdout(run, "xprop", &props) {
                    Ok(Some(out)) => out,
                    Ok(None) => continue,
                    Err(e) => {
                        notes.push(format!("Windows cannot be listed because {e}."));
                        break;
                    }
                };
                let xi = match tool_stdout(run, "xwininfo", &["-display", display, "-id", wid.as_str()]) {
                    Ok(Some(out)) => out,
                    Ok(None) => continue,
                    Err(e) => {
                        notes.push(format!("Windows cannot be listed because {e}."));
                        break;
                    }
                };
                if let Some(win) = parse_x11_window(&wid, &xp, &xi, screen, exclude_pid) {
                    windows.push(win);
                }
            }
        }
    }

    DiscoveredSources { displays, windows, notes }
}

/// Top-most first. Errs only when xprop cannot be run at all.
fn x11_client_window_ids(display: &str, run: RunTool) -> std::result::Result<Vec<String>, String> {
    if let Some(out) = tool_stdout(run, "xprop", &["-display", display, "-root", "_NET_CLIENT_LIST_STACKING"])? {
        let mut ids = parse_xprop_window_list(&out);
        if !ids.is_empty() {
            // Stacking order is bottom-to-top.
            ids.reverse();
            return Ok(ids);
        }
    }
    Ok(tool_stdout(run, "xprop", &["-display", display, "-root", "_NET_CLIENT_LIST"])?
        .map(|out| parse_xprop_window_list(&out))
        .unwrap_or_default())
}

/// The `dimensions:` line of `xdpyinfo`.
pub fn parse_xdpyinfo_dimensions(out: &str) -> Option<(u32, u32)> {
    let dims = out.lines().find(|l| l.trim_start().starts_with("dimensions:"))?;
    let (w, h) = dims.split_whitespace().nth(1)?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Parse `xrandr --listmonitors` output.
/// Example line: ` 0: +*HDMI-1 3840/597x2160/336+0+0  HDMI-1`
pub fn parse_xrandr_monitors(output: &str) -> Vec<DisplaySource> {
    let mut out = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        let Some((idx_part, rest)) = trimmed.split_once(':') else { continue };
        if idx_part.trim().parse::<usize>().is_err() {
            continue;
        }
        let mut tokens = rest.split_whitespace();
        let Some(name_tok) = tokens.next() else { continue };
        let Some(geom_tok) = tokens.next() else { continue };
        let main = name_tok.contains('*');
        let name = name_tok.trim_start_matches(['+', '*']).to_string();
        if name.is_empty() {
            continue;
        }
        let Some((width, height, x, y)) = parse_xrandr_geom(geom_tok) else { continue };
        if width == 0 || height == 0 {
            continue;
        }
        out.push(DisplaySource {
            id: name.clone(),
            name,
            main,
            x,
            y,
            width,
            height,
            pixel_width: width,
            pixel_height: height,
        });
    }
    if !out.is_empty() && !out.iter().any(|d| d.main) {
        out[0].main = true;
    }
    out
}

/// Parse `<w>/<wmm>x<h>/<hmm>+<x>+<y>` (also handles signed offsets like `+-1920+0` or `-1920+0`).
fn parse_xrandr_geom(tok: &str) -> Option<(u32, u32, i32, i32)> {
    let (w_part, rest) = tok.split_once('x')?;
    let w: u32 = w_part.split('/').next()?.parse().ok()?;
    let h_end = rest.find(['+', '-'])?;
    let h_part = &rest[..h_end];
    let h: u32 = h_part.split('/').next()?.parse().ok()?;
    let offsets = &rest[h_end..];
    let (x, y) = parse_signed_pair(offsets)?;
    Some((w, h, x, y))
}

fn parse_signed_pair(s: &str) -> Option<(i32, i32)> {
    let bytes = s.as_bytes();
    let parse_one = |mut i: usize| -> Option<(i32, usize)> {
        let mut neg = false;
        while i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            if bytes[i] == b'-' {
                neg = !neg;
            }
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        let val: i32 = s[start..i].parse().ok()?;
        Some((if neg { -val } else { val }, i))
    };
    let (x, next) = parse_one(0)?;
    let (y, _) = parse_one(next)?;
    Some((x, y))
}

/// Parse `xprop -root _NET_CLIENT_LIST` or `_NET_CLIENT_LIST_STACKING`.
pub fn parse_xprop_window_list(output: &str) -> Vec<String> {
    let Some((_, rhs)) = output.split_once('#') else { return vec![] };
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for tok in rhs.split([',', ' ', '\t', '\n', '\r']) {
        let tok = tok.trim();
        if tok.starts_with("0x") && tok.len() > 2 && seen.insert(tok.to_string()) {
            ids.push(tok.to_string());
        }
    }
    ids
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XWinGeom {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub viewable: bool,
    pub input_output: bool,
}

pub(crate) fn parse_xwininfo(output: &str) -> Option<XWinGeom> {
    let mut x = None;
    let mut y = None;
    let mut width = None;
    let mut height = None;
    let mut viewable = false;
    let mut input_output = true;

    for line in output.lines() {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("Absolute upper-left X:") {
            x = v.trim().parse().ok();
        } else if let Some(v) = l.strip_prefix("Absolute upper-left Y:") {
            y = v.trim().parse().ok();
        } else if let Some(v) = l.strip_prefix("Width:") {
            width = v.trim().parse().ok();
        } else if let Some(v) = l.strip_prefix("Height:") {
            height = v.trim().parse().ok();
        } else if let Some(v) = l.strip_prefix("Map State:") {
            viewable = v.trim() == "IsViewable";
        } else if let Some(v) = l.strip_prefix("Class:") {
            input_output = v.trim() == "InputOutput";
        }
    }
    Some(XWinGeom { x: x?, y: y?, width: width?, height: height?, viewable, input_output })
}

const EXCLUDED_X11_WINDOW_TYPES: &[&str] = &[
    "_NET_WM_WINDOW_TYPE_DESKTOP",
    "_NET_WM_WINDOW_TYPE_DOCK",
    "_NET_WM_WINDOW_TYPE_TOOLBAR",
    "_NET_WM_WINDOW_TYPE_MENU",
    "_NET_WM_WINDOW_TYPE_SPLASH",
    "_NET_WM_WINDOW_TYPE_NOTIFICATION",
    "_NET_WM_WINDOW_TYPE_TOOLTIP",
    "_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
    "_NET_WM_WINDOW_TYPE_POPUP_MENU",
    "_NET_WM_WINDOW_TYPE_COMBO",
    "_NET_WM_WINDOW_TYPE_DND",
];

const EXCLUDED_X11_WINDOW_STATES: &[&str] = &[
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_STATE_SKIP_TASKBAR",
];

/// The part of a window that is on screen: the client area minus the invisible
/// shadow margins a client-side decorated GTK window reports in
/// `_GTK_FRAME_EXTENTS` (left, right, top, bottom), cut to the X screen.
fn visible_rect(geom: &XWinGeom, extents: [u32; 4], screen: (u32, u32)) -> Option<(i32, i32, u32, u32)> {
    let [left, right, top, bottom] = extents.map(i64::from);
    let x0 = (geom.x as i64 + left).max(0);
    let y0 = (geom.y as i64 + top).max(0);
    let x1 = (geom.x as i64 + geom.width as i64 - right).min(screen.0 as i64);
    let y1 = (geom.y as i64 + geom.height as i64 - bottom).min(screen.1 as i64);
    (x1 > x0 && y1 > y0).then(|| (x0 as i32, y0 as i32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Parse `xprop` and `xwininfo` outputs for one X11 window, filtering out
/// showtell's own windows, hidden/tiny windows, and desktop/panel windows.
/// The window's position and size describe its visible rectangle on the
/// `screen` (width, height), which is what X11 records.
pub fn parse_x11_window(id: &str, xprop_out: &str, xwininfo_out: &str, screen: (u32, u32), exclude_pid: Option<u32>) -> Option<WindowSource> {
    let geom = parse_xwininfo(xwininfo_out)?;
    if !geom.viewable || !geom.input_output {
        return None;
    }

    let mut net_name: Option<String> = None;
    let mut wm_name: Option<String> = None;
    let mut wm_class: Vec<String> = Vec::new();
    let mut pid: Option<u32> = None;
    let mut extents = [0u32; 4];

    for line in xprop_out.lines() {
        let l = line.trim();
        if let Some((_, rhs)) = l.split_once('=') {
            let lhs = l.split('(').next().unwrap_or("").trim();
            match lhs {
                "_NET_WM_NAME" => {
                    net_name = parse_xprop_quoted_strings(rhs).into_iter().next();
                }
                "WM_NAME" => {
                    wm_name = parse_xprop_quoted_strings(rhs).into_iter().next();
                }
                "WM_CLASS" => {
                    wm_class = parse_xprop_quoted_strings(rhs);
                }
                "_NET_WM_WINDOW_TYPE" => {
                    if EXCLUDED_X11_WINDOW_TYPES.iter().any(|t| rhs.contains(t)) {
                        return None;
                    }
                }
                "_NET_WM_STATE" => {
                    if EXCLUDED_X11_WINDOW_STATES.iter().any(|s| rhs.contains(s)) {
                        return None;
                    }
                }
                "_NET_WM_PID" => {
                    pid = rhs.trim().parse().ok();
                }
                "_GTK_FRAME_EXTENTS" => {
                    let v: Vec<u32> = rhs.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                    if let [l, r, t, b] = v[..] {
                        extents = [l, r, t, b];
                    }
                }
                _ => {}
            }
        }
    }

    if exclude_pid.is_some() && pid == exclude_pid {
        return None;
    }

    let (x, y, width, height) = visible_rect(&geom, extents, screen)?;
    if width < MIN_WINDOW_WIDTH || height < MIN_WINDOW_HEIGHT {
        return None;
    }

    let title = net_name.or(wm_name).unwrap_or_default().trim().to_string();
    let app = wm_class
        .get(1)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| wm_class.first())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    // An untitled window is listed under its app's name.
    if title.is_empty() && app.is_empty() {
        return None;
    }

    if is_showtell_name(&title) || wm_class.iter().any(|c| is_showtell_name(c)) {
        return None;
    }

    Some(WindowSource { id: id.to_string(), app, title, x, y, width, height, pixel_width: width, pixel_height: height, pid })
}

/// Extract quoted strings from an xprop value, e.g. `"brave-browser", "Brave-browser"`.
/// Outside a UTF-8 locale xprop writes non-ASCII bytes as octal escapes such as
/// `\342\200\224`, and compound text wraps UTF-8 runs in `ESC % G` … `ESC % @`.
fn parse_xprop_quoted_strings(rhs: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = rhs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        i += 1;
        let mut buf: Vec<u8> = Vec::new();
        while i < bytes.len() && bytes[i] != b'"' {
            if bytes[i] != b'\\' || i + 1 == bytes.len() {
                buf.push(bytes[i]);
                i += 1;
                continue;
            }
            i += 1;
            let octal = bytes[i..].iter().take(3).take_while(|b| (b'0'..=b'7').contains(b)).count();
            if octal > 0 {
                let digits = std::str::from_utf8(&bytes[i..i + octal]).unwrap_or("0");
                buf.push(u32::from_str_radix(digits, 8).unwrap_or(0) as u8);
                i += octal;
                continue;
            }
            buf.push(match bytes[i] {
                b'n' => b'\n',
                b't' => b'\t',
                other => other,
            });
            i += 1;
        }
        i += 1;
        let text = String::from_utf8_lossy(&buf).replace("\u{1b}%G", "").replace("\u{1b}%@", "");
        out.push(text);
    }
    out
}

/// Ensure a platform-specific check passes on strict validation.
pub fn validate_selection_non_empty(selection: &SourceSelection) -> Result<()> {
    if let SourceSelection::Window { id, .. } = selection {
        if id.trim().is_empty() {
            bail!("window ID cannot be empty");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (u32, u32) = (3840, 2160);

    #[test]
    fn parses_single_and_multi_monitor_xrandr_output() {
        let single = "Monitors: 1\n 0: +*HDMI-1 3840/597x2160/336+0+0  HDMI-1\n";
        let ds = parse_xrandr_monitors(single);
        assert_eq!(ds.len(), 1);
        assert_eq!(ds[0].id, "HDMI-1");
        assert_eq!(ds[0].name, "HDMI-1");
        assert!(ds[0].main);
        assert_eq!((ds[0].x, ds[0].y, ds[0].width, ds[0].height), (0, 0, 3840, 2160));
        assert_eq!((ds[0].pixel_width, ds[0].pixel_height), (3840, 2160));

        let multi = "\
Monitors: 3
 0: +*eDP-1 1920/309x1080/174+0+0  eDP-1
 1: +DP-1 2560/597x1440/336+1920+0  DP-1
 2: DP-2 1080/300x1920/530+-1080+120  DP-2
";
        let ds = parse_xrandr_monitors(multi);
        assert_eq!(ds.len(), 3);
        assert!(ds[0].main && !ds[1].main && !ds[2].main);
        assert_eq!((ds[1].id.as_str(), ds[1].x, ds[1].y, ds[1].width, ds[1].height), ("DP-1", 1920, 0, 2560, 1440));
        assert_eq!((ds[2].id.as_str(), ds[2].x, ds[2].y, ds[2].width, ds[2].height), ("DP-2", -1080, 120, 1080, 1920));
    }

    #[test]
    fn xrandr_without_primary_star_marks_first_monitor_main() {
        let out = "Monitors: 2\n 0: +HDMI-1 1920/500x1080/280+0+0  HDMI-1\n 1: +DP-1 1280/300x720/200+1920+0  DP-1\n";
        let ds = parse_xrandr_monitors(out);
        assert_eq!(ds.len(), 2);
        assert!(ds[0].main);
        assert!(!ds[1].main);
    }

    #[test]
    fn parses_xprop_window_list_and_dedupes() {
        let s = "_NET_CLIENT_LIST_STACKING(WINDOW): window id # 0x2800004, 0x1a00004, 0x2a00003, 0x2800004\n";
        assert_eq!(parse_xprop_window_list(s), vec!["0x2800004", "0x1a00004", "0x2a00003"]);
        assert!(parse_xprop_window_list("_NET_CLIENT_LIST:  not found.\n").is_empty());
    }

    #[test]
    fn parses_x11_window_and_filters_hidden_desktop_tiny_and_own_windows() {
        let geom_ok = "\
  Absolute upper-left X:  66
  Absolute upper-left Y:  32
  Width: 1600
  Height: 900
  Visual Class: TrueColor
  Class: InputOutput
  Map State: IsViewable
";
        let xprop_ok = r#"
_NET_WM_NAME(UTF8_STRING) = "Checkout \"staging\" - Brave"
WM_NAME(UTF8_STRING) = "Checkout"
WM_CLASS(STRING) = "brave-browser", "Brave-browser"
_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_NORMAL
_NET_WM_STATE(ATOM) = _NET_WM_STATE_MAXIMIZED_HORZ, _NET_WM_STATE_FOCUSED
_NET_WM_PID(CARDINAL) = 638616
"#;
        let w = parse_x11_window("0x2a00003", xprop_ok, geom_ok, SCREEN, Some(9999)).unwrap();
        assert_eq!(w.id, "0x2a00003");
        assert_eq!(w.app, "Brave-browser");
        assert_eq!(w.title, "Checkout \"staging\" - Brave");
        assert_eq!((w.x, w.y, w.width, w.height), (66, 32, 1600, 900));
        assert_eq!(w.pid, Some(638616));

        // Own PID excluded
        assert!(parse_x11_window("0x2a00003", xprop_ok, geom_ok, SCREEN, Some(638616)).is_none());

        // Desktop window excluded
        let desktop = r#"
_NET_WM_NAME(UTF8_STRING) = "Desktop Icons 1"
WM_CLASS(STRING) = "gjs", "Gjs"
_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_DESKTOP
_NET_WM_STATE(ATOM) = _NET_WM_STATE_STICKY
_NET_WM_PID(CARDINAL) = 100
"#;
        assert!(parse_x11_window("0x4400007", desktop, geom_ok, SCREEN, None).is_none());

        // Hidden window excluded
        let hidden = r#"
_NET_WM_NAME(UTF8_STRING) = "Software Updater"
WM_CLASS(STRING) = "update-manager", "Update-manager"
_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_NORMAL
_NET_WM_STATE(ATOM) = _NET_WM_STATE_HIDDEN
_NET_WM_PID(CARDINAL) = 101
"#;
        assert!(parse_x11_window("0x2600007", hidden, geom_ok, SCREEN, None).is_none());

        // Showtell's own window excluded by class/title even if PID is unknown
        let own = r#"
_NET_WM_NAME(UTF8_STRING) = "showtell"
WM_CLASS(STRING) = "showtell-app", "Showtell-app"
_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_NORMAL
"#;
        assert!(parse_x11_window("0x555", own, geom_ok, SCREEN, None).is_none());

        // Tiny window excluded
        let geom_tiny = "\
  Absolute upper-left X:  0
  Absolute upper-left Y:  0
  Width: 80
  Height: 40
  Class: InputOutput
  Map State: IsViewable
";
        assert!(parse_x11_window("0x2a00003", xprop_ok, geom_tiny, SCREEN, None).is_none());

        // Unmapped window excluded
        let geom_unmapped = geom_ok.replace("IsViewable", "IsUnMapped");
        assert!(parse_x11_window("0x2a00003", xprop_ok, &geom_unmapped, SCREEN, None).is_none());
    }

    #[test]
    fn converts_sck_info_and_filters_showtell_and_tiny_windows() {
        let raw = r#"{
            "screen": true,
            "mic": "granted",
            "mic_name": "MacBook Pro Microphone",
            "displays": [
                {"id": 1, "main": true, "name": "Built-in Retina Display", "x": 0, "y": 0, "width": 1440, "height": 900, "pixel_width": 2880, "pixel_height": 1800},
                {"id": 2, "main": false, "name": "Studio Display", "x": 1440, "y": 0, "width": 2560, "height": 1440, "pixel_width": 5120, "pixel_height": 2880}
            ],
            "windows": [
                {"id": 101, "app": "Safari", "title": "Checkout", "pid": 500, "x": 100, "y": 80, "width": 1200, "height": 800, "pixel_width": 2400, "pixel_height": 1600},
                {"id": 102, "app": "showtell", "title": "showtell", "pid": 777, "x": 0, "y": 0, "width": 1280, "height": 800, "pixel_width": 2560, "pixel_height": 1600},
                {"id": 103, "app": "Helper", "title": "Tiny", "pid": 501, "x": 0, "y": 0, "width": 50, "height": 50, "pixel_width": 100, "pixel_height": 100},
                {"id": 104, "app": "Finder", "title": "   ", "pid": 502, "x": 0, "y": 0, "width": 800, "height": 600, "pixel_width": 1600, "pixel_height": 1200}
            ]
        }"#;
        let info: sck::Info = serde_json::from_str(raw).unwrap();
        let src = sources_from_sck_info(&info, Some(777));
        assert_eq!(src.displays.len(), 2);
        assert_eq!(src.displays[1].name, "Studio Display");
        assert_eq!(src.displays[1].x, 1440);
        assert_eq!(src.windows.len(), 1);
        assert_eq!(src.windows[0].id, "101");
        assert_eq!(src.windows[0].label(), "Safari — Checkout");
        assert_eq!((src.windows[0].pixel_width, src.windows[0].pixel_height), (2400, 1600));
    }

    #[test]
    fn resolves_selection_and_falls_back_to_main_display_when_gone() {
        let sources = DiscoveredSources {
            displays: vec![
                DisplaySource { id: "1".into(), name: "Built-in".into(), main: true, x: 0, y: 0, width: 1440, height: 900, pixel_width: 2880, pixel_height: 1800 },
                DisplaySource { id: "2".into(), name: "External".into(), main: false, x: 1440, y: 0, width: 1920, height: 1080, pixel_width: 1920, pixel_height: 1080 },
            ],
            windows: vec![
                WindowSource { id: "0x2a00003".into(), app: "Safari".into(), title: "Checkout".into(), x: 80, y: 60, width: 1200, height: 800, pixel_width: 2400, pixel_height: 1600, pid: Some(10) },
            ],
            notes: vec![],
        };

        // Default picks main display
        let r = resolve_source(&sources, &SourceSelection::main_display(), None).unwrap();
        assert_eq!(r.target.id(), "1");
        assert!(r.fallback_reason.is_none());

        // Env override SHOWTELL_DISPLAY works when selection is default
        let r = resolve_source(&sources, &SourceSelection::main_display(), Some("2")).unwrap();
        assert_eq!(r.target.id(), "2");
        assert!(r.fallback_reason.is_none());

        // Explicit display match
        let r = resolve_source(&sources, &SourceSelection::display("2", Some("External".into())), None).unwrap();
        assert_eq!(r.target.id(), "2");
        assert!(r.fallback_reason.is_none());

        // Missing display falls back to main with message
        let r = resolve_source(&sources, &SourceSelection::display("99", Some("Studio Display".into())), None).unwrap();
        assert_eq!(r.target.id(), "1");
        assert_eq!(r.target.kind(), SourceKind::Display);
        assert!(r.fallback_reason.as_deref().unwrap().contains("Studio Display"));

        // Window match (including normalized hex ID)
        let r = resolve_source(&sources, &SourceSelection::window("0x02a00003", None, None), None).unwrap();
        assert_eq!(r.target.kind(), SourceKind::Window);
        assert_eq!(r.target.id(), "0x2a00003");
        assert!(r.fallback_reason.is_none());

        // Closed window falls back to main with message
        let r = resolve_source(&sources, &SourceSelection::window("0xdeadbeef", Some("Code".into()), Some("main.rs".into())), None).unwrap();
        assert_eq!(r.target.kind(), SourceKind::Display);
        assert_eq!(r.target.id(), "1");
        assert!(r.fallback_reason.as_deref().unwrap().contains("Code — main.rs"));

        // Strict resolution errors when missing
        assert!(resolve_strict(&sources, &SourceSelection::window("0xdeadbeef", None, None)).is_err());
        assert!(resolve_strict(&sources, &SourceSelection::display("99", None)).is_err());
    }

    /// `xwininfo -id` for a gnome-terminal on GNOME, recorded on a 3840x2160 screen.
    const TERMINAL_XWININFO: &str = "
xwininfo: Window id: 0x500000a \"user@host: ~\"

  Absolute upper-left X:  90
  Absolute upper-left Y:  59
  Relative upper-left X:  90
  Relative upper-left Y:  59
  Width: 866
  Height: 629
  Depth: 32
  Visual: 0x82
  Visual Class: TrueColor
  Border width: 0
  Class: InputOutput
  Colormap: 0x5000009 (not installed)
  Bit Gravity State: NorthWestGravity
  Window Gravity State: NorthWestGravity
  Backing Store State: NotUseful
  Save Under State: no
  Map State: IsViewable
  Override Redirect State: no
  Corners:  +90+59  -2884+59  -2884-1472  +90-1472
  -geometry 80x24+90+59
";

    const TERMINAL_XPROP: &str = r#"_NET_WM_NAME(UTF8_STRING) = "user@host: ~"
WM_NAME(STRING) = "user@host: ~"
WM_CLASS(STRING) = "gnome-terminal-server", "Gnome-terminal"
_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_NORMAL
_NET_WM_STATE(ATOM) = 
_NET_WM_PID(CARDINAL) = 281936
_GTK_FRAME_EXTENTS(CARDINAL) = 26, 26, 23, 29
"#;

    #[test]
    fn a_client_side_decorated_window_is_listed_without_its_shadow_margins() {
        let w = parse_x11_window("0x500000a", TERMINAL_XPROP, TERMINAL_XWININFO, SCREEN, None).unwrap();
        // 90+26, 59+23, 866-26-26, 629-23-29
        assert_eq!((w.x, w.y, w.width, w.height), (116, 82, 814, 577));
        assert_eq!((w.pixel_width, w.pixel_height), (814, 577));

        // Without the property, the client area is the window.
        let plain = TERMINAL_XPROP.replace("_GTK_FRAME_EXTENTS(CARDINAL) = 26, 26, 23, 29\n", "_GTK_FRAME_EXTENTS:  not found.\n");
        let w = parse_x11_window("0x500000a", &plain, TERMINAL_XWININFO, SCREEN, None).unwrap();
        assert_eq!((w.x, w.y, w.width, w.height), (90, 59, 866, 629));
    }

    #[test]
    fn a_window_partly_off_screen_is_cut_to_the_screen_and_a_sliver_is_not_listed() {
        let at = |x: i32, y: i32| TERMINAL_XWININFO.replace("upper-left X:  90", &format!("upper-left X:  {x}")).replace("upper-left Y:  59", &format!("upper-left Y:  {y}"));
        // Hanging off the right and bottom edges: visible part ends at the screen edge.
        let w = parse_x11_window("0x500000a", TERMINAL_XPROP, &at(3500, 1900), SCREEN, None).unwrap();
        assert_eq!((w.x, w.y, w.width, w.height), (3526, 1923, 314, 237));
        // Hanging off the top-left: starts at 0,0.
        let w = parse_x11_window("0x500000a", TERMINAL_XPROP, &at(-300, -200), SCREEN, None).unwrap();
        assert_eq!((w.x, w.y, w.width, w.height), (0, 0, 866 - 26 - 26 - 300 + 26, 629 - 23 - 29 - 200 + 23));
        // Only 50 px of it on screen.
        assert!(parse_x11_window("0x500000a", TERMINAL_XPROP, &at(3790 - 26, 100), SCREEN, None).is_none());
        // Entirely off screen.
        assert!(parse_x11_window("0x500000a", TERMINAL_XPROP, &at(5000, 100), SCREEN, None).is_none());
    }

    #[test]
    fn titles_xprop_escapes_in_the_c_locale_decode_to_utf8() {
        // `LC_ALL=C xprop` output for a Firefox window whose title has an em dash.
        let c_locale = r#"_NET_WM_NAME(UTF8_STRING) = "Docs \342\200\224 Mozilla Firefox"
WM_NAME(COMPOUND_TEXT) = "Docs \033%G\342\200\224\033%@ Mozilla Firefox"
WM_CLASS(STRING) = "Navigator", "firefox_firefox"
_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_NORMAL
"#;
        let w = parse_x11_window("0x4200060", c_locale, TERMINAL_XWININFO, SCREEN, None).unwrap();
        assert_eq!(w.title, "Docs — Mozilla Firefox");
        let wm_only = c_locale.lines().skip(1).collect::<Vec<_>>().join("\n");
        let w = parse_x11_window("0x4200060", &wm_only, TERMINAL_XWININFO, SCREEN, None).unwrap();
        assert_eq!(w.title, "Docs — Mozilla Firefox");
    }

    #[test]
    fn an_untitled_window_is_listed_under_its_app_name() {
        let untitled = TERMINAL_XPROP.replace("\"user@host: ~\"", "\"\"");
        let w = parse_x11_window("0x500000a", &untitled, TERMINAL_XWININFO, SCREEN, None).unwrap();
        assert_eq!(w.label(), "Gnome-terminal");
        let anonymous = untitled.replace("WM_CLASS(STRING) = \"gnome-terminal-server\", \"Gnome-terminal\"\n", "");
        assert!(parse_x11_window("0x500000a", &anonymous, TERMINAL_XWININFO, SCREEN, None).is_none());
    }

    fn ok(stdout: &str) -> std::io::Result<std::process::Output> {
        use std::os::unix::process::ExitStatusExt;
        Ok(std::process::Output { status: std::process::ExitStatus::from_raw(0), stdout: stdout.as_bytes().to_vec(), stderr: vec![] })
    }

    fn missing() -> std::io::Result<std::process::Output> {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    /// A desktop where `installed` tools answer like this GNOME machine does.
    fn desktop(installed: &'static [&'static str]) -> impl Fn(&str, &[&str]) -> std::io::Result<std::process::Output> {
        move |tool, args| {
            if !installed.contains(&tool) {
                return missing();
            }
            match (tool, args.last().copied()) {
                ("xrandr", _) => ok("Monitors: 1\n 0: +*HDMI-1 3840/597x2160/336+0+0  HDMI-1\n"),
                ("xdpyinfo", _) => ok("screen #0:\n  dimensions:    3840x2160 pixels (602x341 millimeters)\n"),
                ("xprop", Some("_NET_CLIENT_LIST_STACKING")) => ok("_NET_CLIENT_LIST_STACKING(WINDOW): window id # 0x500000a\n"),
                ("xprop", _) => ok(TERMINAL_XPROP),
                ("xwininfo", _) => ok(TERMINAL_XWININFO),
                _ => missing(),
            }
        }
    }

    #[test]
    fn discovery_says_what_it_could_not_do_when_a_tool_is_missing() {
        let all = discover_x11_with(":1", None, &desktop(&["xrandr", "xdpyinfo", "xprop", "xwininfo"]));
        assert!(all.notes.is_empty(), "{:?}", all.notes);
        assert_eq!(all.displays[0].id, "HDMI-1");
        assert_eq!(all.windows.len(), 1);

        let no_xprop = discover_x11_with(":1", None, &desktop(&["xrandr", "xdpyinfo", "xwininfo"]));
        assert!(no_xprop.windows.is_empty());
        assert_eq!(no_xprop.notes, ["Windows cannot be listed because xprop is not installed."]);

        let no_xwininfo = discover_x11_with(":1", None, &desktop(&["xrandr", "xdpyinfo", "xprop"]));
        assert!(no_xwininfo.windows.is_empty());
        assert_eq!(no_xwininfo.notes, ["Windows cannot be listed because xwininfo is not installed."]);

        let no_xrandr = discover_x11_with(":1", None, &desktop(&["xdpyinfo", "xprop", "xwininfo"]));
        assert_eq!(no_xrandr.displays.len(), 1);
        assert_eq!((no_xrandr.displays[0].width, no_xrandr.displays[0].height), (3840, 2160));
        assert_eq!(no_xrandr.notes, ["Monitors are not listed one by one because xrandr is not installed, so the whole X screen shows as one display."]);
        assert_eq!(no_xrandr.windows.len(), 1, "windows are still listed");

        let bare = discover_x11_with(":1", None, &desktop(&[]));
        assert_eq!((bare.displays[0].width, bare.displays[0].height), (1920, 1080));
        assert_eq!(
            bare.notes,
            [
                "The screen size is a guess of 1920x1080 because xrandr is not installed and xdpyinfo could not report it.",
                "Windows cannot be listed because xprop is not installed.",
            ]
        );
        let json = serde_json::to_value(&bare).unwrap();
        assert_eq!(json["notes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_saved_window_whose_id_now_belongs_to_another_app_is_gone() {
        let sources = DiscoveredSources {
            displays: vec![DisplaySource { id: "HDMI-1".into(), name: "HDMI-1".into(), main: true, x: 0, y: 0, width: 3840, height: 2160, pixel_width: 3840, pixel_height: 2160 }],
            windows: vec![WindowSource { id: "0x500000a".into(), app: "Gnome-terminal".into(), title: "user@host: ~".into(), x: 116, y: 82, width: 814, height: 577, pixel_width: 814, pixel_height: 577, pid: None }],
            notes: vec![],
        };
        let saved = SourceSelection::window("0x500000a", Some("Brave-browser".into()), Some("Checkout".into()));
        let r = resolve_source(&sources, &saved, None).unwrap();
        assert_eq!(r.target.id(), "HDMI-1");
        assert_eq!(r.fallback_reason.as_deref(), Some("Window \"Brave-browser — Checkout\" is no longer open; recording HDMI-1 instead."));

        // Same app (any case), or a selection without an app, still matches.
        let same = SourceSelection::window("0x500000a", Some("gnome-terminal".into()), None);
        assert_eq!(resolve_source(&sources, &same, None).unwrap().target.id(), "0x500000a");
        // The CLI passes only an id and matches by id alone.
        assert_eq!(resolve_strict(&sources, &SourceSelection::window("0x500000a", None, None)).unwrap().id(), "0x500000a");
    }

    #[test]
    fn a_saved_window_whose_app_restarted_is_found_again_by_app_and_title_and_only_then() {
        let window = |id: &str, app: &str, title: &str| WindowSource {
            id: id.into(), app: app.into(), title: title.into(), x: 0, y: 0, width: 800, height: 600, pixel_width: 800, pixel_height: 600, pid: None,
        };
        let on_screen = |windows: Vec<WindowSource>| DiscoveredSources {
            displays: vec![DisplaySource { id: "HDMI-1".into(), name: "HDMI-1".into(), main: true, x: 0, y: 0, width: 1920, height: 1080, pixel_width: 1920, pixel_height: 1080 }],
            windows,
            notes: vec![],
        };
        // Saved before Firefox restarted, as 0x1a00004.
        let saved = SourceSelection::window("0x1a00004", Some("firefox".into()), Some("Checkout".into()));
        let resolve = |windows| {
            let r = resolve_source(&on_screen(windows), &saved, None).unwrap();
            (r.target.id().to_string(), r.fallback_reason.unwrap_or_default())
        };

        // The same app and title under a new id, among other windows.
        let (id, why) = resolve(vec![window("0x2200004", "Firefox", "Home"), window("0x3c00007", "Code", "Checkout"), window("0x2200009", "Firefox", "Checkout")]);
        assert_eq!((id.as_str(), why.as_str()), ("0x2200009", "Window \"firefox — Checkout\" was closed and opened again; recording it."));

        // A changed title is not guessed at, even for the app's only window: it may be another window.
        let (id, why) = resolve(vec![window("0x2200004", "Firefox", "Orders"), window("0x3c00007", "Code", "Checkout")]);
        assert_eq!((id.as_str(), why.as_str()), ("HDMI-1", "Window \"firefox — Checkout\" is no longer open; recording HDMI-1 instead."));

        // Two with the title could each be it: the main display records, and the reason says why.
        let (id, why) = resolve(vec![window("0x2200004", "Firefox", "Checkout"), window("0x2200009", "Firefox", "Checkout"), window("0x2200011", "Firefox", "Cart")]);
        assert_eq!((id.as_str(), why.as_str()), ("HDMI-1", "Window \"firefox — Checkout\" is no longer open, and 2 Firefox windows have its title; recording HDMI-1 instead."));

        // Another app with the saved title is not the saved window.
        let (id, why) = resolve(vec![window("0x3c00007", "Code", "Checkout")]);
        assert_eq!((id.as_str(), why.as_str()), ("HDMI-1", "Window \"firefox — Checkout\" is no longer open; recording HDMI-1 instead."));

        // A saved window without an app is matched by id only.
        let untitled_app = SourceSelection::window("0x1a00004", None, Some("Checkout".into()));
        let r = resolve_source(&on_screen(vec![window("0x2200009", "Firefox", "Checkout")]), &untitled_app, None).unwrap();
        assert_eq!(r.target.id(), "HDMI-1");
    }
}
