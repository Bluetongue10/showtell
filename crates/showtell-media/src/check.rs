//! A fresh still of the display or window that a recording captured, at the size of its video, for
//! `showtell check`. When there is none to take, it says why in terms the user can act on.
#![cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]

use showtell_core::check::{CannotCheck, Reason};
use showtell_core::{BBox, Source, SourceKind};

use crate::preview::Still;
use crate::sources::{DiscoveredSources, ResolvedTarget, WindowSource};

/// A still of a recorded source as it is now.
pub struct Fresh {
    /// At the size of the recording's video.
    pub still: Still,
    /// The display or window as it is listed now.
    pub target: ResolvedTarget,
}

/// A still of `source` as it is now, shrunk to `size`, the size of the recording's video. `area`,
/// `[x, y, w, h]` in video pixels, is the part to be compared, which no other window may cover.
#[cfg(target_os = "linux")]
pub fn still_of(source: Option<&Source>, size: (u32, u32), area: BBox) -> Result<Fresh, CannotCheck> {
    let source = recorded(source)?;
    let Some(display) = std::env::var("DISPLAY").ok().filter(|d| !d.trim().is_empty()) else {
        return Err(CannotCheck::new(Reason::NoDisplay, "there is no X display to take a still of: DISPLAY is not set. Check from the desktop session that shows the recorded screen"));
    };
    x11::reach(&display)?;
    let found = crate::sources::discover_x11(&display, Some(std::process::id()));
    let target = find_again(&found, source).ok_or_else(|| gone(source, &found, x11::hidden(source)))?;
    same_size(source, &target)?;
    if let ResolvedTarget::Window(w) = &target {
        if let Some(over) = window_over(&found, w, on_screen(w, area, size)) {
            return Err(CannotCheck::new(
                Reason::WindowCovered,
                format!("window \"{}\" lies over the area in window \"{}\". Bring \"{}\" to the front and check again", over.label(), w.label(), w.label()),
            ));
        }
    }
    let still = crate::preview::grab_x11_sized(target.logical_bounds(), size).map_err(|e| CannotCheck::new(Reason::CaptureFailed, format!("{e:#}")))?;
    Ok(Fresh { still, target })
}

#[cfg(target_os = "macos")]
pub fn still_of(source: Option<&Source>, size: (u32, u32), _area: BBox) -> Result<Fresh, CannotCheck> {
    use crate::capture::sck::info;
    use crate::preview::sck::{grab_sized, HelperFailed, Target, EXIT_GONE, EXIT_PERMISSION};

    let source = recorded(source)?;
    let info = info().map_err(|e| CannotCheck::new(Reason::CaptureFailed, format!("{e:#}")))?;
    if !info.screen {
        return Err(no_screen_permission());
    }
    let found = crate::sources::sources_from_sck_info(&info, Some(std::process::id()));
    // ScreenCaptureKit lists only windows that are on screen, so a minimised one looks closed.
    let target = find_again(&found, source).ok_or_else(|| gone(source, &found, false))?;
    same_size(source, &target)?;
    let failed = |e: anyhow::Error| match e.downcast_ref::<HelperFailed>().and_then(|f| f.code) {
        Some(EXIT_PERMISSION) => no_screen_permission(),
        Some(EXIT_GONE) => gone(source, &found, false),
        _ => CannotCheck::new(Reason::CaptureFailed, format!("{e:#}")),
    };
    let still = Target::parse(target.kind(), target.id()).and_then(|t| grab_sized(t, size)).map_err(failed)?;
    Ok(Fresh { still, target })
}

#[cfg(target_os = "macos")]
fn no_screen_permission() -> CannotCheck {
    CannotCheck::new(
        Reason::NoPermission,
        "Screen Recording permission is off for the app that runs this command, such as the terminal or the agent. Turn it on in System Settings > Privacy & Security > Screen Recording, then restart that app",
    )
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn still_of(source: Option<&Source>, _size: (u32, u32), _area: BBox) -> Result<Fresh, CannotCheck> {
    recorded(source)?;
    Err(CannotCheck::new(Reason::NoDisplay, "showtell cannot take a still of the screen on this system yet"))
}

/// The source of a recording that captured a display or a window, which it names.
fn recorded(source: Option<&Source>) -> Result<&Source, CannotCheck> {
    match source {
        Some(s) if s.kind == SourceKind::File => Err(CannotCheck::new(Reason::NoSource, format!("the recording is an imported video ({}), not a capture of this computer's screen", s.name))),
        Some(s @ Source { kind: SourceKind::Display | SourceKind::Window, id: Some(_), .. }) => Ok(s),
        _ => Err(CannotCheck::new(Reason::NoSource, "the recording does not say which display or window it captured")),
    }
}

/// The recorded display or window as discovery lists it now. A window keeps its id while it is
/// open, and an id that another app has taken over is not it. A window whose app was restarted is
/// back under a new id: then it is the only window of that app with the same title.
pub fn find_again(found: &DiscoveredSources, source: &Source) -> Option<ResolvedTarget> {
    let id = source.id.as_deref()?;
    match source.kind {
        SourceKind::Display => found.find_display(id).cloned().map(ResolvedTarget::Display),
        SourceKind::Window => {
            let app = source.app.as_deref().map(str::trim).filter(|a| !a.is_empty());
            let same_app = |w: &&WindowSource| app.is_none_or(|a| a.eq_ignore_ascii_case(w.app.trim()));
            let by_title = || {
                let (app, title) = (app?, source.title.as_deref().map(str::trim).filter(|t| !t.is_empty())?);
                let mut same = found.windows.iter().filter(|w| w.app.trim().eq_ignore_ascii_case(app) && w.title.trim() == title);
                same.next().filter(|_| same.next().is_none())
            };
            found.find_window(id).filter(same_app).or_else(by_title).cloned().map(ResolvedTarget::Window)
        }
        SourceKind::Region | SourceKind::File => None,
    }
}

/// Why `source` is not among the sources `found`. `hidden` says the window is still there, minimised.
/// What discovery could not do, such as run a missing tool, is said too.
fn gone(source: &Source, found: &DiscoveredSources, hidden: bool) -> CannotCheck {
    let mut why = not_there(source, found, hidden);
    for note in &found.notes {
        why.message = format!("{}. {}", why.message, note.trim_end_matches('.'));
    }
    why
}

fn not_there(source: &Source, found: &DiscoveredSources, hidden: bool) -> CannotCheck {
    let id = source.id.as_deref().unwrap_or_default();
    match source.kind {
        SourceKind::Window if hidden => CannotCheck::new(Reason::WindowMinimised, format!("window {} is minimised. Restore it and check again", window_name(source))),
        SourceKind::Window if cfg!(target_os = "macos") => {
            CannotCheck::new(Reason::WindowClosed, format!("window {} is not on screen: it was closed or minimised. Open it at the same size and check again", window_name(source)))
        }
        SourceKind::Window => CannotCheck::new(Reason::WindowClosed, format!("window {} is closed. Open it at the same size and check again", window_name(source))),
        _ => {
            let now: Vec<&str> = found.displays.iter().map(|d| d.name.as_str()).collect();
            let now = if now.is_empty() { "none".to_owned() } else { now.join(", ") };
            CannotCheck::new(Reason::DisplayGone, format!("display \"{}\" ({id}) is not connected. Connected now: {now}", source.name))
        }
    }
}

/// `"Firefox — Checkout" (0x2a00003)`
fn window_name(source: &Source) -> String {
    format!("\"{}\" ({})", source.name, source.id.as_deref().unwrap_or_default())
}

/// The recording's area is in pixels of the source at the size it was, so the source must still be that size.
fn same_size(source: &Source, target: &ResolvedTarget) -> Result<(), CannotCheck> {
    let (was, now) = ((source.width_px, source.height_px), target.pixel_size());
    if was == now {
        return Ok(());
    }
    let what = match target {
        ResolvedTarget::Display(_) => format!("display \"{}\"", target.name()),
        ResolvedTarget::Window(_) => format!("window \"{}\"", target.name()),
    };
    Err(CannotCheck::new(
        Reason::SizeChanged,
        format!("{what} is {}x{} pixels now and was {}x{} when it was recorded, so the area cannot be found on it. Make it {}x{} again and check again", now.0, now.1, was.0, was.1, was.0, was.1),
    ))
}

/// Where `area` of a video of `size` that captured window `w` is on the screen, `[x, y, w, h]`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn on_screen(w: &WindowSource, [x, y, aw, ah]: BBox, size: (u32, u32)) -> BBox {
    let scale = |v: i32, source: u32, video: u32| (i64::from(v) * i64::from(source) / i64::from(video.max(1))) as i32;
    [w.x + scale(x, w.width, size.0), w.y + scale(y, w.height, size.1), scale(aw, w.width, size.0), scale(ah, w.height, size.1)]
}

/// The first window that discovery lists above `w`, top-most first, and that lies over `area`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn window_over<'a>(found: &'a DiscoveredSources, w: &WindowSource, [x, y, aw, ah]: BBox) -> Option<&'a WindowSource> {
    let overlaps = |o: &&WindowSource| o.x < x + aw && x < o.x + o.width as i32 && o.y < y + ah && y < o.y + o.height as i32;
    found.windows.iter().take_while(|o| o.id != w.id).find(overlaps)
}

/// What only the X server can say.
#[cfg(target_os = "linux")]
mod x11 {
    use super::*;
    use x11rb::errors::ConnectError;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, MapState};

    /// Whether the X server at `display` lets this process read the screen.
    pub fn reach(display: &str) -> Result<(), CannotCheck> {
        match x11rb::connect(None) {
            Ok(_) => Ok(()),
            Err(ConnectError::SetupFailed(f)) => Err(refused(display, &String::from_utf8_lossy(&f.reason))),
            Err(ConnectError::SetupAuthenticate(f)) => Err(refused(display, &String::from_utf8_lossy(&f.reason))),
            Err(e) => Err(CannotCheck::new(Reason::NoDisplay, format!("cannot open the X display {display}: {e}. Check from the desktop session that shows the recorded screen"))),
        }
    }

    fn refused(display: &str, why: &str) -> CannotCheck {
        CannotCheck::new(
            Reason::NoPermission,
            format!("the X server at {display} does not let this process read the screen ({}). Check as the user who runs that desktop, with its XAUTHORITY", why.trim()),
        )
    }

    /// Whether the recorded window is still there but not shown, as a minimised window is.
    pub fn hidden(source: &Source) -> bool {
        let id = source.id.as_deref().filter(|_| source.kind == SourceKind::Window).and_then(crate::sources::normalize_window_id);
        id.and_then(|id| u32::try_from(id).ok()).is_some_and(|id| window_hidden(id).unwrap_or(false))
    }

    fn window_hidden(id: u32) -> anyhow::Result<bool> {
        let (conn, _) = x11rb::connect(None)?;
        // A window that is gone answers with an error.
        let Ok(attrs) = conn.get_window_attributes(id)?.reply() else { return Ok(false) };
        if attrs.map_state != MapState::VIEWABLE {
            return Ok(true);
        }
        // Some window managers keep a minimised window mapped and only mark it hidden.
        let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
        let hidden = conn.intern_atom(false, b"_NET_WM_STATE_HIDDEN")?.reply()?.atom;
        let states = conn.get_property(false, id, state, AtomEnum::ATOM, 0, 64)?.reply()?;
        Ok(states.value32().is_some_and(|mut atoms| atoms.any(|a| a == hidden)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::DisplaySource;

    fn window(id: &str, app: &str, title: &str, [x, y, width, height]: [i32; 4]) -> WindowSource {
        let (width, height) = (width as u32, height as u32);
        WindowSource { id: id.into(), app: app.into(), title: title.into(), x, y, width, height, pixel_width: width, pixel_height: height, pid: None }
    }

    fn display(id: &str, width: u32, height: u32) -> DisplaySource {
        DisplaySource { id: id.into(), name: id.into(), main: true, x: 0, y: 0, width, height, pixel_width: width, pixel_height: height }
    }

    fn recorded_window(id: &str, app: &str, title: &str, size: (u32, u32)) -> Source {
        Source { kind: SourceKind::Window, name: format!("{app} — {title}"), width_px: size.0, height_px: size.1, scale: None, id: Some(id.into()), app: Some(app.into()), title: Some(title.into()) }
    }

    fn found(windows: Vec<WindowSource>) -> DiscoveredSources {
        DiscoveredSources { displays: vec![display("eDP-1", 1920, 1080)], windows, notes: vec![] }
    }

    #[test]
    fn a_window_is_found_by_its_id_or_after_a_restart_by_its_app_and_title() {
        let checkout = recorded_window("0x2a00003", "Firefox", "Checkout", (1280, 800));
        let moved = found(vec![window("0x2a00003", "Firefox", "Checkout", [300, 200, 1280, 800])]);
        assert_eq!(find_again(&moved, &checkout).map(|t| t.logical_bounds()), Some([300, 200, 1280, 800]));

        let restarted = found(vec![window("0x4c00007", "firefox", "Checkout", [0, 0, 1280, 800]), window("0x4c0000a", "Firefox", "Docs", [0, 0, 1280, 800])]);
        assert_eq!(find_again(&restarted, &checkout).map(|t| t.id().to_owned()), Some("0x4c00007".into()));

        let reused = found(vec![window("0x2a00003", "Terminal", "zsh", [0, 0, 1280, 800])]);
        assert!(find_again(&reused, &checkout).is_none(), "the id now belongs to another app");
        let two = found(vec![window("0x1", "Firefox", "Checkout", [0, 0, 1280, 800]), window("0x2", "Firefox", "Checkout", [0, 0, 1280, 800])]);
        assert!(find_again(&two, &checkout).is_none(), "two windows of the same title could be either");
    }

    #[test]
    fn a_source_that_is_not_there_says_why() {
        let checkout = recorded_window("0x2a00003", "Firefox", "Checkout", (1280, 800));
        let closed = gone(&checkout, &found(vec![]), false);
        assert_eq!(closed.reason, Reason::WindowClosed);
        assert!(closed.message.contains("\"Firefox — Checkout\" (0x2a00003)"), "{}", closed.message);
        assert_eq!(gone(&checkout, &found(vec![]), true).reason, Reason::WindowMinimised);

        let monitor = Source { kind: SourceKind::Display, name: "HDMI-1".into(), width_px: 2560, height_px: 1440, scale: None, id: Some("HDMI-1".into()), app: None, title: None };
        let unplugged = gone(&monitor, &found(vec![]), false);
        assert_eq!(unplugged.reason, Reason::DisplayGone);
        assert!(unplugged.message.ends_with("Connected now: eDP-1"), "{}", unplugged.message);
        let untold = DiscoveredSources { notes: vec!["Windows cannot be listed because xprop is not installed.".into()], ..found(vec![]) };
        assert!(gone(&checkout, &untold, false).message.ends_with("check again. Windows cannot be listed because xprop is not installed"));
    }

    #[test]
    fn only_a_capture_of_a_named_display_or_window_can_be_checked() {
        let named = |kind, id: Option<&str>| Source { kind, name: "video.mp4".into(), width_px: 1, height_px: 1, scale: None, id: id.map(Into::into), app: None, title: None };
        assert_eq!(recorded(None).unwrap_err().reason, Reason::NoSource);
        assert!(recorded(Some(&named(SourceKind::File, None))).unwrap_err().message.contains("imported video (video.mp4)"));
        assert_eq!(recorded(Some(&named(SourceKind::Display, None))).unwrap_err().reason, Reason::NoSource);
        assert!(recorded(Some(&named(SourceKind::Window, Some("0x1")))).is_ok());
    }

    #[test]
    fn a_window_of_another_size_cannot_be_checked_but_a_moved_one_can() {
        let checkout = recorded_window("0x2a00003", "Firefox", "Checkout", (1280, 800));
        let target = |w| ResolvedTarget::Window(window("0x2a00003", "Firefox", "Checkout", w));
        assert!(same_size(&checkout, &target([500, 90, 1280, 800])).is_ok());
        let resized = same_size(&checkout, &target([0, 0, 1200, 800])).unwrap_err();
        assert_eq!(resized.reason, Reason::SizeChanged);
        assert!(resized.message.contains("is 1200x800 pixels now and was 1280x800"), "{}", resized.message);
    }

    #[test]
    fn a_window_above_the_area_covers_it_and_one_beside_it_does_not() {
        // A 1280x800 window at (100, 50), recorded into a 640x400 video: the area is a quarter of the window, top left.
        let browser = window("0xb", "Firefox", "Checkout", [100, 50, 1280, 800]);
        let area = on_screen(&browser, [0, 0, 320, 200], (640, 400));
        assert_eq!(area, [100, 50, 640, 400]);
        let terminal = window("0xa", "Terminal", "zsh", [700, 400, 600, 400]);
        let beside = window("0xa", "Terminal", "zsh", [740, 50, 600, 400]);
        let below = window("0xc", "Files", "Home", [0, 0, 800, 600]);
        assert_eq!(window_over(&found(vec![terminal.clone(), browser.clone(), below.clone()]), &browser, area).map(|w| w.id.as_str()), Some("0xa"));
        assert!(window_over(&found(vec![beside, browser.clone(), below.clone()]), &browser, area).is_none());
        assert!(window_over(&found(vec![browser.clone(), terminal]), &browser, area).is_none(), "a window under it does not cover it");
    }
}
