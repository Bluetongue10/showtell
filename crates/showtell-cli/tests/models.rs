//! `showtell models`, run as the program in a home of its own, so nothing touches the real settings or models.
#![cfg(unix)]

mod common;

use common::{finish, Out};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

struct Home(PathBuf);

impl Home {
    fn new() -> Home {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("showtell-models-cli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(root.join("home")).unwrap();
        Home(root.canonicalize().unwrap())
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_showtell"));
        c.args(args)
            .current_dir(&self.0)
            .env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env_remove("SHOWTELL_MODEL");
        c
    }

    /// Where showtell keeps its settings and models: `~/Library/Application Support/showtell` on macOS,
    /// the XDG folders elsewhere.
    fn config(&self) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.0.join("home/Library/Application Support/showtell")
        } else {
            self.0.join("config/showtell")
        }
    }

    fn data(&self) -> PathBuf {
        if cfg!(target_os = "macos") {
            self.0.join("home/Library/Application Support/showtell")
        } else {
            self.0.join("data/showtell")
        }
    }

    fn run(&self, args: &[&str]) -> Out {
        finish(self.command(args))
    }

    fn json(&self) -> Value {
        let o = self.run(&["models", "list", "--json"]);
        assert_eq!(o.code, 0, "{}", o.err);
        serde_json::from_str(&o.out).unwrap()
    }

    /// A file that passes for a model.
    fn gguf(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, b"GGUF\x03\0\0\0 not really weights").unwrap();
        p
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ids(v: &Value) -> Vec<&str> {
    v["models"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect()
}

fn model<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["models"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("no {id} in {v}"))
}

#[test]
fn a_fresh_home_uses_the_english_only_default_and_lists_the_catalog() {
    let h = Home::new();
    let v = h.json();
    assert_eq!(v["selected"], "parakeet-tdt-0.6b-v2");
    assert_eq!(v["override"], Value::Null);
    assert_eq!(ids(&v), ["parakeet-tdt-0.6b-v2", "parakeet-tdt-0.6b-v3", "parakeet-tdt_ctc-110m"]);
    let d = model(&v, "parakeet-tdt-0.6b-v2");
    assert_eq!((d["scope"].as_str(), d["default"].as_bool(), d["selected"].as_bool(), d["status"].as_str(), d["license"].as_str()), (Some("english"), Some(true), Some(true), Some("download"), Some("CC-BY-4.0")));
    assert_eq!(model(&v, "parakeet-tdt-0.6b-v3")["scope"], "multilingual");
    assert!(d["origin"].as_str().unwrap().starts_with("https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf/resolve/"));

    let o = h.run(&["models", "list"]);
    assert_eq!(o.code, 0, "{}", o.err);
    let first = o.out.lines().next().unwrap();
    assert!(first.starts_with("* parakeet-tdt-0.6b-v2") && first.contains("English only") && first.contains("730 MB") && first.contains("downloads on first use") && first.contains("(default)"), "{first}");
    assert!(o.out.contains("  parakeet-tdt-0.6b-v3") && o.out.contains("Multilingual"), "{}", o.out);
    assert!(o.out.contains("showtell models use <id>"), "{}", o.out);
    assert!(!h.config().join("models.json").exists(), "looking changes nothing");
}

#[test]
fn use_switches_for_every_later_process_and_says_what_it_means() {
    let h = Home::new();
    let o = h.run(&["models", "use", "parakeet-tdt-0.6b-v3"]);
    assert_eq!((o.code, o.out.as_str()), (0, "using parakeet-tdt-0.6b-v3 (downloads on first use)\n"), "{}", o.err);
    let v = h.json();
    assert_eq!(v["selected"], "parakeet-tdt-0.6b-v3");
    assert_eq!(model(&v, "parakeet-tdt-0.6b-v3")["selected"], true);
    assert_eq!(model(&v, "parakeet-tdt-0.6b-v2")["selected"], false);
    assert!(h.config().join("models.json").is_file());

    let o = h.run(&["models", "use", "nope"]);
    assert_eq!(o.code, 1);
    assert!(o.err.contains("error: no model with the id nope"), "{}", o.err);
    assert_eq!(h.json()["selected"], "parakeet-tdt-0.6b-v3", "a refused choice changes nothing");

    let o = h.run(&["models", "use", "parakeet-tdt_ctc-110m", "--json"]);
    let e: Value = serde_json::from_str(&o.out).unwrap();
    assert_eq!((e["id"].as_str(), e["selected"].as_bool(), e["scope"].as_str()), (Some("parakeet-tdt_ctc-110m"), Some(true), Some("english")));
}

#[test]
fn a_file_of_your_own_is_added_chosen_and_removed_and_the_file_stays() {
    let h = Home::new();
    let file = h.gguf("my-voice.gguf");
    let o = h.run(&["models", "add", file.to_str().unwrap(), "--label", "My voice", "--note", "my fine-tune"]);
    assert_eq!((o.code, o.out.as_str()), (0, "added my-voice (English only, on this computer)\n"), "{}", o.err);
    let v = h.json();
    assert_eq!(v["selected"], "parakeet-tdt-0.6b-v2", "adding does not switch");
    let m = model(&v, "my-voice");
    assert_eq!((m["name"].as_str(), m["builtin"].as_bool(), m["languages"].as_str(), m["status"].as_str(), m["origin"].as_str()), (Some("My voice"), Some(false), Some("my fine-tune"), Some("ready"), file.to_str()));

    let human = h.run(&["models", "list"]).out;
    assert!(human.lines().any(|l| l.contains("my-voice") && l.contains("(yours)") && l.contains("on this computer")), "{human}");

    assert_eq!(h.run(&["models", "use", "my-voice"]).code, 0);
    assert_eq!(h.json()["selected"], "my-voice");
    let o = h.run(&["models", "remove", "my-voice"]);
    assert_eq!((o.code, o.out.as_str()), (0, "removed my-voice\n"), "{}", o.err);
    assert!(file.is_file(), "the file you pointed to is never deleted");
    let v = h.json();
    assert_eq!(v["selected"], "parakeet-tdt-0.6b-v2", "removing the model in use goes back to the default");
    assert_eq!(ids(&v).len(), 3);
}

#[test]
fn a_download_is_added_with_its_language_and_checksum_and_can_be_chosen_in_one_step() {
    let h = Home::new();
    let sum = "ab".repeat(32);
    let o = h.run(&[
        "models", "add", "https://example.com/models/german.gguf", "--label", "German dictation", "--id", "german-v1", "--language", "multilingual", "--note", "German only", "--sha256", &sum, "--use", "--json",
    ]);
    assert_eq!(o.code, 0, "{}", o.err);
    let e: Value = serde_json::from_str(&o.out).unwrap();
    assert_eq!((e["id"].as_str(), e["scope"].as_str(), e["selected"].as_bool(), e["status"].as_str()), (Some("german-v1"), Some("multilingual"), Some(true), Some("download")));
    let stored: Value = serde_json::from_slice(&std::fs::read(h.config().join("models.json")).unwrap()).unwrap();
    assert_eq!(stored["selected"], "german-v1");
    assert_eq!(stored["custom"][0]["source"], serde_json::json!({ "kind": "url", "url": "https://example.com/models/german.gguf", "sha256": sum }));
    // Where the download will go is in showtell's own folder.
    assert_eq!(e["path"].as_str().map(PathBuf::from), Some(h.data().join("models/custom/german-v1.gguf")), "{e}");
    let o = h.run(&["models", "remove", "german-v1"]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert_eq!(h.json()["selected"], "parakeet-tdt-0.6b-v2");
}

#[test]
fn a_relative_path_means_the_file_beside_you() {
    let h = Home::new();
    h.gguf("here.gguf");
    let o = h.run(&["models", "add", "here.gguf", "--label", "Here"]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert_eq!(model(&h.json(), "here")["origin"], h.0.join("here.gguf").to_str().unwrap());
}

#[test]
fn bad_additions_fail_with_the_reason_and_save_nothing() {
    let h = Home::new();
    let text = h.0.join("notes.txt");
    std::fs::write(&text, "hello").unwrap();
    let good = h.gguf("a.gguf");
    let cases: Vec<(Vec<&str>, i32, &str)> = vec![
        (vec!["models", "add", "http://example.com/m.gguf", "--label", "A"], 1, "downloads must use https://"),
        (vec!["models", "add", "/no/such/file.gguf", "--label", "A"], 1, "does not exist"),
        (vec!["models", "add", text.to_str().unwrap(), "--label", "A"], 1, "is not a GGUF file"),
        (vec!["models", "add", good.to_str().unwrap(), "--label", "  "], 1, "give the model a label"),
        (vec!["models", "add", good.to_str().unwrap(), "--label", "A", "--id", "Bad Id"], 1, "an id is up to 64"),
        (vec!["models", "add", good.to_str().unwrap(), "--label", "A", "--id", "parakeet-tdt-0.6b-v2"], 1, "exists already"),
        (vec!["models", "add", good.to_str().unwrap(), "--label", "A", "--sha256", "abc"], 1, "64 hexadecimal"),
        (vec!["models", "add", good.to_str().unwrap(), "--label", "A", "--language", "klingon"], 2, "invalid value"),
        (vec!["models", "add", good.to_str().unwrap()], 2, "--label"),
        (vec!["models", "remove", "parakeet-tdt-0.6b-v2"], 1, "comes with showtell"),
        (vec!["models", "remove", "ghost"], 1, "no model of yours"),
    ];
    for (args, code, why) in cases {
        let o = h.run(&args);
        assert_eq!(o.code, code, "{args:?}: {}", o.err);
        assert!(o.err.contains(why), "{args:?}: {}", o.err);
        assert_eq!(o.out, "", "{args:?}");
    }
    assert_eq!(ids(&h.json()).len(), 3);
    assert!(!Path::new(&h.config().join("models.json")).exists());
}

#[test]
fn showtell_model_is_an_explicit_file_and_the_commands_say_so() {
    let h = Home::new();
    let file = h.gguf("explicit.gguf");
    let run = |args: &[&str]| {
        let mut c = h.command(args);
        c.env("SHOWTELL_MODEL", &file);
        finish(c)
    };
    let o = run(&["models", "list", "--json"]);
    let v: Value = serde_json::from_str(&o.out).unwrap();
    assert_eq!(v["override"], file.to_str().unwrap());
    assert_eq!(v["selected"], "parakeet-tdt-0.6b-v2");
    let o = run(&["models", "list"]);
    assert!(o.out.contains(&format!("SHOWTELL_MODEL is set, so {} transcribes", file.display())), "{}", o.out);
    let o = run(&["models", "use", "parakeet-tdt-0.6b-v3"]);
    assert_eq!(o.code, 0);
    assert!(o.err.contains("note: SHOWTELL_MODEL is set"), "{}", o.err);
    assert_eq!(h.json()["selected"], "parakeet-tdt-0.6b-v3", "the choice is saved for when it is unset");
}

#[test]
fn help_explains_each_command() {
    let h = Home::new();
    let top = h.run(&["models", "--help"]);
    assert_eq!(top.code, 0);
    for want in ["list", "use", "add", "remove"] {
        assert!(top.out.contains(want), "{}", top.out);
    }
    let add = h.run(&["models", "add", "--help"]).out;
    for want in ["--label", "--id", "--language", "english", "multilingual", "--note", "--sha256", "--use", "https://", "GGUF"] {
        assert!(add.contains(want), "{want} in {add}");
    }
    assert!(h.run(&["--help"]).out.contains("models"), "the top-level help lists it");
}
