//! The read commands, run as an agent runs them: text on stdout, reasons on stderr, an exit code.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::{finish, repro_steps, Lib, MEET, WALK};
use serde_json::Value;
use showtell_core::bundle::{read_bundle, write_bundle_files};
use showtell_core::Segment;

impl Lib {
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
Frame files are in: LIB/meeting.showtell/frames
All frames in one image: LIB/meeting.showtell/contact-sheet.png
Positions are pixels in the 1280x800 frames. For one moment: showtell show {MEET}@a1 (or @m:ss)

0:00.5 frame f01.png start
0:02.56 Call: Thanks for joining. The checkout page is failing for some customers since the release on Monday.
0:09.52 Call: I saw the alerts. Which step fails? The address form or the payment step?
0:11.2 mark m1 \"which step fails\"
0:11.2 frame f02.png m1
0:15.6 Call: The payment step. When the card form loads, the pay button stays gray and nothing happens.
0:18.9 box a1 at (1112, 10), 136x52
0:19.9 arrow a2 from (700, 560) to (1120, 300)
0:19.9 frame f03.png a1 a2
0:22.52 You: Here is the login page on a narrow window.
0:23.5 mark m2 \"narrow window\" at (640, 400)
0:23.5 frame f04.png m2
0:25.3 frame f05.png end
"
        )
    );
    let text = lib.run(&["show", "meeting"]).out;
    let dir = text.lines().find_map(|l| l.strip_prefix("Frame files are in: ")).unwrap();
    let named: Vec<&str> = text.lines().filter_map(|l| l.split_once(" frame ")?.1.split(' ').next()).collect();
    assert_eq!(named.len(), 5);
    assert!(named.iter().all(|f| Path::new(dir).is_absolute() && Path::new(dir).join(f).is_file()), "{dir}: {named:?}");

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

/// The walkthrough as processing makes it now: each frame with drawings has a close-up and, when it was drawn, a picture from before.
fn with_request_pictures(lib: &Lib) {
    let dir = lib.0.join("walkthrough.showtell");
    let (mut m, t) = read_bundle(&dir).unwrap();
    for f in m.frames.iter_mut().filter(|f| !f.annotations.is_empty()) {
        let name = f.annotations[0].clone();
        f.crop = Some([1048, 0, 232, 126]);
        f.crop_file = Some(format!("frames/{name}.crop.png"));
        std::fs::copy(dir.join(&f.file), dir.join(f.crop_file.as_ref().unwrap())).unwrap();
        if !name.starts_with('m') {
            f.before_file = Some(format!("frames/{name}.before.png"));
            std::fs::copy(dir.join(&f.file), dir.join(f.before_file.as_ref().unwrap())).unwrap();
        }
    }
    write_bundle_files(&dir, &m, &t).unwrap();
}

#[test]
fn show_prints_a_request_for_each_drawing_group_with_paths_that_open() {
    let lib = Lib::new();
    with_request_pictures(&lib);
    let text = lib.run(&["show", WALK]).out;
    let requests: Vec<&str> = text.lines().filter(|l| l.starts_with("### Request")).collect();
    assert_eq!(requests, ["### Request 1, 0:05 (5900 ms)", "### Request 2, 0:09 (9600 ms)", "### Request 3, 0:14 (14700 ms)", "### Request 4, 0:19 (19700 ms)"]);
    assert!(text.contains("Drew: spotlight a3 around (150, 590), 980x68; ink a4 (highlighter) over (170, 650), 400x14\n"), "{text}");
    let (head, timeline) = text.split_once("## Timeline").unwrap();
    assert!(!timeline.contains("a1") && !timeline.contains("mark m1"), "the requests have them: {timeline}");
    assert!(timeline.contains("frame f01.png start") && timeline.contains("frame f06.png end") && !timeline.contains("f02.png"), "{timeline}");
    let paths: Vec<&str> = head.lines().filter_map(|l| l.strip_prefix("Look at: ")).flat_map(|l| l.split("; ")).filter_map(|p| p.rsplit(' ').find(|w| w.starts_with('/'))).collect();
    assert_eq!(paths.len(), 4 + 4 + 3, "a frame and a close-up for each request, a before for each drawn one: {head}");
    assert!(paths.iter().all(|p| Path::new(p).is_absolute() && Path::new(p).is_file()), "{paths:?}");
    assert!(head.contains(&format!("{}/walkthrough.showtell/frames/a1.crop.png (232x126 at (1048, 0) of the frame)", lib.0.display())), "{head}");
}

#[test]
fn marks_names_the_close_up_and_the_picture_from_before() {
    let lib = Lib::new();
    let old = lib.ok(&["marks", WALK, "--kind", "box"]);
    assert!(!old.contains("close-up") && !old.contains("before"), "a recording from before has neither: {old}");
    with_request_pictures(&lib);
    let text = lib.ok(&["marks", WALK, "--kind", "box", "--kind", "mark"]);
    assert!(text.contains("  close-up: LIB/walkthrough.showtell/frames/a1.crop.png\n  before: LIB/walkthrough.showtell/frames/a1.before.png\n"), "{text}");
    let rows = lib.json(&["marks", WALK, "--json"]);
    let (a1, m1) = (&rows[0], rows.as_array().unwrap().iter().find(|r| r["id"] == "m1").unwrap());
    assert!(a1["crop"].as_str().unwrap().ends_with("frames/a1.crop.png") && a1["before"].as_str().unwrap().ends_with("frames/a1.before.png"));
    assert!(m1["crop"].is_string() && m1.get("before").is_none(), "a mark was not drawn");
    assert!(lib.run(&["show", WALK, "--json"]).out.contains("a1.before.png"));
}

#[test]
fn show_has_the_clicks_and_the_app_in_front_in_its_timeline() {
    let lib = Lib::new();
    lib.add("steps.showtell", |m| {
        m.id = "STEPS".into();
        repro_steps(m);
        m.steps_note = Some("Clicks are not recorded, because this X server has no XInput2.".into());
    });
    let text = lib.ok(&["show", "STEPS"]);
    let (head, timeline) = text.split_once("\n\n").unwrap();
    assert!(head.ends_with("Clicks are not recorded, because this X server has no XInput2."), "{head}");
    let lines: Vec<&str> = timeline.lines().collect();
    let line = |start: &str| lines.iter().position(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} in {timeline}"));
    let order = [
        line("0:00 in front: Firefox, \"Login · Acme\""),
        line("0:00.72 You: Here is the login page"),
        line("0:05.9 box a1"),
        line("0:07.12 clicked (1180, 36) in Firefox, \"Login · Acme\""),
        line("0:09.6 mark m1"),
        line("0:12 in front: Terminal, \"zsh\""),
        line("0:13.4 right-clicked (300, 420) in Terminal, \"zsh\""),
        line("0:14.7 arrow a2"),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "in time order: {timeline}");
    assert!(!lib.ok(&["show", WALK]).contains("in front:"), "a recording from before steps has none");

    with_request_pictures(&lib);
    lib.add("requests.showtell", |m| {
        m.id = "REQUESTS".into();
        repro_steps(m);
    });
    let timeline = lib.ok(&["show", "REQUESTS"]).split_once("## Timeline").unwrap().1.to_owned();
    assert!(timeline.contains("\n0:07.12 clicked (1180, 36) in Firefox") && timeline.contains("\n0:12 in front: Terminal"), "{timeline}");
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
fn a_recording_without_words_says_why_where_an_agent_reads_it() {
    let lib = Lib::new();
    lib.without_words("walkthrough.showtell");
    let said = "No mic audio: the microphone \"USB Audio\" is not connected.\nNo transcript: transcription failed (the speech model could not be loaded). Processing the recording again fills it in.\n";
    let shown = lib.ok(&["show", "walkthrough"]);
    assert!(shown.contains(&format!("UTC\n{said}Folder: LIB/walkthrough.showtell\n")), "{shown}");
    assert!(shown.contains("box a1 at (1112, 10), 136x52") && shown.contains("frame f02.png a1"), "the drawings and frames are there: {shown}");
    let words = lib.run(&["transcript", "walkthrough"]);
    assert_eq!((words.code, words.out.as_str(), words.err.as_str()), (0, "", said.replace(".\nNo", ". No").as_str()));
    let checked = lib.run(&["validate", lib.0.join("walkthrough.showtell").to_str().unwrap()]);
    assert_eq!(checked.code, 0, "{}", checked.err);
    assert!(checked.err.contains("warning: No transcript: transcription failed"), "{}", checked.err);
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
    // Black, with a 40x20 lime box at (500, 300) that is only finished 0.1 s after `t_end`.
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
            drawn("mark", serde_json::json!({ "t": 6000, "at": [520, 310] })),
        ];
    });
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=black:s=640x400:r=10:d=8"])
        .args(["-vf", "drawbox=500:300:40:20:lime:fill:enable='gte(t,5.6)'", "-pix_fmt", "yuv420p"])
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
        "0:05.75 LIB/crop.showtell/.cache/t0005750-104x84+468+268.png box, 104x84 at (468, 268)\n"
    );
    assert_eq!(
        lib.ok(&["frames", "CROP@box", "--exact"]),
        "0:05.75 LIB/crop.showtell/.cache/t0005750.png extracted from the video (0.25 s later)\n"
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

/// A `latest --wait` that has begun, so that what is added from here on is new.
fn wait(lib: &Lib, args: &[&str]) -> std::process::Child {
    let mut c = lib.command(&[&["latest", "--wait", "--timeout", "30s", "--path"], args].concat());
    let waiting = c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(700));
    waiting
}

/// The folder it printed, and what it said besides.
fn waited(child: std::process::Child) -> (String, String) {
    let o = child.wait_with_output().unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (Path::new(text(o.stdout).trim()).file_name().unwrap_or_default().to_str().unwrap().to_owned(), text(o.stderr))
}

/// The command that a wait which timed out says to run next.
fn resume(lib: &Lib, args: &[&str]) -> Vec<String> {
    let o = lib.run(&[&["latest", "--wait", "--timeout", "100ms"], args].concat());
    assert_eq!((o.code, o.out.as_str()), (1, ""));
    let again = o.err.trim().split("run: showtell ").nth(1).unwrap_or_else(|| panic!("{}", o.err));
    again.split(' ').map(str::to_owned).collect()
}

fn run_path(lib: &Lib, args: &[String]) -> String {
    let args: Vec<&str> = args.iter().map(String::as_str).chain(["--timeout", "100ms", "--path"]).collect();
    let o = lib.run(&args);
    Path::new(o.out.trim()).file_name().unwrap_or_default().to_str().unwrap().to_owned()
}

#[test]
fn latest_waits_for_the_next_recording_to_finish() {
    let lib = Lib::new();
    let waiting = wait(&lib, &[]);
    // Still being processed: the folder is there, its manifest is not.
    std::fs::create_dir_all(lib.0.join("next.showtell")).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    lib.add("next.showtell", |m| (m.id, m.created_at) = ("NEXT".into(), "2026-12-20T00:00:00Z".into()));
    assert_eq!(waited(waiting).0, "next.showtell");
}

#[test]
fn a_wait_ends_with_whatever_finishes_whenever_it_was_made() {
    let lib = Lib::new();
    lib.add("future.showtell", |m| (m.id, m.created_at) = ("FUTURE".into(), "2099-01-01T00:00:00Z".into()));
    let (any, walkthrough, meeting) = (wait(&lib, &[]), wait(&lib, &["--mode", "walkthrough"]), wait(&lib, &["--mode", "meeting"]));
    // It started before both fixtures did, and took longer.
    lib.add("long.showtell", |m| (m.id, m.created_at) = ("LONG".into(), "2026-12-16T10:00:00Z".into()));
    assert_eq!((waited(any).0.as_str(), waited(walkthrough).0.as_str()), ("long.showtell", "long.showtell"));
    lib.add("meet.showtell", |m| (m.id, m.created_at, m.mode) = ("MEET".into(), "2026-12-16T09:00:00Z".into(), showtell_core::Mode::Meeting));
    assert_eq!(waited(meeting).0, "meet.showtell");
}

#[test]
fn a_wait_names_every_recording_that_finished_with_the_newest() {
    let lib = Lib::new();
    for (folder, id, day) in [("one", "ONE", 20), ("two", "TWO", 21)] {
        lib.add(folder, |m| (m.id, m.created_at) = (id.into(), format!("2026-12-{day}T00:00:00Z")));
    }
    let waiting = wait(&lib, &[]);
    for folder in ["one", "two"] {
        std::fs::rename(lib.0.join(folder), lib.0.join(folder).with_extension("showtell")).unwrap();
    }
    let (folder, said) = waited(waiting);
    assert_eq!(folder, "two.showtell");
    assert_eq!(said, "also new: ONE\n");
}

#[test]
fn the_command_that_resumes_a_wait_misses_nothing_and_repeats_nothing() {
    let lib = Lib::new();
    lib.add("future.showtell", |m| (m.id, m.created_at) = ("FUTURE".into(), "2099-01-01T00:00:00Z".into()));
    // File times go up in steps of a few ms.
    std::thread::sleep(Duration::from_millis(50));
    lib.add("last.showtell", |m| m.id = "LAST".into());
    let again = resume(&lib, &["--mode", "walkthrough"]);
    assert_eq!(again.join(" "), "latest --wait --mode walkthrough --after LAST");
    assert_eq!(run_path(&lib, &again), "");

    // A new title writes the manifest again, which does not make the recording new.
    let dir = lib.0.join("walkthrough.showtell");
    let (mut m, t) = read_bundle(&dir).unwrap();
    m.title = "Renamed".into();
    write_bundle_files(&dir, &m, &t).unwrap();
    assert_eq!(run_path(&lib, &again), "");

    // What finishes between two waits is found, whenever it was made, and with an old file time, as
    // from a zip, too.
    lib.add("long.showtell", |m| (m.id, m.created_at) = ("LONG".into(), "2026-12-16T10:00:00Z".into()));
    std::fs::File::create(lib.0.join("long.showtell/video.mp4")).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(run_path(&lib, &again), "long.showtell");
    assert_eq!(resume(&lib, &["--after", "LONG"]).join(" "), "latest --wait --after LONG");
    assert_eq!(lib.run(&["latest", "--after", "LAST", "--path"]).out.trim(), lib.0.join("long.showtell").to_str().unwrap());
    assert_eq!(lib.run(&["latest", "--after", "LONG", "--path"]).code, 1);
}

#[test]
fn a_wait_in_an_empty_library_can_be_resumed() {
    let lib = Lib::new();
    let aside = lib.0.join("aside");
    std::fs::rename(lib.0.join("meeting.showtell"), &aside).unwrap();
    std::fs::remove_dir_all(lib.0.join("walkthrough.showtell")).unwrap();
    let again = resume(&lib, &[]);
    assert_eq!(again.join(" "), "latest --wait --after none");
    assert_eq!(run_path(&lib, &again), "");
    std::fs::rename(aside, lib.0.join("first.showtell")).unwrap();
    assert_eq!(run_path(&lib, &again), "first.showtell");
}

#[test]
fn a_newest_recording_that_cannot_be_read_is_named() {
    let lib = Lib::new();
    let newest = lib.run(&["latest", "--path"]).out;
    lib.add_unreadable("newer.showtell", |m| (m.id, m.created_at) = ("NEWER".into(), "2026-12-20T00:00:00Z".into()));
    let named = |err: &str| err.starts_with("warning: skipped a recording: ") && err.contains("newer.showtell") && err.contains("hologram");

    for args in [&["latest", "--path"][..], &["latest", "--mode", "walkthrough"], &["show", "latest"], &["show", "latest@0:01"], &["transcript", "latest"], &["marks", "latest"], &["frames", "latest"]] {
        let o = lib.run(args);
        assert!(o.code == 0 && !o.out.is_empty() && named(&o.err), "{args:?}: {} {}", o.code, o.err);
    }
    assert_eq!(lib.run(&["latest", "--path"]).out, newest);
    let o = lib.run(&["show", "latest@a99"]);
    assert!(o.code == 1 && o.err.contains("newer.showtell"), "the drawing may be in the one that was skipped: {}", o.err);
    assert_eq!(lib.run(&["latest", "--mode", "meeting"]).err, "", "it is of another mode");

    // It is there, so it is not `not found`.
    for reference in ["NEWER", "newe", "newer.showtell", "newer@a1", "NEWER@a1"] {
        let o = lib.run(&["show", reference]);
        assert!(o.code == 3 && o.err.contains("hologram"), "{reference}: {} {}", o.code, o.err);
    }

    // One that is older than the latest is of no interest.
    lib.add("newest.showtell", |m| (m.id, m.created_at) = ("NEWEST".into(), "2026-12-20T00:00:01Z".into()));
    assert_eq!(lib.run(&["latest", "--path"]).err, "");
    assert_eq!(lib.run(&["show", "NEWEST"]).err, "");

    // With nothing else there, the answer is why.
    for folder in ["newest", "walkthrough", "meeting"] {
        std::fs::remove_dir_all(lib.0.join(folder).with_extension("showtell")).unwrap();
    }
    let o = lib.run(&["latest"]);
    assert!(o.code == 3 && o.err.contains("hologram"), "{} {}", o.code, o.err);
    assert_eq!(lib.run(&["latest", "--mode", "meeting"]).code, 1);
}

#[test]
fn a_manifest_that_is_cut_short_is_named_too() {
    let lib = Lib::new();
    let dir = lib.0.join("short.showtell");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("manifest.json"), "{\"id\": \"HALF\", ").unwrap();
    for (code, args) in [(0, ["latest", "--path"]), (1, ["show", "HALF"])] {
        let o = lib.run(&args);
        assert!(o.code == code && o.err.contains("skipped a recording: ") && o.err.contains("short.showtell"), "{args:?}: {} {}", o.code, o.err);
    }
    // Its folder still names it, and then the answer is why it cannot be shown. `SHORT` does too where
    // file names ignore case, as on macOS, so the id above is another word.
    let o = lib.run(&["show", "short"]);
    assert!(o.code == 3 && o.err.contains("short.showtell/manifest.json: EOF"), "{} {}", o.code, o.err);
    // It was there before the next recording began, so it is not a newer one.
    lib.add("next.showtell", |m| (m.id, m.created_at) = ("NEXT".into(), "2099-01-01T00:00:00Z".into()));
    assert_eq!(lib.run(&["latest", "--path"]).err, "");
}

#[test]
fn a_wait_ends_when_the_next_recording_cannot_be_read() {
    let lib = Lib::new();
    let (any, meeting) = (wait(&lib, &[]), wait(&lib, &["--mode", "meeting"]));
    lib.add_unreadable("broken.showtell", |m| m.id = "BROKEN".into());
    let o = any.wait_with_output().unwrap();
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(o.status.code() == Some(3) && err.contains("broken.showtell") && err.contains("hologram"), "{err}");
    let again: Vec<String> = err.trim().split("run: showtell ").nth(1).unwrap().split(' ').map(str::to_owned).collect();

    // The command that resumes it does not end at the same recording, but still names it.
    let o = lib.run(&[&again.iter().map(String::as_str).collect::<Vec<_>>()[..], &["--timeout", "2500ms"]].concat());
    assert!(o.code == 1 && o.err.starts_with("warning: skipped a recording: ") && o.err.contains("broken.showtell"), "{} {}", o.code, o.err);
    lib.add("good.showtell", |m| (m.id, m.mode) = ("GOOD".into(), showtell_core::Mode::Meeting));
    assert_eq!(run_path(&lib, &again), "good.showtell");
    assert_eq!(waited(meeting), ("good.showtell".into(), String::new()), "a walkthrough does not end a wait for a meeting");
}

#[test]
fn a_search_for_several_speakers_takes_recordings_that_have_only_one() {
    let lib = Lib::new();
    let found = |speakers: &[&str]| {
        let named: Vec<&str> = speakers.iter().flat_map(|s| ["--speaker", s]).collect();
        let o = lib.run(&[&["search", "the", "--json"], &named[..]].concat());
        let hits: Vec<serde_json::Value> = serde_json::from_str(&o.out).unwrap_or_default();
        let from = |id: &str, who: &str| hits.iter().filter(|h| h["id"] == id && h["speaker"] == who).count();
        ((from(WALK, "you"), from(MEET, "you"), from(MEET, "call"), hits.len()), o.err)
    };
    // Only the meeting has the speaker `call`.
    let (((walk, you, _, _), _), ((_, _, call, _), _)) = (found(&["you"]), found(&["call"]));
    assert!(walk > 0 && you > 0 && call > 0);
    let all = (walk, you, call, walk + you + call);
    assert_eq!(found(&["you", "Call"]), (all, String::new()));
    // A name that is nowhere may be a slip, so it is not left out in silence.
    assert_eq!(found(&["you", "priya", "call"]), (all, "no recording has a speaker \"priya\"\n".into()));
    let (hits, err) = found(&["priya"]);
    assert!(hits.3 == 0 && err.starts_with("no recording has a speaker \"priya\"\n") && err.contains("nobody says"), "{err}");
}
