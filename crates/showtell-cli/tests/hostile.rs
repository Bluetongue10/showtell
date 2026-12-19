//! Bundles made to reach files outside their own folder.

mod common;

use common::Lib;
use serde_json::{json, Value};

/// Changes one field of the walkthrough's manifest, named by a JSON pointer.
fn set(lib: &Lib, field: &str, value: Value) {
    let path = lib.0.join("walkthrough.showtell/manifest.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    *m.pointer_mut(field).unwrap() = value;
    std::fs::write(path, m.to_string()).unwrap();
}

fn attach(lib: &Lib) -> common::Out {
    let vtt = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/transcripts/demo.srt");
    lib.run(&["attach", lib.0.join("walkthrough.showtell").to_str().unwrap(), vtt])
}

#[test]
fn attach_writes_only_inside_the_bundle() {
    for field in ["/readme", "/transcript/file"] {
        let lib = Lib::new();
        let bashrc = lib.0.join("dot_bashrc");
        // What the transcript field names has to parse as a transcript to get as far as the write.
        let mine = std::fs::read_to_string(lib.0.join("walkthrough.showtell/transcript.json")).unwrap();
        std::fs::write(&bashrc, &mine).unwrap();
        for outside in ["../dot_bashrc", bashrc.to_str().unwrap()] {
            set(&lib, field, json!(outside));
            let o = attach(&lib);
            assert!(std::fs::read_to_string(&bashrc).unwrap() == mine, "{field} {outside} was overwritten");
            assert!(o.code != 0 && o.err.contains("points outside the bundle"), "{field} is {outside}: {}", o.err);
            assert!(!lib.0.join("walkthrough.showtell/imports").exists(), "nothing is written at all");
        }
    }
    assert_eq!(attach(&Lib::new()).code, 0);
}
