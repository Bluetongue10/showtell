//! The read commands, run as an agent runs them: text on stdout, reasons on stderr, an exit code.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::Value;
use showtell_core::bundle::{read_bundle, write_bundle_files};
use showtell_core::{Manifest, Segment};

const WALK: &str = "01JFBFIXTUREWALKTHROUGH000";
const MEET: &str = "01JFBFIXTUREMEETING0000000";

/// A library of its own, holding copies of both fixtures, so that no test writes into the repo.
struct Lib(PathBuf);

struct Out {
    code: i32,
    out: String,
    err: String,
}

impl Lib {
    fn new() -> Lib {
        static N: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("showtell-query-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        for name in ["walkthrough.showtell", "meeting.showtell"] {
            copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/bundles").join(name), &root.join(name));
        }
        Lib(root.canonicalize().unwrap())
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_showtell"));
        c.args(args).env("SHOWTELL_LIBRARY", &self.0).env("HOME", self.0.join("no-home"));
        c
    }

    fn run(&self, args: &[&str]) -> Out {
        finish(self.command(args))
    }

    /// Runs a command that must succeed, and returns its output with the library root as `LIB`.
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert_eq!(o.code, 0, "{args:?}: {}", o.err);
        o.out.replace(self.0.to_str().unwrap(), "LIB")
    }

    fn json(&self, args: &[&str]) -> Value {
        let o = self.run(args);
        assert_eq!(o.code, 0, "{args:?}: {}", o.err);
        serde_json::from_str(&o.out).unwrap_or_else(|e| panic!("{args:?}: {e}: {}", o.out))
    }

    fn add(&self, name: &str, edit: impl FnOnce(&mut Manifest)) {
        let (mut m, t) = read_bundle(&self.0.join("walkthrough.showtell")).unwrap();
        edit(&mut m);
        write_bundle_files(&self.0.join(name), &m, &t).unwrap();
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn finish(mut c: Command) -> Out {
    let o = c.output().unwrap();
    Out { code: o.status.code().unwrap(), out: String::from_utf8(o.stdout).unwrap(), err: String::from_utf8(o.stderr).unwrap() }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        match e.file_name().to_str().unwrap() {
            ".cache" => {}
            name if e.path().is_dir() => copy(&e.path(), &to.join(name)),
            name => drop(std::fs::copy(e.path(), to.join(name)).unwrap()),
        }
    }
}

#[test]
fn list_is_one_line_a_recording() {
    let lib = Lib::new();
    assert_eq!(
        lib.ok(&["list"]),
        format!(
            "{WALK}  2026-12-16 11:31 UTC  0:21  walkthrough  5 marks  You  Login button misaligned on narrow windows\n\
             {MEET}  2026-12-16 11:31 UTC  0:25  meeting  4 marks  You, Call  Checkout sync\n"
        )
    );
    let rows = lib.json(&["list", "--mode", "meeting", "--json"]);
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], MEET);
    assert_eq!(rows[0]["speakers"][1]["label"], "Call");
    assert_eq!(rows[0]["path"], lib.0.join("meeting.showtell").to_str().unwrap());

    let cut = lib.run(&["list", "--limit", "1"]);
    assert_eq!((cut.out.lines().count(), cut.code), (1, 0));
    assert!(cut.err.contains("1 of 2"), "{}", cut.err);
    let none = lib.run(&["list", "--since", "1s", "--json"]);
    assert_eq!((none.out.as_str(), none.code), ("[]\n", 0));
}

#[test]
fn show_is_a_timeline() {
    let lib = Lib::new();
    assert_eq!(
        lib.ok(&["show", "meeting"]),
        format!(
            "# Checkout sync
Recording {MEET}, 0:25, meeting, 2026-12-16 11:31 UTC
Folder: LIB/meeting.showtell
All frames in one image: LIB/meeting.showtell/contact-sheet.png
Positions are pixels in the 1280x800 frames. For one moment: showtell show {MEET}@a1 (or @m:ss)

0:00.5 frame LIB/meeting.showtell/frames/f01.png start
0:02.56 Call: Thanks for joining. The checkout page is failing for some customers since the release on Monday.
0:09.52 Call: I saw the alerts. Which step fails? The address form or the payment step?
0:11.2 mark m1 \"which step fails\"
0:11.2 frame LIB/meeting.showtell/frames/f02.png m1
0:15.6 Call: The payment step. When the card form loads, the pay button stays gray and nothing happens.
0:18.9 box a1 at (1112, 10), 136x52
0:19.9 arrow a2 from (700, 560) to (1120, 300)
0:19.9 frame LIB/meeting.showtell/frames/f03.png a1 a2
0:22.52 You: Here is the login page on a narrow window.
0:23.5 mark m2 \"narrow window\" at (640, 400)
0:23.5 frame LIB/meeting.showtell/frames/f04.png m2
0:25.3 frame LIB/meeting.showtell/frames/f05.png end
"
        )
    );
    assert_eq!(lib.ok(&["latest"]), lib.ok(&["show", WALK]));
    assert_eq!(lib.ok(&["latest", "--mode", "meeting", "--path"]), "LIB/meeting.showtell\n");

    let m = lib.json(&["show", "meeting", "--json"]);
    assert_eq!(m["id"], MEET);
    assert_eq!(m["path"], lib.0.join("meeting.showtell").to_str().unwrap());
    for f in [&m["video"]["file"], &m["frames"][1]["file"], &m["transcript"]["file"], &m["contact_sheet"], &m["audio"]["tracks"][0]["file"]] {
        let f = Path::new(f.as_str().unwrap());
        assert!(f.is_absolute() && f.is_file(), "{}", f.display());
    }
}

#[test]
fn show_leaves_out_bare_speech_once_there_is_a_lot_of_it() {
    let lib = Lib::new();
    let dir = lib.0.join("walkthrough.showtell");
    let (m, mut t) = read_bundle(&dir).unwrap();
    let said = t.segments[0].clone();
    for i in 0..40 {
        let start_ms = 30_000 + i * 1000;
        t.segments.push(Segment { start_ms, end_ms: start_ms + 900, words: None, text: format!("aside {}", said.text), ..said.clone() });
    }
    write_bundle_files(&dir, &m, &t).unwrap();
    let text = lib.ok(&["show", WALK]);
    assert!(text.contains("Only the 1 of 41 lines of speech"), "{text}");
    assert!(text.contains("You: Here is the login page") && !text.contains("aside"));
    assert_eq!(lib.ok(&["transcript", WALK]).lines().count(), 41);
}

#[test]
fn show_of_a_moment_has_its_words_drawings_and_frame() {
    let lib = Lib::new();
    let expected = format!(
        "{MEET}@0:23.5 in \"Checkout sync\"
0:19.2 Call: button stays gray and nothing happens.
0:22.52 You: Here is the login page on a narrow window.
0:23.5 mark m2 \"narrow window\" at (640, 400)
0:23.5 frame LIB/meeting.showtell/frames/f04.png m2
"
    );
    assert_eq!(lib.ok(&["show", "meeting@m2"]), expected);
    let v = lib.json(&["show", "meeting@m2", "--json"]);
    assert_eq!((&v["t_ms"], &v["marks"][0]["id"], &v["frame"]["id"]), (&23500.into(), &"m2".into(), &"f04".into()));
}

#[test]
fn transcript_prints_a_slice_in_each_format() {
    let lib = Lib::new();
    let slice = ["transcript", "meeting", "--from", "0:10", "--to", "17000"];
    let expected = "0:09.84 Call: saw the alerts. Which step fails? The address form or the payment step?\n0:15.6 Call: The payment step.\n";
    assert_eq!(lib.ok(&slice), expected);
    assert_eq!(lib.ok(&["transcript", "meeting", "--speaker", "YOU"]), "0:22.52 You: Here is the login page on a narrow window.\n");
    assert_eq!(lib.ok(&["transcript", "meeting@m1"]), lib.ok(&["transcript", "meeting", "--from", "7200", "--to", "15200"]));

    let with = |extra: &[&'static str]| [&slice[..], extra].concat();
    let v = lib.json(&with(&["--json"]));
    assert_eq!(v["segments"][1], serde_json::json!({ "start_ms": 15600, "end_ms": 17040, "speaker": "call", "text": "The payment step." }));
    assert_eq!(v, lib.json(&with(&["--format", "json"])));
    assert!(lib.ok(&with(&["--format", "vtt"])).starts_with("WEBVTT\n\n00:00:09.840 --> "));
    assert!(lib.ok(&with(&["--format", "srt"])).starts_with("1\n00:00:09,840 --> "));
}

#[test]
fn what_marks_and_search_print_goes_straight_into_the_next_command() {
    let lib = Lib::new();
    let marks = lib.ok(&["marks", WALK, "--kind", "box"]);
    let mut lines = marks.lines();
    let first = lines.next().unwrap();
    assert_eq!(first, format!("{WALK}@0:05.9 box a1 at (1112, 10), 136x52"));
    assert_eq!(lines.next().unwrap().trim(), "LIB/walkthrough.showtell/frames/f02.png");
    assert!(lines.next().unwrap().contains("top right corner of the header"));

    let moment = first.split(' ').next().unwrap();
    let (id, time) = moment.split_once('@').unwrap();
    let frame = "0:05.9 LIB/walkthrough.showtell/frames/f02.png a1\n";
    assert_eq!(lib.ok(&["frames", moment]), frame);
    assert_eq!(lib.ok(&["frames", id, "--near", time]), frame);

    let hits = lib.ok(&["search", "Login page!"]);
    let found: Vec<&str> = hits.lines().filter_map(|l| l.strip_prefix("  ")?.split(' ').next()).collect();
    assert_eq!(found, [format!("{WALK}@0:01.44"), format!("{MEET}@0:23.24")]);
    let (id, time) = found[1].split_once('@').unwrap();
    assert_eq!(lib.ok(&["transcript", id, "--from", time]), "0:23.24 You: login page on a narrow window.\n");
    assert!(lib.ok(&["show", found[0]]).contains("login page"));

    let v = lib.json(&["search", "login page", "--speaker", "you", "--limit", "1", "--json"]);
    assert_eq!((&v[0]["id"], &v[0]["t_ms"], &v[0]["speaker"]), (&WALK.into(), &1440.into(), &"you".into()));
}

#[test]
fn frames_lists_key_frames_and_those_around_a_time() {
    let lib = Lib::new();
    assert_eq!(lib.ok(&["frames", WALK]).lines().count(), 6);
    assert_eq!(lib.ok(&["frames", WALK, "--near", "0:04.8"]), "0:05.9 LIB/walkthrough.showtell/frames/f02.png a1 (1.1 s later)\n");
    assert_eq!(
        lib.ok(&["frames", WALK, "--near", "9600", "--window", "5.1s", "--path"]),
        "LIB/walkthrough.showtell/frames/f02.png\nLIB/walkthrough.showtell/frames/f03.png\nLIB/walkthrough.showtell/frames/f04.png\n"
    );
    let v = lib.json(&["frames", WALK, "--near", "9600", "--json"]);
    assert_eq!((&v[0]["id"], &v[0]["reason"], &v[0]["annotations"][0]), (&"f03".into(), &"mark".into(), &"m1".into()));
}

/// The average colour of a picture.
fn colour(png: &str) -> [u8; 3] {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i", png, "-vf", "scale=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
    o.stdout.try_into().unwrap_or_else(|b| panic!("{png}: {b:?} {}", String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn a_time_far_from_every_key_frame_is_extracted_from_the_video() {
    let lib = Lib::new();
    let dir = lib.0.join("walkthrough.showtell");
    // Red, then green from 12 s, then blue for the last half second of the 21 s.
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=64x48:r=30:d=12", "-f", "lavfi", "-i", "color=lime:s=64x48:r=30:d=8.5"])
        .args(["-f", "lavfi", "-i", "color=blue:s=64x48:r=30:d=0.5", "-filter_complex", "concat=n=3", "-pix_fmt", "yuv420p"])
        .arg(dir.join("video.mp4"))
        .status()
        .unwrap();
    assert!(made.success());

    let path = |args: &[&str]| lib.run(&[&["frames", WALK, "--path"], args].concat()).out.trim().to_owned();
    let exact = path(&["--near", "0:12.5"]);
    assert_eq!(exact, dir.join(".cache/t0012500.png").to_str().unwrap());
    let [r, g, _] = colour(&exact);
    assert!(r < 50 && g > 200, "green at 12.5 s");
    let [r, g, _] = colour(&path(&["--near", "0:11.9", "--exact"]));
    assert!(r > 200 && g < 50, "red just before 12 s");
    for last in ["0:20.99", "0:21", "0:21.9"] {
        let [r, _, b] = colour(&path(&["--near", last, "--exact"]));
        assert!(r < 50 && b > 200, "the last picture at {last}");
    }
    assert!(lib.ok(&["frames", WALK, "--near", "0:12.5"]).ends_with("t0012500.png extracted from the video\n"));
    let left: Vec<_> = std::fs::read_dir(dir.join(".cache")).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().contains("part")).collect();
    assert!(left.is_empty(), "{left:?}");

    // The frame is kept, so the second time needs no ffmpeg. A new one does, and says so.
    let without = |t: &str| {
        let mut c = lib.command(&["frames", WALK, "--near", t]);
        finish({ c.env("PATH", "/nowhere"); c })
    };
    assert_eq!(without("0:12.5").code, 0);
    let o = without("0:12.3");
    assert_eq!((o.code, o.out.as_str()), (1, ""));
    assert!(o.err.contains("needs ffmpeg") && o.err.contains("frames/f04.png"), "{}", o.err);
}

#[test]
fn a_crop_is_the_drawn_area_of_the_video_at_full_size() {
    let lib = Lib::new();
    let dir = lib.0.join("crop.showtell");
    // Black, with a 40x20 lime box at (500, 300) that only appears at 5 s.
    lib.add("crop.showtell", |m| {
        (m.id, m.video.width, m.video.height) = ("CROP".into(), 640, 400);
        let drawn = |kind: &str, rest: Value| {
            let mut a = serde_json::json!({ "kind": kind, "id": kind, "t_start": 5000, "t_end": 5500, "t_cleared": null, "bbox": [500, 300, 40, 20] });
            a.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
            serde_json::from_value(a).unwrap()
        };
        m.annotations = vec![
            drawn("box", serde_json::json!({})),
            drawn("ink", serde_json::json!({ "style": "pen", "width": 4, "points": [[500, 300, 0], [540, 320, 90]] })),
            drawn("mark", serde_json::json!({ "t": 5500, "at": [520, 310] })),
        ];
    });
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=640x400:r=10:d=8"])
        .args(["-vf", "drawbox=500:300:40:20:lime:fill:enable='gte(t,5)'", "-pix_fmt", "yuv420p"])
        .arg(dir.join("video.mp4"))
        .status()
        .unwrap();
    assert!(made.success());

    let cut = |at: &str, w: usize, h: usize| {
        let rows = lib.json(&["frames", &format!("CROP@{at}"), "--crop", "--json"]);
        let png = rows[0]["path"].as_str().unwrap().to_owned();
        assert!(Path::new(&png).starts_with(dir.join(".cache")), "{png}");
        let o = Command::new("ffmpeg").args(["-v", "error", "-i", &png, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
        assert_eq!(o.stdout.len(), w * h * 3, "{at} is {w}x{h}");
        let green = move |x: usize, y: usize| o.stdout[(y * w + x) * 3 + 1];
        (rows[0]["crop"].clone(), green)
    };
    // The margin is 640 / 20 = 32 px, so the box starts 32 px in.
    for kind in ["box", "ink"] {
        let (area, green) = cut(kind, 104, 84);
        assert_eq!(area, serde_json::json!([468, 268, 104, 84]));
        assert!(green(34, 34) > 200 && green(69, 49) > 200 && green(28, 42) < 50 && green(76, 42) < 50 && green(50, 56) < 50);
    }
    // The square around a point is 640 / 8 = 80 px each way, cut off at the bottom right.
    let (area, green) = cut("mark", 160, 160);
    assert_eq!(area, serde_json::json!([440, 230, 160, 160]));
    assert!(green(80, 80) > 200 && green(50, 80) < 50);
    assert_eq!(
        lib.ok(&["frames", "CROP@box", "--crop"]),
        "0:05.5 LIB/crop.showtell/.cache/t0005500-104x84+468+268.png box, 104x84 at (468, 268)\n"
    );
}

#[test]
fn exit_codes_tell_not_found_from_bad_usage_from_a_broken_bundle() {
    let lib = Lib::new();
    let broken = lib.0.join("meeting.showtell");
    std::fs::write(broken.join("transcript.json"), "{").unwrap();
    for (code, args) in [
        (1, &["show", "nothing"][..]),
        (1, &["show", "walkthrough@a9"]),
        (1, &["search", "zebra"]),
        (1, &["transcript", WALK, "--speaker", "priya"]),
        (1, &["latest", "--mode", "import"]),
        (2, &["show", "01JFB"]),
        (2, &["transcript", WALK, "--from", "soon"]),
        (2, &["transcript", WALK, "--from", "0:10", "--to", "0:05"]),
        (2, &["transcript", "walkthrough@a1", "--from", "0:10"]),
        (2, &["frames", WALK, "--near", "5:00"]),
        (2, &["frames", WALK, "--window", "5s"]),
        (2, &["frames", WALK, "--crop"]),
        (2, &["frames", "walkthrough@0:05.9", "--crop"]),
        (2, &["frames", "walkthrough@a1", "--crop", "--window", "5s"]),
        (2, &["search", "..."]),
        (3, &["show", MEET]),
        (3, &["transcript", "meeting"]),
        (3, &["validate", broken.to_str().unwrap()]),
        (1, &["validate", "/nowhere"]),
    ] {
        let o = lib.run(args);
        assert_eq!((o.code, o.out.as_str()), (code, ""), "{args:?}: {}", o.err);
        assert!(o.err.contains("error: "), "{args:?}: {}", o.err);
    }
    // One broken recording does not hide the others.
    let o = lib.run(&["search", "login"]);
    assert_eq!(o.code, 0);
    assert!(o.out.contains(WALK) && o.err.contains("warning: ") && o.err.contains("meeting.showtell"), "{}", o.err);
}

#[test]
fn latest_waits_for_the_next_recording() {
    let lib = Lib::new();
    let mut wait = lib.command(&["latest", "--wait", "--timeout", "60s", "--path"]);
    let waiting = wait.stdout(std::process::Stdio::piped()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    // Still being processed: the folder is there, its manifest is not.
    std::fs::create_dir_all(lib.0.join("next.showtell")).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    lib.add("next.showtell", |m| (m.id, m.created_at) = ("NEXT".into(), "2026-12-20T00:00:00Z".into()));
    let done = waiting.wait_with_output().unwrap();
    assert_eq!(String::from_utf8(done.stdout).unwrap().trim(), lib.0.join("next.showtell").to_str().unwrap());

    let o = lib.run(&["latest", "--wait", "--timeout", "100ms"]);
    assert_eq!((o.code, o.out.as_str()), (1, ""));
    let again = o.err.trim().split("run: showtell ").nth(1).unwrap_or_else(|| panic!("{}", o.err));
    assert_eq!(again, "latest --wait --after NEXT");
    // A recording that lands between two waits is not missed.
    lib.add("later.showtell", |m| (m.id, m.created_at) = ("LATER".into(), "2026-12-20T00:10:00Z".into()));
    let mut args: Vec<&str> = again.split(' ').collect();
    args.push("--path");
    assert_eq!(lib.ok(&args), "LIB/later.showtell\n");
}

#[test]
fn integrate_writes_the_skill_file_where_the_agent_looks() {
    let lib = Lib::new();
    let home = lib.0.join("no-home");
    let run = |args: &[&str]| {
        let mut c = lib.command(args);
        finish({ c.env_remove("CLAUDE_CONFIG_DIR").env_remove("CODEX_HOME"); c })
    };
    for (app, dir) in [("claude-code", ".claude"), ("codex", ".codex")] {
        let skill = home.join(dir).join("skills/showtell/SKILL.md");
        let dry = run(&["integrate", app, "--dry-run"]);
        assert!(dry.out.starts_with(&format!("would create {}\n\n---\nname: showtell", skill.display())), "{}", dry.out);
        assert!(!home.join(dir).exists(), "--dry-run writes nothing");

        assert_eq!(run(&["integrate", app]).out, format!("created {}\n", skill.display()));
        let text = std::fs::read_to_string(&skill).unwrap();
        assert!(dry.out.ends_with(&text));
        assert!(text.contains(env!("CARGO_BIN_EXE_showtell")), "{text}");
        assert!(run(&["integrate", app]).out.starts_with("already up to date"));
        assert_eq!(std::fs::read_to_string(&skill).unwrap(), text);

        assert!(run(&["integrate", app, "--remove", "--dry-run"]).out.starts_with("would delete "));
        assert!(skill.exists());
        assert!(run(&["integrate", app, "--remove"]).out.starts_with("deleted "));
        assert!(!skill.parent().unwrap().exists());
    }
    assert_eq!(run(&["integrate", "emacs"]).code, 2);
}
