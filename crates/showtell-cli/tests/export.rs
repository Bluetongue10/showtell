//! `showtell export`: a recording's drawing requests as Markdown for a GitHub issue or a pull request comment.

mod common;

use std::path::{Path, PathBuf};

use common::{repro_steps, Lib, MEET, WALK};
use serde_json::Value;
use showtell_core::bundle::{read_bundle, write_bundle_files};

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", path.as_ref().display()))
}

/// The targets of the Markdown pictures and links in `body`.
fn links(body: &str) -> Vec<&str> {
    body.split("](").skip(1).map(|rest| &rest[..rest.find(')').unwrap()]).collect()
}

/// The walkthrough as processing makes it now: each frame with drawings or a mark has a close-up. Its bytes
/// name it, so that a copy can be told from the frame.
fn with_close_ups(lib: &Lib) {
    let dir = lib.0.join("walkthrough.showtell");
    let (mut m, t) = read_bundle(&dir).unwrap();
    for f in m.frames.iter_mut().filter(|f| !f.annotations.is_empty()) {
        let file = format!("frames/{}.crop.png", f.annotations[0]);
        std::fs::write(dir.join(&file), format!("close-up of {}", f.annotations[0])).unwrap();
        (f.crop, f.crop_file) = (Some([1048, 0, 232, 126]), Some(file));
    }
    write_bundle_files(&dir, &m, &t).unwrap();
}

#[test]
fn a_recording_without_words_says_why_in_the_issue() {
    let lib = Lib::new();
    lib.without_words("walkthrough.showtell");
    let o = lib.run(&["export", WALK, "--gh-issue", "--out", "-"]);
    assert_eq!(o.code, 0, "{}", o.err);
    let said = "\nNo mic audio: the microphone \"USB Audio\" is not connected.\n\nNo transcript: transcription failed (the speech model could not be loaded). Processing the recording again fills it in.\n\n### Request 1, 0:05";
    assert!(o.out.contains(said), "{}", o.out);
    assert!(o.out.contains("Said: nothing within 2 s"), "{}", o.out);
}

#[test]
fn markdown_has_each_request_with_its_words_and_a_picture_beside_it() {
    let lib = Lib::new();
    let out = lib.0.join("for the issue");
    let o = lib.run(&["export", WALK, "--markdown", "--out", out.to_str().unwrap()]);
    assert_eq!((o.code, o.out.as_str()), (0, format!("wrote {} with 4 requests, and a picture of each beside it\n", out.join("issue.md").display()).as_str()), "{}", o.err);
    let body = read(out.join("issue.md"));
    let heads: Vec<&str> = body.lines().filter(|l| l.starts_with("### Request")).collect();
    assert_eq!(heads, ["### Request 1, 0:05", "### Request 2, 0:09", "### Request 3, 0:14", "### Request 4, 0:19"]);
    assert!(body.starts_with("From the showtell recording **Login button misaligned on narrow windows** (`01JFBFIXTUREWALKTHROUGH000`)"), "{body}");
    assert!(body.contains("### Request 1, 0:05\n\nDrew: box a1 at (1112, 10), 136x52\n\nSaid:\n\n- 0:02 You: \"window. Look at the top right corner of the header. The login button\"\n"), "{body}");
    assert!(body.contains("- 0:07 You: \"button slides under the search field when the window gets narrow.\""), "{body}");
    assert!(body.contains("Drew: spotlight a3 around (150, 590), 980x68; ink a4 (highlighter) over (170, 650), 400x14"), "{body}");

    // This recording was made before close-ups were kept, so each request has its whole frame.
    let pictures = links(&body);
    assert_eq!(pictures, ["request-1.png", "request-2.png", "request-3.png", "request-4.png"]);
    for (link, frame) in pictures.iter().zip(["f02", "f03", "f04", "f05"]) {
        let copy = out.join(link);
        assert!(copy.is_file(), "{link} resolves beside issue.md");
        assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(lib.0.join(format!("walkthrough.showtell/frames/{frame}.png"))).unwrap());
    }
    assert!(body.contains("![Request 1: the whole frame](request-1.png)"), "{body}");

    // Again, into the same folder, gives the same files.
    assert_eq!(lib.run(&["export", WALK, "--markdown", "--out", out.to_str().unwrap()]).code, 0);
    assert_eq!(read(out.join("issue.md")), body);
}

#[test]
fn markdown_shows_the_close_ups_the_recording_kept() {
    let lib = Lib::new();
    with_close_ups(&lib);
    let mut c = lib.command(&["export", "latest", "--markdown", "--json"]);
    c.current_dir(&lib.0);
    let o = common::finish(c);
    assert_eq!(o.code, 0, "{}", o.err);
    let v: Value = serde_json::from_str(&o.out).unwrap();
    // Without --out, the folder is named for the recording's, in the folder the command runs in.
    let (dir, issue) = (lib.0.join("walkthrough-issue"), PathBuf::from(v["path"].as_str().unwrap()));
    assert_eq!(issue, dir.join("issue.md"));
    assert_eq!((&v["id"], &v["requests"], &v["body"]), (&WALK.into(), &4.into(), &read(&issue).into()));
    let pictures: Vec<PathBuf> = v["pictures"].as_array().unwrap().iter().map(|p| p.as_str().unwrap().into()).collect();
    assert_eq!(pictures.len(), 4);
    for (picture, id) in pictures.iter().zip(["a1", "m1", "a2", "a3"]) {
        assert_eq!(read(picture), format!("close-up of {id}"), "{}", picture.display());
    }
    let body = read(&issue);
    assert!(body.contains("![Request 2: close-up of what it points at](request-2.png)"), "{body}");
    assert!(links(&body).iter().all(|l| dir.join(l).is_file()));
}

#[cfg(unix)]
#[test]
fn gh_issue_writes_the_body_and_prints_the_command_and_never_runs_gh() {
    use std::os::unix::fs::PermissionsExt;

    let lib = Lib::new();
    with_close_ups(&lib);
    // A `gh` first on PATH that leaves a mark if anything runs it.
    let (bin, ran) = (lib.0.join("bin"), lib.0.join("gh-ran"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("gh"), format!("#!/bin/sh\necho \"$@\" > '{}'\nexit 1\n", ran.display())).unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let export = |args: &[&str]| {
        let mut c = lib.command(&[&["export"], args].concat());
        c.env("PATH", &path);
        common::finish(c)
    };

    let file = lib.0.join("my issue.md");
    let o = export(&[WALK, "--gh-issue", "--out", file.to_str().unwrap()]);
    assert_eq!(o.code, 0, "{}", o.err);
    let frames = lib.0.join("walkthrough.showtell/frames");
    let expected = format!(
        "wrote {f}\nTo open the issue, run:\n  gh issue create --title 'Login button misaligned on narrow windows' --body-file '{f}'\n\
         gh cannot upload pictures. Open the new issue, choose Edit, and drag each of these onto the line in the body that names it:\n{}",
        ["a1", "m1", "a2", "a3"].map(|id| format!("  {}\n", frames.join(format!("{id}.crop.png")).display())).concat(),
        f = file.display(),
    );
    assert_eq!(o.out, expected);
    let body = read(&file);
    assert!(body.contains("### Request 1, 0:05\n") && body.contains("<!-- Request 1: drag a1.crop.png here, close-up of what it points at -->"), "{body}");
    assert!(links(&body).is_empty() && !body.contains(lib.0.to_str().unwrap()), "no link that cannot work in an issue, and no path of this computer: {body}");

    // With -, the body is all that goes to stdout, and how to post it goes to the screen.
    let o = export(&["walkthrough", "--gh-issue", "--out", "-"]);
    assert_eq!((o.code, &o.out), (0, &body));
    assert!(o.err.contains("pipe the body into:\n  gh issue create --title 'Login button misaligned on narrow windows' --body-file -\n"), "{}", o.err);
    let v: Value = serde_json::from_str(&export(&[lib.0.join("walkthrough.showtell").to_str().unwrap(), "--gh-issue", "--out", "-", "--json"]).out).unwrap();
    assert_eq!((&v["path"], &v["body"], &v["command"]), (&Value::Null, &body.clone().into(), &"gh issue create --title 'Login button misaligned on narrow windows' --body-file -".into()));

    assert!(!ran.exists(), "export ran gh: {}", std::fs::read_to_string(&ran).unwrap_or_default());
}

#[test]
fn export_takes_the_usual_recordings_and_gives_the_usual_exit_codes() {
    let lib = Lib::new();
    let out = |name: &str| lib.0.join(name).to_str().unwrap().to_owned();
    // An id, its start, a folder name and a path.
    for (n, recording) in [MEET, "01JFBFIXTUREM", "meeting.showtell", &out("meeting.showtell")].into_iter().enumerate() {
        let o = lib.run(&["export", recording, "--markdown", "--out", &out(&format!("m{n}"))]);
        assert_eq!(o.code, 0, "{recording}: {}", o.err);
        assert!(read(lib.0.join(format!("m{n}/issue.md"))).contains("### Request 3, 0:23"));
    }
    let code = |args: &[&str]| lib.run(&[&["export"], args].concat()).code;
    assert_eq!(code(&["nothing-like-it", "--markdown", "--out", &out("x")]), 1);
    assert_eq!(code(&["walkthrough@a1", "--gh-issue", "--out", &out("x.md")]), 2, "a moment is not a recording");
    assert_eq!(code(&["walkthrough", "--markdown", "--out", "-"]), 2, "the pictures need a folder");
    assert_eq!(code(&["walkthrough", "--markdown", "--gh-issue"]), 2);
    assert_eq!(code(&["walkthrough"]), 2);
    lib.add_unreadable("broken.showtell", |m| m.id = "01JFBFIXTUREBROKEN00000000".into());
    assert_eq!(code(&["broken.showtell", "--markdown", "--out", &out("x")]), 3);
    assert!(!lib.0.join("x").exists() && !lib.0.join("x.md").exists(), "nothing is written for a failed export");
}

#[test]
fn words_from_the_recording_are_never_markup() {
    let lib = Lib::new();
    let dir = lib.0.join("walkthrough.showtell");
    let (mut m, mut t) = read_bundle(&dir).unwrap();
    m.title = "<!-- hide --> *all* of [it](https://example.com)".into();
    for w in t.words.iter_mut().filter(|w| w.text == "login") {
        w.text = "`rm -rf` <img src=x>".into();
    }
    for a in &mut m.annotations {
        if let showtell_core::Annotation::Mark { label: Some(label), .. } = a {
            *label = "_mine_ ~gone~".into();
        }
    }
    write_bundle_files(&dir, &m, &t).unwrap();
    let o = lib.run(&["export", WALK, "--gh-issue", "--out", "-"]);
    assert_eq!(o.code, 0, "{}", o.err);
    assert!(o.out.starts_with(r"From the showtell recording **\<!-- hide --\> \*all\* of \[it\](https://example.com)**"), "{}", o.out);
    assert!(o.out.contains(r"The \`rm -rf\` \<img src=x\> button"), "{}", o.out);
    assert!(o.out.contains(r#"Drew: mark m1 "\_mine\_ \~gone\~" at (1180, 36)"#), "{}", o.out);
}

#[test]
fn an_issue_lists_the_clicks_and_the_app_in_front_as_steps_to_reproduce() {
    let lib = Lib::new();
    lib.add("steps.showtell", |m| {
        m.id = "STEPS".into();
        repro_steps(m);
        m.steps.push(showtell_core::Step::Focus { t: 14_000, app: "Code".into(), title: Some("*main* [draft] <b>".into()) });
    });
    let body = lib.run(&["export", "STEPS", "--gh-issue", "--out", "-"]).out;
    let steps = body.split("### Steps to reproduce\n\n").nth(1).unwrap().split("\n### Request 1").next().unwrap();
    assert_eq!(
        steps,
        "The app in front and each click, at its time into the recording. Positions are pixels of the video.\n\n\
         - 0:00 in front: Firefox, \"Login · Acme\"\n\
         - 0:07 clicked (1180, 36) in Firefox, \"Login · Acme\"\n\
         - 0:12 in front: Terminal, \"zsh\"\n\
         - 0:13 right-clicked (300, 420) in Terminal, \"zsh\"\n\
         - 0:14 in front: Code, \"\\*main\\* \\[draft\\] \\<b\\>\"\n",
        "a window title is text, never markup"
    );
    assert!(!lib.run(&["export", WALK, "--gh-issue", "--out", "-"]).out.contains("Steps to reproduce"), "a recording without steps has none");
}
