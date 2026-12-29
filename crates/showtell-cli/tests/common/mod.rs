//! What the tests of the commands and of the MCP server share.
//! Each test file uses only a part of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use showtell_core::bundle::{read_bundle, write_bundle_files};
use serde_json::Value;
use showtell_core::Manifest;

pub const WALK: &str = "01JFBFIXTUREWALKTHROUGH000";
pub const MEET: &str = "01JFBFIXTUREMEETING0000000";

pub struct Out {
    pub code: i32,
    pub out: String,
    pub err: String,
}

pub fn finish(mut c: Command) -> Out {
    let o = c.output().unwrap();
    Out { code: o.status.code().unwrap(), out: String::from_utf8(o.stdout).unwrap(), err: String::from_utf8(o.stderr).unwrap() }
}

/// A library of its own, holding copies of both fixtures, so that no test writes into the repo.
pub struct Lib(pub PathBuf);

impl Lib {
    pub fn new() -> Lib {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("showtell-query-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        for name in ["walkthrough.showtell", "meeting.showtell"] {
            copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles").join(name), &root.join(name));
        }
        Lib(root.canonicalize().unwrap())
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_showtell"));
        c.args(args).env("SHOWTELL_LIBRARY", &self.0).env("HOME", self.0.join("no-home"));
        c
    }

    pub fn run(&self, args: &[&str]) -> Out {
        finish(self.command(args))
    }

    pub fn add(&self, name: &str, edit: impl FnOnce(&mut Manifest)) {
        let (mut m, t) = read_bundle(&self.0.join("walkthrough.showtell")).unwrap();
        edit(&mut m);
        write_bundle_files(&self.0.join(name), &m, &t).unwrap();
    }

    /// Makes the fixture `name` a recording whose mic was not connected and whose transcription failed.
    pub fn without_words(&self, name: &str) {
        let dir = self.0.join(name);
        let (mut m, _) = read_bundle(&dir).unwrap();
        m.audio.tracks[0].missing = Some("the microphone \"USB Audio\" is not connected".into());
        m.transcript.error = Some("the speech model could not be loaded".into());
        for f in &mut m.frames {
            f.words = None;
        }
        write_bundle_files(&dir, &m, &showtell_core::Transcript::empty("und")).unwrap();
    }

    /// Adds a recording with a drawing of a kind that this version does not know, as a newer
    /// showtell might write.
    pub fn add_unreadable(&self, name: &str, edit: impl FnOnce(&mut Manifest)) {
        let folder = name.strip_suffix(".showtell").unwrap();
        self.add(folder, edit);
        let path = self.0.join(folder).join("manifest.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["annotations"][0]["kind"] = "hologram".into();
        std::fs::write(path, m.to_string()).unwrap();
        std::fs::rename(self.0.join(folder), self.0.join(name)).unwrap();
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        match e.file_name().to_str().unwrap() {
            ".cache" => {}
            name if e.path().is_dir() => copy(&e.path(), &to.join(name)),
            name => drop(std::fs::copy(e.path(), to.join(name)).unwrap()),
        }
    }
}

/// Clicks and the app in front, as processing writes them.
pub fn repro_steps(m: &mut showtell_core::Manifest) {
    use showtell_core::{MouseButton, Step};
    let some = |s: &str| Some(s.to_owned());
    m.steps = vec![
        Step::Focus { t: 0, app: "Firefox".into(), title: some("Login · Acme") },
        Step::Click { t: 7_120, button: MouseButton::Left, at: [1180, 36], app: some("Firefox"), title: some("Login · Acme") },
        Step::Focus { t: 12_000, app: "Terminal".into(), title: some("zsh") },
        Step::Click { t: 13_400, button: MouseButton::Right, at: [300, 420], app: some("Terminal"), title: some("zsh") },
    ];
}
