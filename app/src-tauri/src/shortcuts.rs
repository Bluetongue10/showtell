//! The global shortcuts the user can choose: reading, checking, showing and registering them.
//! `mac` picks the macOS rules and symbols, so both platforms' behaviour is tested on either.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

pub const MAC: bool = cfg!(target_os = "macos");

/// Each action a shortcut triggers, its label in the panel and its default.
pub const ACTIONS: [(&str, &str, &str); 6] = [
    ("toggle", "start/stop", "Ctrl+Alt+Shift+Space"),
    ("draw", "draw", "Ctrl+Alt+Shift+D"),
    ("pause", "pause", "Ctrl+Alt+Shift+P"),
    ("mark", "mark", "Ctrl+Alt+Shift+M"),
    ("overlay", "transcript", "Ctrl+Alt+Shift+T"),
    ("panel", "panel", "Ctrl+Alt+Shift+A"),
];

/// Modifier, macOS symbol, name elsewhere and in the settings file.
const MODIFIERS: [(Modifiers, &str, &str); 4] = [
    (Modifiers::CONTROL, "⌃", "Ctrl"),
    (Modifiers::ALT, "⌥", "Alt"),
    (Modifiers::SHIFT, "⇧", "Shift"),
    (Modifiers::SUPER, "⌘", "Super"),
];

/// Shortcut text by action, as saved in the settings file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shortcuts(BTreeMap<String, String>);

/// Why a set of shortcuts was not accepted, and which action to fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub action: &'static str,
    pub message: String,
}

/// One action as the panel and the transcript window show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub action: &'static str,
    pub label: &'static str,
    /// One keycap each, modifiers first.
    pub keys: Vec<String>,
    /// The same keys as text the user can edit.
    pub text: String,
    pub default: String,
    /// Set when the shortcut does not work right now.
    pub error: Option<String>,
}

impl Shortcuts {
    /// An action missing from the settings file has its default.
    fn text(&self, (action, _, default): (&'static str, &'static str, &'static str)) -> &str {
        self.0.get(action).map_or(default, String::as_str)
    }

    /// Accepts the set only when every shortcut is usable and no two match. Returns it in standard spelling.
    fn check(&self, mac: bool) -> Result<Shortcuts, Refusal> {
        let mut seen: Vec<(Shortcut, &str)> = Vec::new();
        let mut out = BTreeMap::new();
        for a in ACTIONS {
            let refuse = |message| Refusal { action: a.0, message };
            let shortcut = parse(self.text(a), mac).map_err(refuse)?;
            if let Some((_, label)) = seen.iter().find(|(s, _)| *s == shortcut) {
                return Err(refuse(format!("{} is already used for {label}.", show(shortcut, mac))));
            }
            seen.push((shortcut, a.1));
            out.insert(a.0.to_string(), show(shortcut, false));
        }
        Ok(Shortcuts(out))
    }
}

/// Reads modifiers and one key joined by "+", or the macOS symbols.
fn parse(text: &str, mac: bool) -> Result<Shortcut, String> {
    let split = MODIFIERS.iter().fold(text.to_string(), |t, (_, symbol, _)| t.replace(symbol, &format!("{symbol}+")));
    let (mut mods, mut key) = (Modifiers::empty(), None);
    for token in split.split('+').map(str::trim).filter(|t| !t.is_empty()) {
        let modifier = match token.to_lowercase().as_str() {
            "⌃" | "ctrl" | "control" => Modifiers::CONTROL,
            "⌥" | "alt" | "option" | "opt" => Modifiers::ALT,
            "⇧" | "shift" => Modifiers::SHIFT,
            "⌘" | "super" | "cmd" | "command" | "win" | "meta" => Modifiers::SUPER,
            _ if key.is_some() => return Err("Use one key with the modifiers.".into()),
            _ => {
                key = Some(token.parse::<Shortcut>().map_err(|_| format!("There is no key called {token}."))?.key);
                continue;
            }
        };
        mods |= modifier;
    }
    let Some(key) = key else {
        return Err(if mods.is_empty() { "Press or type a shortcut." } else { "Add a key to the modifiers." }.into());
    };
    let shortcut = Shortcut::new(Some(mods), key);
    // Option types symbols on a Mac, as Shift types capitals everywhere.
    let (enough, needed) = if mac {
        (Modifiers::CONTROL | Modifiers::SUPER, "⌃ or ⌘")
    } else {
        (Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER, "Ctrl, Alt or Super")
    };
    if !mods.intersects(enough) && !is_function_key(key) {
        return Err(format!("{} would get in the way of typing. Add {needed}.", show(shortcut, mac)));
    }
    Ok(shortcut)
}

fn is_function_key(key: Code) -> bool {
    key.to_string().strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
}

fn key_name(key: Code) -> String {
    let name = key.to_string();
    match name.as_str() {
        "Backquote" => "`",
        "Backslash" => "\\",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Comma" => ",",
        "Equal" => "=",
        "Minus" => "-",
        "Period" => ".",
        "Quote" => "'",
        "Semicolon" => ";",
        "Slash" => "/",
        "Escape" => "Esc",
        n => ["Key", "Digit", "Arrow"].iter().find_map(|p| n.strip_prefix(p)).unwrap_or(n),
    }
    .to_string()
}

fn keys(shortcut: Shortcut, mac: bool) -> Vec<String> {
    let held = MODIFIERS.iter().filter(|(m, _, _)| shortcut.mods.contains(*m));
    held.map(|(_, symbol, name)| if mac { symbol } else { name }.to_string()).chain([key_name(shortcut.key)]).collect()
}

/// `parse` reads this back, in either style.
fn show(shortcut: Shortcut, mac: bool) -> String {
    keys(shortcut, mac).join(if mac { "" } else { "+" })
}

/// Where shortcuts are registered: the operating system, or a fake in tests.
pub trait Registrar {
    fn register(&self, shortcut: Shortcut, action: &'static str) -> Result<(), String>;
    fn unregister(&self, shortcut: Shortcut);
}

/// What is registered now, and why any action is not.
#[derive(Default)]
pub struct Bindings {
    held: Vec<Shortcut>,
    failed: BTreeMap<&'static str, String>,
}

impl Bindings {
    pub const fn new() -> Self {
        Bindings { held: Vec::new(), failed: BTreeMap::new() }
    }

    /// One registered shortcut, if any is.
    pub fn any(&self) -> Option<Shortcut> {
        self.held.first().copied()
    }

    /// Lets every key press through, so the panel can record a combination that is in use.
    pub fn release(&mut self, os: &impl Registrar) {
        for shortcut in self.held.drain(..) {
            os.unregister(shortcut);
        }
    }

    /// Registers `shortcuts` in place of the current ones. An action that fails keeps its reason for `entries`.
    pub fn bind(&mut self, os: &impl Registrar, shortcuts: &Shortcuts, mac: bool) {
        self.release(os);
        self.failed.clear();
        for a in ACTIONS {
            let bound = parse(shortcuts.text(a), mac).and_then(|shortcut| {
                if self.held.contains(&shortcut) {
                    return Err(format!("{} is already used for another action.", show(shortcut, mac)));
                }
                os.register(shortcut, a.0).map_err(|e| {
                    eprintln!("showtell: {} shortcut: {e}", a.0);
                    format!("{} is not available. The system or another app may be using it.", show(shortcut, mac))
                })?;
                self.held.push(shortcut);
                Ok(())
            });
            if let Err(message) = bound {
                self.failed.insert(a.0, message);
            }
        }
    }

    /// Moves from `current` to `wanted` and returns what to save. When `wanted` is unusable, or the
    /// system refuses a shortcut that changed, `current` stays registered.
    pub fn change(&mut self, os: &impl Registrar, current: &Shortcuts, wanted: &Shortcuts, mac: bool) -> Result<Shortcuts, Refusal> {
        let wanted = wanted.check(mac)?;
        self.bind(os, &wanted, mac);
        for a in ACTIONS.into_iter().filter(|a| current.text(*a) != wanted.text(*a)) {
            if let Some(message) = self.failed.get(a.0).cloned() {
                self.bind(os, current, mac);
                return Err(Refusal { action: a.0, message });
            }
        }
        Ok(wanted)
    }

    pub fn entries(&self, shortcuts: &Shortcuts, mac: bool) -> Vec<Entry> {
        let shown = |text: &str| parse(text, mac).map_or_else(|_| text.to_string(), |s| show(s, mac));
        ACTIONS
            .into_iter()
            .map(|a| {
                let text = shortcuts.text(a);
                Entry {
                    action: a.0,
                    label: a.1,
                    keys: parse(text, mac).map_or_else(|_| vec![text.to_string()], |s| keys(s, mac)),
                    text: shown(text),
                    default: shown(a.2),
                    error: self.failed.get(a.0).cloned(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Registers like the OS does: one owner per combination, with some already taken by other apps.
    #[derive(Default)]
    struct FakeOs {
        taken: RefCell<Vec<Shortcut>>,
        ours: RefCell<Vec<(Shortcut, &'static str)>>,
    }

    impl FakeOs {
        fn with_taken(text: &str) -> Self {
            FakeOs { taken: RefCell::new(vec![parse(text, false).unwrap()]), ..Default::default() }
        }
        fn press(&self, text: &str) -> Option<&'static str> {
            let pressed = parse(text, false).unwrap();
            self.ours.borrow().iter().find(|(s, _)| *s == pressed).map(|(_, action)| *action)
        }
    }

    impl Registrar for FakeOs {
        fn register(&self, shortcut: Shortcut, action: &'static str) -> Result<(), String> {
            if self.taken.borrow().contains(&shortcut) || self.ours.borrow().iter().any(|(s, _)| *s == shortcut) {
                return Err("already registered".into());
            }
            self.ours.borrow_mut().push((shortcut, action));
            Ok(())
        }
        fn unregister(&self, shortcut: Shortcut) {
            self.ours.borrow_mut().retain(|(s, _)| *s != shortcut);
        }
    }

    fn with(changes: &[(&str, &str)]) -> Shortcuts {
        Shortcuts(changes.iter().map(|(a, t)| (a.to_string(), t.to_string())).collect())
    }

    fn started(os: &FakeOs, shortcuts: &Shortcuts) -> Bindings {
        let mut b = Bindings::new();
        b.bind(os, shortcuts, false);
        b
    }

    #[test]
    fn defaults_are_the_original_chord() {
        let os = FakeOs::default();
        let b = started(&os, &Shortcuts::default());
        for (key, action) in [("Space", "toggle"), ("D", "draw"), ("P", "pause"), ("M", "mark"), ("T", "overlay"), ("A", "panel")] {
            assert_eq!(os.press(&format!("Ctrl+Alt+Shift+{key}")), Some(action));
        }
        assert!(b.failed.is_empty());
    }

    #[test]
    fn every_spelling_reads_back_the_same() {
        for (text, linux, mac) in [
            ("ctrl + alt+SHIFT+d", "Ctrl+Alt+Shift+D", "⌃⌥⇧D"),
            ("Control+Option+Shift+KeyD", "Ctrl+Alt+Shift+D", "⌃⌥⇧D"),
            ("⌃⌥⇧Space", "Ctrl+Alt+Shift+Space", "⌃⌥⇧Space"),
            ("Shift+Cmd+Digit4", "Shift+Super+4", "⇧⌘4"),
            ("Ctrl+ArrowUp", "Ctrl+Up", "⌃Up"),
            ("Ctrl+Escape", "Ctrl+Esc", "⌃Esc"),
            ("Ctrl+Minus", "Ctrl+-", "⌃-"),
            ("Ctrl+Backslash", "Ctrl+\\", "⌃\\"),
            ("F9", "F9", "F9"),
        ] {
            let s = parse(text, false).unwrap();
            assert_eq!((show(s, false).as_str(), show(s, true).as_str()), (linux, mac), "{text}");
            assert_eq!(parse(linux, false), Ok(s));
            assert_eq!(parse(mac, true), Ok(s));
        }
        assert_eq!(keys(parse("Ctrl+Alt+Super+K", false).unwrap(), false), ["Ctrl", "Alt", "Super", "K"]);
        assert_eq!(keys(parse("Ctrl+Alt+Super+K", true).unwrap(), true), ["⌃", "⌥", "⌘", "K"]);
    }

    #[test]
    fn refuses_what_cannot_be_a_global_shortcut() {
        for (text, why) in [
            ("", "Press or type a shortcut."),
            ("Ctrl+Alt", "Add a key to the modifiers."),
            ("Ctrl+A+B", "Use one key with the modifiers."),
            ("Ctrl+Banana", "There is no key called Banana."),
            ("D", "D would get in the way of typing. Add Ctrl, Alt or Super."),
            ("Shift+D", "Shift+D would get in the way of typing. Add Ctrl, Alt or Super."),
            ("Space", "Space would get in the way of typing. Add Ctrl, Alt or Super."),
        ] {
            assert_eq!(parse(text, false), Err(why.to_string()), "{text}");
        }
        assert!(parse("Alt+D", false).is_ok());
        assert_eq!(parse("⌥D", true), Err("⌥D would get in the way of typing. Add ⌃ or ⌘.".to_string()));
        assert!(parse("⌘D", true).is_ok());
    }

    #[test]
    fn refuses_one_combination_for_two_actions() {
        let os = FakeOs::default();
        let mut b = started(&os, &Shortcuts::default());
        // Spelled differently, and matching a default that the set does not mention.
        let refused = b.change(&os, &Shortcuts::default(), &with(&[("mark", "shift+option+control+d")]), false);
        assert_eq!(refused, Err(Refusal { action: "mark", message: "Ctrl+Alt+Shift+D is already used for draw.".into() }));
        assert_eq!(os.press("Ctrl+Alt+Shift+M"), Some("mark"));
    }

    #[test]
    fn a_change_works_at_once_and_frees_the_old_keys() {
        let os = FakeOs::default();
        let mut b = started(&os, &Shortcuts::default());
        // Draw and mark trade places while pause moves elsewhere.
        let wanted = with(&[("draw", "Ctrl+Alt+Shift+M"), ("mark", "Ctrl+Alt+Shift+D"), ("pause", "super+f8")]);
        let saved = b.change(&os, &Shortcuts::default(), &wanted, false).unwrap();
        assert_eq!(os.press("Ctrl+Alt+Shift+M"), Some("draw"));
        assert_eq!(os.press("Ctrl+Alt+Shift+D"), Some("mark"));
        assert_eq!(os.press("Super+F8"), Some("pause"));
        assert_eq!(os.press("Ctrl+Alt+Shift+P"), None);
        assert_eq!(os.ours.borrow().len(), 6);
        assert_eq!(saved.0["pause"], "Super+F8");

        b.change(&os, &saved, &Shortcuts::default(), false).unwrap();
        assert_eq!(os.press("Ctrl+Alt+Shift+P"), Some("pause"));
        assert_eq!(os.press("Super+F8"), None);
    }

    #[test]
    fn a_taken_combination_is_refused_and_the_old_one_keeps_working() {
        let os = FakeOs::with_taken("Ctrl+Alt+K");
        let mut b = started(&os, &Shortcuts::default());
        let refused = b.change(&os, &Shortcuts::default(), &with(&[("toggle", "F9"), ("draw", "Ctrl+Alt+K")]), false).unwrap_err();
        assert_eq!(refused.action, "draw");
        assert_eq!(refused.message, "Ctrl+Alt+K is not available. The system or another app may be using it.");
        assert_eq!(os.press("Ctrl+Alt+Shift+D"), Some("draw"));
        assert_eq!(os.press("Ctrl+Alt+Shift+Space"), Some("toggle"));
        assert_eq!(os.press("F9"), None);
        assert!(b.failed.is_empty());
    }

    #[test]
    fn a_shortcut_taken_at_startup_is_shown_and_does_not_block_other_changes() {
        let os = FakeOs::with_taken("Ctrl+Alt+Shift+A");
        let mut b = started(&os, &Shortcuts::default());
        let error = |b: &Bindings, s: &Shortcuts| b.entries(s, false).into_iter().find(|e| e.action == "panel").unwrap().error;
        assert!(error(&b, &Shortcuts::default()).unwrap().starts_with("Ctrl+Alt+Shift+A is not available."));
        let saved = b.change(&os, &Shortcuts::default(), &with(&[("mark", "F9")]), false).unwrap();
        assert_eq!(os.press("F9"), Some("mark"));
        assert!(error(&b, &saved).is_some());

        os.taken.borrow_mut().clear();
        b.bind(&os, &saved, false);
        assert_eq!(error(&b, &saved), None);
    }

    #[test]
    fn a_bad_settings_file_still_registers_the_rest() {
        let os = FakeOs::default();
        let file = with(&[("draw", "D"), ("mark", "Ctrl+Alt+Shift+P")]);
        let b = started(&os, &file);
        assert_eq!(os.ours.borrow().len(), 4);
        let entries = b.entries(&file, false);
        assert_eq!((entries[1].text.as_str(), entries[1].error.is_some()), ("D", true));
        assert!(entries[3].error.as_ref().unwrap().contains("already used"));
    }

    #[test]
    fn releasing_for_the_recorder_lets_keys_through_until_bound_again() {
        let os = FakeOs::default();
        let mut b = started(&os, &Shortcuts::default());
        b.release(&os);
        assert_eq!(os.press("Ctrl+Alt+Shift+D"), None);
        b.bind(&os, &Shortcuts::default(), false);
        assert_eq!(os.press("Ctrl+Alt+Shift+D"), Some("draw"));
    }
}
