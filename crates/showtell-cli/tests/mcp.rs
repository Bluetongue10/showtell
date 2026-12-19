//! `showtell mcp` over a real pipe, as a client runs it.

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
use common::{Lib, MEET, WALK};
use serde_json::{json, Value};
use showtell_core::bundle::{read_bundle, write_bundle_files};
use tiny_skia::Pixmap;

const PATIENCE: Duration = Duration::from_secs(30);
const TOOLS: [&str; 8] = [
    "list_recordings",
    "latest_recording",
    "get_recording",
    "get_transcript",
    "get_annotations",
    "get_frame",
    "get_frames_near",
    "search_transcripts",
];

struct Client {
    server: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    last_id: i64,
    /// What each request carries in `_meta`.
    meta: Value,
}

impl Client {
    fn start(lib: &Lib) -> Client {
        let mut server = lib.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let out = BufReader::new(server.stdout.take().unwrap());
        let (send, lines) = channel();
        std::thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|l| send.send(l)));
        Client { stdin: server.stdin.take(), server, lines, last_id: 0, meta: Value::Null }
    }

    /// A client that names the current version in every request.
    fn current(lib: &Lib) -> Client {
        let mut c = Client::start(lib);
        c.meta = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {} });
        c
    }

    fn send(&mut self, line: impl AsRef<[u8]>) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(&[line.as_ref(), b"\n"].concat()).unwrap();
        stdin.flush().unwrap();
    }

    fn read(&self) -> Value {
        let line = self.lines.recv_timeout(PATIENCE).expect("a reply");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))
    }

    fn raw(&mut self, line: impl AsRef<[u8]>) -> Value {
        self.send(line);
        self.read()
    }

    fn request(&mut self, method: &str, mut params: Value) -> Value {
        self.last_id += 1;
        if !self.meta.is_null() {
            params["_meta"] = self.meta.clone();
        }
        let reply = self.raw(json!({ "jsonrpc": "2.0", "id": self.last_id, "method": method, "params": params }).to_string());
        assert_eq!((&reply["jsonrpc"], &reply["id"]), (&"2.0".into(), &self.last_id.into()));
        reply
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({ "name": tool, "arguments": arguments }));
        assert!(reply["result"]["content"].is_array(), "{reply}");
        reply["result"].clone()
    }

    /// The content of a call that must succeed.
    fn ok(&mut self, tool: &str, arguments: Value) -> Vec<Value> {
        let result = self.call(tool, arguments);
        assert_eq!(result["isError"], false, "{result}");
        result["content"].as_array().unwrap().clone()
    }

    /// The message of a call the tool turns down.
    fn turned_down(&mut self, tool: &str, arguments: Value) -> String {
        let result = self.call(tool, arguments);
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    fn error_code(&mut self, method: &str, params: Value) -> Value {
        self.request(method, params)["error"]["code"].clone()
    }

    /// Closes stdin and returns the exit code.
    fn close(mut self) -> Option<i32> {
        drop(self.stdin.take());
        let start = Instant::now();
        loop {
            match self.server.try_wait().unwrap() {
                Some(status) => return status.code(),
                None if start.elapsed() > PATIENCE => panic!("still running with stdin closed"),
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

fn text(content: &Value) -> &str {
    assert_eq!(content["type"], "text", "{content}");
    content["text"].as_str().unwrap()
}

fn parsed(content: &Value) -> Value {
    serde_json::from_str(text(content)).unwrap_or_else(|e| panic!("{e}: {content}"))
}

fn png(content: &Value) -> Vec<u8> {
    assert_eq!((&content["type"], &content["mimeType"]), (&"image".into(), &"image/png".into()));
    STANDARD.decode(content["data"].as_str().unwrap()).unwrap()
}

fn size(png: &[u8]) -> (u32, u32) {
    let p = Pixmap::decode_png(png).expect("a valid PNG");
    (p.width(), p.height())
}

#[test]
fn a_client_that_names_its_version_in_each_request_needs_no_handshake() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let found = c.request("server/discover", json!({}))["result"].clone();
    assert_eq!(found["supportedVersions"], json!(["2026-07-28"]));
    assert!(found["capabilities"]["tools"].is_object());
    assert!(found["instructions"].as_str().unwrap().contains("latest_recording"));

    let list = c.request("tools/list", json!({}))["result"].clone();
    for result in [&found, &list] {
        assert_eq!((&result["resultType"], &result["cacheScope"]), (&"complete".into(), &"public".into()));
        assert!(result["ttlMs"].is_u64());
        assert_eq!(result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "showtell");
    }
    let tools = list["tools"].as_array().unwrap();
    assert_eq!(tools.iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>(), TOOLS);
    for t in tools {
        assert_eq!((&t["inputSchema"]["type"], &t["inputSchema"]["additionalProperties"]), (&"object".into(), &false.into()), "{t}");
        assert_eq!(t["annotations"]["readOnlyHint"], true);
        let text = t.to_string();
        assert!(!text.contains("$ref") && !text.contains("oneOf"), "a client may not resolve these: {t}");
    }
    assert_eq!(c.call("list_recordings", json!({}))["resultType"], "complete");

    assert_eq!(c.error_code("ping", json!({})), -32601, "this version has no ping");
    assert_eq!(c.error_code("tools/paint", json!({})), -32601);
    c.meta["io.modelcontextprotocol/protocolVersion"] = "1900-01-01".into();
    let error = c.request("tools/list", json!({}))["error"].clone();
    assert_eq!((&error["code"], &error["data"]), (&(-32022).into(), &json!({ "supported": ["2026-07-28"], "requested": "1900-01-01" })));
    c.meta = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28" });
    assert_eq!(c.error_code("tools/list", json!({})), -32602, "the client's capabilities are required");
    c.meta = Value::Null;
    assert_eq!(c.error_code("tools/list", json!({})), -32602, "neither a version nor a handshake");
}

#[test]
fn an_older_client_starts_with_initialize() {
    let lib = Lib::new();
    for (asked, answered) in [("2025-11-25", "2025-11-25"), ("2025-06-18", "2025-06-18"), ("2024-11-05", "2025-11-25"), ("2026-07-28", "2025-11-25")] {
        let mut c = Client::start(&lib);
        assert_eq!(c.request("ping", json!({}))["result"], json!({}), "ping works before the handshake");
        let hello = c.request("initialize", json!({ "protocolVersion": asked, "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } }))["result"].clone();
        assert_eq!(hello["protocolVersion"], answered, "asked for {asked}");
        assert_eq!(hello["serverInfo"]["name"], "showtell");
        assert!(hello["capabilities"]["tools"].is_object() && hello["instructions"].is_string());
        c.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        // The notification got no reply, or this would read it.
        let list = c.request("tools/list", json!({}))["result"].clone();
        assert_eq!(list["tools"].as_array().unwrap().len(), TOOLS.len());
        assert!(list["resultType"].is_null(), "a field of the next version");
        assert_eq!(c.ok("list_recordings", json!({ "limit": null })).len(), 1);
        assert_eq!(c.error_code("server/discover", json!({})), -32601);
        assert_eq!(c.close(), Some(0));
    }
    assert_eq!(Client::start(&lib).error_code("initialize", json!({})), -32602);
}

#[test]
fn recordings_are_listed_shown_and_searched() {
    let lib = Lib::new();
    std::fs::create_dir_all(lib.0.join("unfinished.showtell")).unwrap();
    let mut c = Client::current(&lib);

    let rows = parsed(&c.ok("list_recordings", json!({}))[0]);
    assert_eq!(rows.as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), [WALK, MEET]);
    assert_eq!(rows[1]["path"], lib.0.join("meeting.showtell").to_str().unwrap());
    let one = c.ok("list_recordings", json!({ "query": "checkout", "mode": "meeting" }));
    assert_eq!((one.len(), &parsed(&one[0])[0]["id"]), (1, &MEET.into()));
    assert!(text(&c.ok("list_recordings", json!({ "limit": 1 }))[1]).contains("1 of 2"));
    assert!(text(&c.ok("list_recordings", json!({ "since": "1s" }))[1]).contains("no recordings match"));

    let whole = c.ok("get_recording", json!({ "id": "meeting" }));
    let (manifest, readme) = (parsed(&whole[0]), text(&whole[1]));
    assert_eq!((&manifest["id"], &manifest["path"]), (&MEET.into(), &rows[1]["path"]));
    assert!(Path::new(manifest["frames"][0]["file"].as_str().unwrap()).is_file());
    assert_eq!(readme, std::fs::read_to_string(lib.0.join("meeting.showtell/README.md")).unwrap());
    assert_eq!(c.ok("latest_recording", json!({ "mode": "meeting" })), whole);
    assert_eq!(c.ok("latest_recording", json!({})), c.ok("get_recording", json!({ "id": WALK })));
    let moment = parsed(&c.ok("get_recording", json!({ "id": "meeting@m2" }))[0]);
    assert_eq!((&moment["t_ms"], &moment["frame"]["id"]), (&23500.into(), &"f04".into()));

    let hits = parsed(&c.ok("search_transcripts", json!({ "query": "Login page!" }))[0]);
    assert_eq!((&hits[0]["id"], &hits[0]["t_ms"], &hits[1]["id"]), (&WALK.into(), &1440.into(), &MEET.into()));
    let cut = c.ok("search_transcripts", json!({ "query": "login page", "speakers": ["You"], "limit": 1 }));
    assert_eq!((parsed(&cut[0]).as_array().unwrap().len(), text(&cut[1])), (1, "showing 1 of 2 matches; raise limit for more"));
    let none = c.ok("search_transcripts", json!({ "query": "zebra" }));
    assert_eq!(parsed(&none[0]), json!([]));
    assert!(text(&none[1]).contains("nobody says \"zebra\" in the 2 recordings"));
}

#[test]
fn a_search_for_several_speakers_takes_recordings_that_have_only_one() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let alone = c.ok("search_transcripts", json!({ "query": "top right corner", "speakers": ["you"] }));
    assert!(!parsed(&alone[0]).as_array().unwrap().is_empty());
    assert_eq!(c.ok("search_transcripts", json!({ "query": "top right corner", "speakers": ["you", "call"] })), alone);
    let slip = c.ok("search_transcripts", json!({ "query": "top right corner", "speakers": ["you", "priya"] }));
    assert_eq!((&slip[0], text(&slip[1])), (&alone[0], "no recording has a speaker \"priya\""));
}

#[test]
fn a_broken_recording_is_named_and_does_not_hide_the_others() {
    let lib = Lib::new();
    std::fs::write(lib.0.join("meeting.showtell/transcript.json"), "{").unwrap();
    let mut c = Client::current(&lib);
    for (tool, arguments) in [("list_recordings", json!({})), ("search_transcripts", json!({ "query": "login page" }))] {
        let content = c.ok(tool, arguments);
        assert_eq!(parsed(&content[0])[0]["id"], WALK);
        assert!(text(&content[1]).starts_with("skipped a recording: ") && text(&content[1]).contains("meeting.showtell"));
    }
}

#[test]
fn a_newest_recording_that_cannot_be_read_is_named_with_the_one_before() {
    let lib = Lib::new();
    lib.add_unreadable("newer.showtell", |m| (m.id, m.created_at) = ("NEWER".into(), "2026-12-20T00:00:00Z".into()));
    let mut c = Client::current(&lib);
    let named = |said: &str| said.contains("skipped a recording: ") && said.contains("newer.showtell") && said.contains("hologram");
    for (tool, arguments) in [
        ("latest_recording", json!({})),
        ("get_recording", json!({ "id": "latest" })),
        ("get_recording", json!({ "id": "latest@0:01" })),
        ("get_transcript", json!({ "id": "latest" })),
        ("get_annotations", json!({ "id": "latest" })),
        ("get_frame", json!({ "id": "latest", "t_ms": 1000 })),
        ("get_frames_near", json!({ "id": "latest", "t_ms": 1000 })),
    ] {
        let answer = c.ok(tool, arguments);
        assert!(answer.len() > 1 && named(text(answer.last().unwrap())), "{tool}");
    }
    assert!(named(&c.turned_down("get_frame", json!({ "id": "latest", "frame_id": "a99" }))));
    assert!(c.turned_down("get_recording", json!({ "id": "NEWER" })).contains("hologram"));
    // A file has no room for a remark, and giving that of another recording would pass for the latest.
    let error = c.request("resources/read", json!({ "uri": "showtell://recordings/latest/README.md" }))["error"]["message"].clone();
    assert!(error.as_str().unwrap().contains("newer.showtell"), "{error}");
    assert!(c.request("resources/read", json!({ "uri": format!("showtell://recordings/{WALK}/README.md") }))["result"].is_object());
}

#[test]
fn words_and_drawings_come_in_parts() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let slice = parsed(&c.ok("get_transcript", json!({ "id": "meeting", "start_ms": 10000, "end_ms": 17000 }))[0]);
    assert_eq!(slice["segments"][1], json!({ "start_ms": 15600, "end_ms": 17040, "speaker": "call", "text": "The payment step." }));
    let mut said = |arguments: Value| c.ok("get_transcript", arguments);
    let you = "0:22.52 You: Here is the login page on a narrow window.\n";
    assert_eq!(text(&said(json!({ "id": "meeting", "format": "text", "speakers": ["YOU"] }))[0]), you);
    assert_eq!(text(&said(json!({ "id": "meeting", "format": "text", "tracks": ["mic"] }))[0]), you);
    let words = parsed(&said(json!({ "id": "meeting@m2", "format": "words", "tracks": ["mic"] }))[0]);
    assert_eq!(words["words"][0], json!({ "start_ms": 22520, "end_ms": 22920, "text": "Here", "track": "mic", "speaker": "you" }));
    let silence = said(json!({ "id": "meeting", "start_ms": 0, "end_ms": 100 }));
    assert_eq!((parsed(&silence[0])["segments"].clone(), text(&silence[1])), (json!([]), "nothing was said there"));

    let mut ids = |arguments: Value| -> Vec<String> {
        parsed(&c.ok("get_annotations", arguments)[0]).as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(ids(json!({ "id": "latest" })), ["a1", "m1", "a2", "a3", "a4"]);
    assert_eq!(ids(json!({ "id": "latest", "kinds": ["box", "mark"] })), ["a1", "m1"]);
    assert_eq!(ids(json!({ "id": "latest", "start_ms": 9600, "end_ms": 14700 })), ["m1", "a2"]);
    assert_eq!(ids(json!({ "id": "latest@a3" })), ["a3"]);
    assert!(ids(json!({ "id": "latest", "end_ms": 1 })).is_empty());
}

#[test]
fn words_without_times_are_said_to_be_missing() {
    let lib = Lib::new();
    let dir = lib.0.join("meeting.showtell");
    let (m, mut t) = read_bundle(&dir).unwrap();
    let all = t.segments.len();
    let mut c = Client::current(&lib);
    let mut words = |id: &str| c.ok("get_transcript", json!({ "id": id, "format": "words" }));
    assert_eq!(words("meeting").len(), 1, "every word has its time");

    // The way an imported VTT is kept: what was said in each cue, and no words.
    let untimed = |t: &mut showtell_core::Transcript, n: usize| t.segments.iter_mut().rev().take(n).for_each(|s| s.words = None);
    untimed(&mut t, 1);
    write_bundle_files(&dir, &m, &t).unwrap();
    let some = words("meeting");
    assert!(!parsed(&some[0])["words"].as_array().unwrap().is_empty());
    assert!(text(&some[1]).starts_with(&format!("1 of the {all} lines there have no word times")), "{some:?}");

    untimed(&mut t, all);
    t.words.clear();
    write_bundle_files(&dir, &m, &t).unwrap();
    let none = words("meeting");
    assert_eq!(parsed(&none[0])["words"], json!([]));
    assert!(text(&none[1]).starts_with(&format!("{all} of the {all} lines there have no word times")), "{none:?}");
    let segments = c.ok("get_transcript", json!({ "id": "meeting" }));
    assert_eq!((segments.len(), parsed(&segments[0])["segments"].as_array().unwrap().len()), (1, all));
}

#[test]
fn frames_come_as_pictures_no_larger_than_asked() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let file = lib.0.join("walkthrough.showtell/frames/f02.png");
    for arguments in [json!({ "id": "latest", "frame_id": "f02" }), json!({ "id": "latest", "frame_id": "a1" }), json!({ "id": "latest", "t_ms": 5000 }), json!({ "id": "latest@0:05.9" })] {
        let frame = c.ok("get_frame", arguments.clone());
        let row = parsed(&frame[0]);
        assert_eq!((&row["id"], &row["path"], &row["annotations"]), (&"f02".into(), &file.to_str().unwrap().into(), &json!(["a1"])), "{arguments}");
        assert!(row["said"][0]["text"].as_str().unwrap().contains("top right corner"));
        assert_eq!(png(&frame[1]), std::fs::read(&file).unwrap(), "a picture that fits is sent untouched");
    }
    for (max_edge, expected) in [(1280, (1280, 800)), (640, (640, 400)), (333, (333, 208)), (1, (1, 1))] {
        let frame = c.ok("get_frame", json!({ "id": "latest", "frame_id": "f02", "max_edge": max_edge }));
        assert_eq!(size(&png(&frame[1])), expected);
        assert_eq!(text(&frame[0]).contains("scaled down to"), max_edge < 1280);
    }

    let near = c.ok("get_frames_near", json!({ "id": "latest", "t_ms": 9600 }));
    assert_eq!(near.iter().step_by(2).map(|r| parsed(r)["id"].clone()).collect::<Vec<_>>(), ["f02", "f03"]);
    assert!(near.iter().skip(1).step_by(2).all(|p| size(&png(p)) == (1280, 800)));
    // f01, f04, f05 and f06 are further from a2 than f03 is.
    let two = c.ok("get_frames_near", json!({ "id": "latest@a2", "window_ms": 20000, "limit": 2, "max_edge": 100 }));
    assert_eq!([&two[0], &two[2]].map(|r| serde_json::from_str::<Value>(text(r).lines().next().unwrap()).unwrap()["id"].clone()), ["f04", "f05"]);
    assert_eq!((size(&png(&two[1])), text(&two[4])), ((100, 63), "showing the nearest 2 of 6 frames; raise limit for more"));
}

#[test]
fn a_crop_and_an_exact_frame_come_from_the_video() {
    let lib = Lib::new();
    let cache = lib.0.join("walkthrough.showtell/.cache");
    let mut c = Client::current(&lib);
    for arguments in [json!({ "id": "latest@a1", "crop": true }), json!({ "id": "latest", "frame_id": "a1", "crop": true })] {
        let crop = c.ok("get_frame", arguments);
        let row = parsed(&crop[0]);
        assert_eq!(row["crop"], json!([1048, 0, 232, 126]));
        assert_eq!(std::fs::read(row["path"].as_str().unwrap()).unwrap(), png(&crop[1]));
        assert_eq!(size(&png(&crop[1])), (232, 126));
    }
    let cli = lib.command(&["frames", "latest@a1", "--crop", "--path"]).output().unwrap();
    assert!(Path::new(String::from_utf8(cli.stdout).unwrap().trim()).starts_with(&cache));
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1, "the command and the tool share the file");

    let exact = c.ok("get_frame", json!({ "id": "latest", "t_ms": 12500 }));
    assert_eq!(parsed(&exact[0])["path"], cache.join("t0012500.png").to_str().unwrap());
    assert_eq!(size(&png(&exact[1])), (1280, 800));
    assert!(c.turned_down("get_frame", json!({ "id": "latest", "t_ms": 5900, "crop": true })).contains("id of a drawing or mark"));
    assert!(c.turned_down("get_frame", json!({ "id": "meeting@m1", "crop": true })).contains("no place on the screen"));
}

#[test]
fn a_clean_frame_is_the_copy_without_drawings() {
    let lib = Lib::new();
    // f01 was taken before anything was drawn, so it stands in for the copy of f02 without the box.
    lib.add("clean.showtell", |m| {
        m.id = "CLEAN".into();
        m.frames[1].clean_file = Some("frames/f02.clean.png".into());
    });
    let (from, to) = (lib.0.join("walkthrough.showtell/frames/f01.png"), lib.0.join("clean.showtell/frames"));
    std::fs::create_dir_all(&to).unwrap();
    std::fs::copy(&from, to.join("f02.clean.png")).unwrap();

    let mut c = Client::current(&lib);
    let whole = c.ok("get_frame", json!({ "id": "CLEAN@a1", "clean": true }));
    assert_eq!(png(&whole[1]), std::fs::read(&from).unwrap());
    assert_eq!(parsed(&whole[0])["path"], to.join("f02.clean.png").to_str().unwrap());

    // The left edge of the box runs through (1112, 30), which is (64, 30) in the crop.
    let pixel = |png: &[u8], x: u32| Pixmap::decode_png(png).unwrap().pixel(x, 30).unwrap();
    let crop = png(&c.ok("get_frame", json!({ "id": "CLEAN@a1", "clean": true, "crop": true }))[1]);
    assert_eq!((size(&crop), pixel(&crop, 64)), ((232, 126), pixel(&std::fs::read(&from).unwrap(), 1112)));
    assert_ne!(pixel(&crop, 64), pixel(&std::fs::read(from.with_file_name("f02.png")).unwrap(), 1112));

    assert!(c.turned_down("get_frame", json!({ "id": "CLEAN@a2", "clean": true })).contains("only f02 have a copy"));
    assert!(c.turned_down("get_frame", json!({ "id": "walkthrough@a1", "clean": true })).contains("kept no copy without them"));
}

#[test]
fn files_of_a_recording_are_resources_but_video_and_audio_are_not() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    assert_eq!(c.request("server/discover", json!({}))["result"]["capabilities"]["resources"], json!({ "listChanged": true }));
    let list = c.request("resources/list", json!({}))["result"].clone();
    assert_eq!((&list["ttlMs"], &list["cacheScope"]), (&0.into(), &"private".into()));
    let listed: Vec<&str> = list["resources"].as_array().unwrap().iter().map(|r| r["uri"].as_str().unwrap()).collect();
    assert_eq!(listed, [WALK, MEET].map(|id| format!("showtell://recordings/{id}/README.md")));
    let templates = c.request("resources/templates/list", json!({}))["result"]["resourceTemplates"].clone();
    assert_eq!(templates[0]["uriTemplate"], "showtell://recordings/{id}/{+file}");

    let dir = lib.0.join("walkthrough.showtell");
    for (file, mime) in [
        ("README.md", "text/markdown"),
        ("manifest.json", "application/json"),
        ("transcript.json", "application/json"),
        ("captions.vtt", "text/vtt"),
        ("contact-sheet.png", "image/png"),
        ("frames/f01.png", "image/png"),
    ] {
        let uri = format!("showtell://recordings/{WALK}/{file}");
        let contents = c.request("resources/read", json!({ "uri": uri }))["result"]["contents"].clone();
        assert_eq!((contents.as_array().unwrap().len(), &contents[0]["uri"], &contents[0]["mimeType"]), (1, &uri.into(), &mime.into()));
        let got = match contents[0]["blob"].as_str() {
            Some(blob) => STANDARD.decode(blob).unwrap(),
            None => contents[0]["text"].as_str().unwrap().into(),
        };
        assert_eq!((got, contents[0]["blob"].is_string()), (std::fs::read(dir.join(file)).unwrap(), mime == "image/png"), "{file}");
    }

    std::fs::write(dir.join("notes.md"), "not in the manifest").unwrap();
    std::fs::write(lib.0.join("secret.vtt"), "outside").unwrap();
    for file in ["video.mp4", "audio/mic.wav", "notes.md", "../secret.vtt", "frames/../manifest.json", ""] {
        let uri = format!("showtell://recordings/{WALK}/{file}");
        let error = c.request("resources/read", json!({ "uri": uri }))["error"].clone();
        assert_eq!((&error["code"], &error["data"]["uri"]), (&(-32602).into(), &uri.into()), "{file}: {error}");
    }
    for uri in ["showtell://recordings/nothing/README.md", "showtell://recordings", "file:///etc/hostname"] {
        assert_eq!(c.error_code("resources/read", json!({ "uri": uri })), -32602, "{uri}");
    }
    assert_eq!(c.error_code("resources/read", json!({})), -32602);

    let mut old = Client::start(&lib);
    old.request("initialize", json!({ "protocolVersion": "2025-11-25" }));
    assert_eq!(old.error_code("resources/read", json!({ "uri": "showtell://recordings/nothing/README.md" })), -32002);
}

#[test]
fn a_subscription_hears_of_a_new_recording_until_it_is_cancelled() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let params = |c: &Client, wanted: Value| json!({ "_meta": c.meta, "notifications": wanted });
    let listen = |c: &mut Client, id: Value, wanted: Value| {
        let params = params(c, wanted);
        c.raw(json!({ "jsonrpc": "2.0", "id": id, "method": "subscriptions/listen", "params": params }).to_string())
    };
    let opened = |id: Value, carries: Value| {
        json!({ "jsonrpc": "2.0", "method": "notifications/subscriptions/acknowledged",
            "params": { "_meta": { "io.modelcontextprotocol/subscriptionId": id }, "notifications": carries } })
    };
    let wanted = json!({ "resourcesListChanged": true, "toolsListChanged": true });
    assert_eq!(listen(&mut c, "one".into(), wanted.clone()), opened("one".into(), json!({ "resourcesListChanged": true })));
    assert_eq!(listen(&mut c, 2.into(), wanted), opened(2.into(), json!({ "resourcesListChanged": true })));
    assert_eq!(listen(&mut c, 3.into(), json!({ "toolsListChanged": true })), opened(3.into(), json!({})));
    assert_eq!(listen(&mut c, 4.into(), Value::Null)["error"]["code"], -32602);

    // A folder without its manifest is still being written, and is not news.
    std::fs::create_dir_all(lib.0.join("new.showtell")).unwrap();
    assert!(c.lines.recv_timeout(Duration::from_millis(2500)).is_err());
    lib.add("new.showtell", |m| m.id = "NEW".into());
    let changed = |id: Value| json!({ "jsonrpc": "2.0", "method": "notifications/resources/list_changed", "params": { "_meta": { "io.modelcontextprotocol/subscriptionId": id } } });
    assert_eq!([c.read(), c.read()], [changed("one".into()), changed(2.into())]);
    assert_eq!(c.request("resources/list", json!({}))["result"]["resources"].as_array().unwrap().len(), 3);

    c.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"one"}}"#);
    c.request("tools/list", json!({}));
    std::fs::remove_dir_all(lib.0.join("new.showtell")).unwrap();
    assert_eq!(c.read(), changed(2.into()));
    assert!(c.lines.recv_timeout(Duration::from_millis(1500)).is_err(), "the cancelled one is quiet");
    assert_eq!(c.close(), Some(0));
}

#[test]
fn an_older_client_hears_of_a_new_recording_after_the_handshake() {
    let lib = Lib::new();
    let mut c = Client::start(&lib);
    c.request("initialize", json!({ "protocolVersion": "2025-06-18" }));
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    c.request("ping", json!({}));
    lib.add("new.showtell", |m| m.id = "NEW".into());
    assert_eq!(c.read(), json!({ "jsonrpc": "2.0", "method": "notifications/resources/list_changed" }));
    assert_eq!(c.error_code("subscriptions/listen", json!({ "notifications": {} })), -32601, "a method of the next version");
}

#[test]
fn what_a_model_gets_wrong_is_an_answer_it_can_read() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    for (tool, arguments, says) in [
        ("get_recording", json!({ "id": "nothing" }), "no recording matches \"nothing\""),
        ("get_recording", json!({ "id": "01JFB" }), "matches 2 recordings"),
        ("get_recording", json!({}), "missing field `id`"),
        ("get_recording", json!({ "id": "latest", "recording": "x" }), "unknown field `recording`"),
        ("get_transcript", json!({ "id": "latest", "start_ms": "soon" }), "\"soon\""),
        ("get_transcript", json!({ "id": "latest", "start_ms": 900000 }), "past the end"),
        ("get_transcript", json!({ "id": "latest", "start_ms": 2000, "end_ms": 1000 }), "before the end"),
        ("get_transcript", json!({ "id": "latest@a1", "end_ms": 1000 }), "not both"),
        ("get_transcript", json!({ "id": "latest", "speakers": ["priya"] }), "it has You (you)"),
        ("get_annotations", json!({ "id": "latest", "kinds": ["circle"] }), "unknown variant `circle`"),
        ("get_annotations", json!({ "id": "latest@a9" }), "\"a9\" is not a time"),
        ("get_frame", json!({ "id": "latest" }), "name one moment"),
        ("get_frame", json!({ "id": "latest@a1", "t_ms": 1 }), "name one moment"),
        ("get_frame", json!({ "id": "latest@a1", "max_edge": 0 }), "at least 1"),
        ("get_frames_near", json!({ "id": "latest" }), "name one moment"),
        ("list_recordings", json!({ "since": "yesterday" }), "7d"),
        ("latest_recording", json!({ "mode": "import" }), "no recording of that mode"),
        ("search_transcripts", json!({ "query": "..." }), "no words"),
    ] {
        let said = c.turned_down(tool, arguments.clone());
        assert!(said.contains(says), "{tool} {arguments}: {said}");
    }
    let unknown = c.request("tools/call", json!({ "name": "delete_recording", "arguments": {} }))["error"].clone();
    assert_eq!((&unknown["code"], &unknown["message"]), (&(-32602).into(), &"Unknown tool: delete_recording".into()));
    assert_eq!(c.error_code("tools/call", json!({ "arguments": {} })), -32602);
    assert_eq!(c.error_code("tools/call", json!({ "name": "get_frame", "arguments": [1] })), -32602);
}

#[test]
fn a_bad_message_gets_an_error_and_the_next_one_an_answer() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    for (line, code) in [
        (&b"{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\""[..], -32700),
        (b"hello", -32700),
        (b"\"\xff\xfe\"", -32700),
        (br#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, -32600),
        (b"7", -32600),
        (br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#, -32600),
        (br#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#, -32600),
    ] {
        let reply = c.raw(line);
        assert_eq!(reply["error"]["code"], code, "{}", String::from_utf8_lossy(line));
        assert!(reply.get("id").is_none(), "there was no id to repeat: {reply}");
    }
    let old = c.raw(r#"{"jsonrpc":"1.0","id":"x","method":"ping"}"#);
    assert_eq!((&old["id"], &old["error"]["code"]), (&"x".into(), &(-32600).into()));
    // None of these may be answered, so the next reply is the one to the ping.
    c.send("");
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":99}}"#);
    c.send(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"nothing"}}"#);
    c.send(r#"{"jsonrpc":"2.0","id":4,"result":{}}"#);
    assert_eq!(c.raw(r#"{"jsonrpc":"2.0","id":"last","method":"ping"}"#), json!({ "jsonrpc": "2.0", "id": "last", "result": {} }));
    assert_eq!(c.close(), Some(0));
}

#[test]
fn the_server_ends_when_the_client_goes_away() {
    let lib = Lib::new();
    assert_eq!(Client::start(&lib).close(), Some(0), "a client that says nothing");
    let mut c = Client::current(&lib);
    c.ok("list_recordings", json!({}));
    assert_eq!(c.close(), Some(0));

    // A client that stops reading first. The shell closes the far end of stdout before the server writes.
    let server = lib.command(&["mcp"]);
    let mut sh = Command::new("sh");
    sh.arg("-c").arg(r#"(sleep 0.3; echo '{"jsonrpc":"2.0","id":1,"method":"ping"}'; sleep 30) | { "$0" mcp; echo "$?" >&2; } | true"#).arg(server.get_program());
    let started = Instant::now();
    let mut sh = sh.stderr(Stdio::piped()).spawn().unwrap();
    let mut code = String::new();
    BufReader::new(sh.stderr.take().unwrap()).read_line(&mut code).unwrap();
    assert_eq!(code, "0\n");
    assert!(started.elapsed() < PATIENCE);
    let _ = sh.kill();
    let _ = sh.wait();
}

/// Every file outside `.cache/`, with its content.
fn files(dir: &Path, into: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        match e.path() {
            p if p.ends_with(".cache") => {}
            p if p.is_dir() => files(&p, into),
            p => drop(into.insert(p.clone(), std::fs::read(&p).unwrap())),
        }
    }
}

#[test]
fn nothing_but_the_cache_is_written() {
    let lib = Lib::new();
    let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
    files(&lib.0, &mut before);
    let mut c = Client::current(&lib);
    for (tool, arguments) in [
        ("list_recordings", json!({})),
        ("latest_recording", json!({})),
        ("get_transcript", json!({ "id": "latest" })),
        ("get_annotations", json!({ "id": "latest" })),
        ("get_frame", json!({ "id": "latest", "t_ms": 12500, "max_edge": 50 })),
        ("get_frame", json!({ "id": "latest@a2", "crop": true })),
        ("get_frames_near", json!({ "id": "latest", "t_ms": 12500 })),
        ("search_transcripts", json!({ "query": "login" })),
    ] {
        c.ok(tool, arguments);
    }
    assert_eq!(c.close(), Some(0));
    files(&lib.0, &mut after);
    assert!(before == after);
}
