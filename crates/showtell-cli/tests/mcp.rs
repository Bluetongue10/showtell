//! `showtell mcp` over a real pipe, as a client runs it.

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
use common::{repro_steps, Lib, MEET, WALK};
use serde_json::{json, Value};
use showtell_core::bundle::{read_bundle, write_bundle_files};
use tiny_skia::Pixmap;

const PATIENCE: Duration = Duration::from_secs(30);
const TOOLS: [&str; 10] = [
    "get_brief",
    "wait_for_recording",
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
        Client::from(lib.command(&["mcp"]))
    }

    /// A client of the server that `command` starts.
    fn from(mut command: Command) -> Client {
        let mut server = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let out = BufReader::new(server.stdout.take().unwrap());
        let (send, lines) = channel();
        std::thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|l| send.send(l)));
        Client { stdin: server.stdin.take(), server, lines, last_id: 0, meta: Value::Null }
    }

    /// A client that names the current version in every request.
    fn current(lib: &Lib) -> Client {
        Client::current_of(lib.command(&["mcp"]))
    }

    fn current_of(command: Command) -> Client {
        let mut c = Client::from(command);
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

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.ask(method, params);
        self.answer()
    }

    /// Sends a request and does not wait for the reply, which `answer` reads.
    fn ask(&mut self, method: &str, mut params: Value) {
        self.last_id += 1;
        if !self.meta.is_null() {
            params["_meta"] = self.meta.clone();
        }
        self.send(json!({ "jsonrpc": "2.0", "id": self.last_id, "method": method, "params": params }).to_string());
    }

    fn answer(&mut self) -> Value {
        let reply = self.read();
        assert_eq!((&reply["jsonrpc"], &reply["id"]), (&"2.0".into(), &self.last_id.into()));
        reply
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.ask_tool(tool, arguments);
        self.result()
    }

    fn ask_tool(&mut self, tool: &str, arguments: Value) {
        self.ask("tools/call", json!({ "name": tool, "arguments": arguments }));
    }

    fn result(&mut self) -> Value {
        let reply = self.answer();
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

/// `args` with the fields of `more` added.
fn with(args: &Value, more: Value) -> Value {
    let mut args = args.clone();
    args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    args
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
    assert!(found["instructions"].as_str().unwrap().contains("get_brief"));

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
        let frame = c.ok("get_frame", with(&arguments, json!({ "format": "png" })));
        let row = parsed(&frame[0]);
        assert_eq!((&row["id"], &row["path"], &row["annotations"]), (&"f02".into(), &file.to_str().unwrap().into(), &json!(["a1"])), "{arguments}");
        assert!(row["said"][0]["text"].as_str().unwrap().contains("top right corner"));
        assert_eq!(png(&frame[1]), std::fs::read(&file).unwrap(), "a picture that fits is sent untouched");
    }
    for (max_edge, expected) in [(1280, (1280, 800)), (640, (640, 400)), (333, (333, 208)), (1, (1, 1))] {
        let frame = c.ok("get_frame", json!({ "id": "latest", "frame_id": "f02", "max_edge": max_edge, "format": "png" }));
        assert_eq!(size(&png(&frame[1])), expected);
        assert_eq!(text(&frame[0]).contains("scaled down to"), max_edge < 1280);
    }

    let near = c.ok("get_frames_near", json!({ "id": "latest", "t_ms": 9600, "format": "png" }));
    assert_eq!(near.iter().step_by(2).map(|r| parsed(r)["id"].clone()).collect::<Vec<_>>(), ["f02", "f03"]);
    assert!(near.iter().skip(1).step_by(2).all(|p| size(&png(p)) == (1280, 800)));
    // f01, f04, f05 and f06 are further from a2 than f03 is.
    let two = c.ok("get_frames_near", json!({ "id": "latest@a2", "window_ms": 20000, "limit": 2, "max_edge": 100, "format": "png" }));
    assert_eq!([&two[0], &two[2]].map(|r| serde_json::from_str::<Value>(text(r).lines().next().unwrap()).unwrap()["id"].clone()), ["f04", "f05"]);
    assert_eq!((size(&png(&two[1])), text(&two[4])), ((100, 63), "showing the nearest 2 of 6 frames; raise limit for more"));
}

#[test]
fn a_crop_and_an_exact_frame_come_from_the_video() {
    let lib = Lib::new();
    let cache = lib.0.join("walkthrough.showtell/.cache");
    let mut c = Client::current(&lib);
    for arguments in [json!({ "id": "latest@a1", "crop": true, "format": "png" }), json!({ "id": "latest", "frame_id": "a1", "crop": true, "format": "png" })] {
        let crop = c.ok("get_frame", arguments);
        let row = parsed(&crop[0]);
        assert_eq!(row["crop"], json!([1048, 0, 232, 126]));
        assert_eq!(std::fs::read(row["path"].as_str().unwrap()).unwrap(), png(&crop[1]));
        assert_eq!(size(&png(&crop[1])), (232, 126));
    }
    let cli = lib.command(&["frames", "latest@a1", "--crop", "--path"]).output().unwrap();
    assert!(Path::new(String::from_utf8(cli.stdout).unwrap().trim()).starts_with(&cache));
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1, "the command and the tool share the file");

    let exact = c.ok("get_frame", json!({ "id": "latest", "t_ms": 12500, "format": "png" }));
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
    let whole = c.ok("get_frame", json!({ "id": "CLEAN@a1", "clean": true, "format": "png" }));
    assert_eq!(png(&whole[1]), std::fs::read(&from).unwrap());
    assert_eq!(parsed(&whole[0])["path"], to.join("f02.clean.png").to_str().unwrap());

    // The left edge of the box runs through (1112, 30), which is (64, 30) in the crop.
    let pixel = |png: &[u8], x: u32| Pixmap::decode_png(png).unwrap().pixel(x, 30).unwrap();
    let crop = png(&c.ok("get_frame", json!({ "id": "CLEAN@a1", "clean": true, "crop": true, "format": "png" }))[1]);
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
        ("get_brief", json!({ "id": "nothing" }), "no recording matches \"nothing\""),
        ("get_brief", json!({ "id": "latest@a1" }), "takes a whole recording"),
        ("get_brief", json!({ "budget_tokens": 999 }), "at least 1000"),
        ("get_brief", json!({ "format": "gif" }), "unknown variant `gif`"),
        ("get_brief", json!({ "max_edge": 0 }), "at least 1"),
        ("wait_for_recording", json!({ "timeout_ms": 600001 }), "at most 600000"),
        ("wait_for_recording", json!({ "after": "nothing", "timeout_ms": 1 }), "no recording matches \"nothing\""),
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
        ("get_brief", json!({})),
        ("wait_for_recording", json!({ "after": "none" })),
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

// ---------------------------------------------------------------- the brief

/// The tokens that the server estimates for content: a byte in four for text, and a picture's
/// width times height over 750.
fn tokens(content: &[Value]) -> usize {
    content
        .iter()
        .map(|c| match c["type"].as_str().unwrap() {
            "text" => text(c).len().div_ceil(4),
            _ => {
                let (w, h) = jpeg_size(&jpeg(c));
                (w * h).div_ceil(750) as usize
            }
        })
        .sum()
}

fn jpeg(content: &Value) -> Vec<u8> {
    assert_eq!((&content["type"], &content["mimeType"]), (&"image".into(), &"image/jpeg".into()));
    let bytes = STANDARD.decode(content["data"].as_str().unwrap()).unwrap();
    assert_eq!((&bytes[..3], &bytes[bytes.len() - 2..]), (&[0xff, 0xd8, 0xff][..], &[0xff, 0xd9][..]), "a JPEG starts and ends with its markers");
    bytes
}

/// The sides in a JPEG's start-of-frame segment.
fn jpeg_size(jpeg: &[u8]) -> (u32, u32) {
    let mut at = 2;
    while at + 9 < jpeg.len() {
        let len = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        if (0xc0..=0xc2).contains(&jpeg[at + 1]) {
            let side = |i: usize| u32::from(u16::from_be_bytes([jpeg[at + i], jpeg[at + i + 1]]));
            return (side(7), side(5));
        }
        at += 2 + len;
    }
    panic!("no start of frame")
}

/// The pixels of a JPEG as 8-bit RGB, decoded by ffmpeg.
fn pixels(jpeg: &[u8]) -> Vec<u8> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let file = std::env::temp_dir().join(format!("showtell-brief-{}-{}.jpg", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&file, jpeg).unwrap();
    let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&file).args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

/// The rows of the pictures in a brief, with the content after each row.
fn pictures(brief: &[Value]) -> Vec<(Value, &Value)> {
    brief.windows(2).filter(|w| w[1]["type"] == "image").map(|w| (serde_json::from_str(text(&w[0]).lines().next().unwrap()).unwrap(), &w[1])).collect()
}

#[test]
fn a_brief_of_a_recording_without_words_says_why() {
    let lib = Lib::new();
    lib.without_words("walkthrough.showtell");
    let mut c = Client::current(&lib);
    let brief = c.ok("get_brief", json!({ "id": "walkthrough" }));
    let timeline = text(&brief[1]);
    for says in ["No mic audio: the microphone \"USB Audio\" is not connected.", "No transcript: transcription failed (the speech model could not be loaded).", "box a1 at (1112, 10)"] {
        assert!(timeline.contains(says), "{says} is not in {timeline}");
    }
    assert!(!pictures(&brief).is_empty(), "the pictures still come");
    let words = c.ok("get_transcript", json!({ "id": "walkthrough" }));
    assert!(text(words.last().unwrap()).starts_with("No mic audio: "), "{words:?}");
}

#[test]
fn the_brief_is_one_answer_that_stays_within_its_budget() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let brief = c.ok("get_brief", json!({}));
    let meta = parsed(&brief[0]);
    assert_eq!((&meta["id"], &meta["budget_tokens"], &meta["problem"]), (&WALK.into(), &8000.into(), &Value::Null));
    assert_eq!(brief, c.ok("get_brief", json!({ "id": "latest", "budget_tokens": 8000 })), "latest and 8000 are the defaults");
    assert_eq!(brief, c.ok("get_brief", json!({ "id": "walkthrough" })));

    // The timeline has the words, the drawings with their places, and the frames.
    let timeline = text(&brief[1]);
    for says in ["Recording 01JFBFIXTUREWALKTHROUGH000", "box a1 at (1112, 10), 136x52", "arrow a2 from (900, 260) to (1120, 60)", "top right corner", "frame f02.png a1"] {
        assert!(timeline.contains(says), "{says} is not in {timeline}");
    }

    // The close-ups of the drawings come first, then the frames that show one, then the others.
    let shown = pictures(&brief);
    assert_eq!(shown.len(), meta["pictures"], "{meta}");
    let crops = shown.iter().take_while(|(row, _)| !row["crop"].is_null()).count();
    assert!(crops >= 3, "{crops} close-ups");
    assert!(shown[..crops].windows(2).all(|w| w[0].0["t_ms"].as_u64() <= w[1].0["t_ms"].as_u64()));
    let ids: Vec<&str> = shown[crops..].iter().map(|(row, _)| row["id"].as_str().unwrap()).collect();
    let manifest = parsed(&c.ok("get_recording", json!({ "id": "latest" }))[0]);
    let rank = |id: &&str| {
        let f = manifest["frames"].as_array().unwrap().iter().find(|f| f["id"] == *id).unwrap();
        (f["annotations"].as_array().unwrap().is_empty(), f["t"].as_u64().unwrap())
    };
    assert!(ids.windows(2).all(|w| rank(&w[0]) <= rank(&w[1])), "{ids:?}");
    assert!(shown.iter().all(|(row, _)| row["said"].as_array().unwrap().is_empty()), "the timeline has the words");

    // Six frames of 1280x800 cost 1,366 tokens each, which do not all fit in 8,000.
    let left_out: Vec<&str> = meta["left_out"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(!left_out.is_empty() && left_out.iter().all(|l| l.starts_with("frame ")), "{meta}");
    assert_eq!(shown.len() - crops + left_out.len(), 6);
    assert!(tokens(&brief) <= 8000, "{} tokens", tokens(&brief));
    assert!((tokens(&brief) as i64 - meta["estimated_tokens"].as_i64().unwrap()).abs() <= 1, "{meta}");
}

#[test]
fn a_larger_budget_brings_more_and_none_is_passed() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let mut shown = vec![];
    for budget in [1000, 1500, 3000, 4500, 8000, 12000, 50000] {
        let brief = c.ok("get_brief", json!({ "budget_tokens": budget }));
        let meta = parsed(&brief[0]);
        assert!(tokens(&brief) <= budget, "{budget}: {} tokens, {meta}", tokens(&brief));
        assert_eq!(meta["budget_tokens"], budget);
        let (pictures, left_out) = (meta["pictures"].as_u64().unwrap(), meta["left_out"].as_array().unwrap().len() as u64);
        shown.push(pictures);
        // Every picture that was wanted is either there or named.
        assert_eq!(pictures + left_out + meta["more_left_out"].as_u64().unwrap(), 5 + 6, "{budget}: {meta}");
    }
    assert!(shown.windows(2).all(|w| w[0] <= w[1]), "{shown:?}");
    assert_eq!(*shown.last().unwrap(), 11, "everything is there in 50,000");
    assert!(shown[0] < 6, "a 1,000 budget has room for close-ups, not for a frame of 1,366 tokens");

    let all = c.ok("get_brief", json!({ "budget_tokens": 50000 }));
    assert_eq!(parsed(&all[0])["left_out"], json!([]));
    assert_eq!(all.len(), 2 + 2 * 11);
}

#[test]
fn a_timeline_that_is_over_the_budget_is_cut_at_a_line() {
    let lib = Lib::new();
    lib.add("long.showtell", |m| {
        m.id = "LONG".into();
        let first = m.annotations[0].clone();
        for i in 0..300 {
            let mut more = first.clone();
            if let showtell_core::Annotation::Box { stroke } = &mut more {
                stroke.id = format!("x{i}");
            }
            m.annotations.push(more);
        }
    });
    let mut c = Client::current(&lib);
    let brief = c.ok("get_brief", json!({ "id": "LONG", "budget_tokens": 1000 }));
    assert_eq!(brief.len(), 2, "no room for a picture");
    let meta = parsed(&brief[0]);
    assert!(tokens(&brief) <= 1000, "{} tokens", tokens(&brief));
    assert_eq!((meta["pictures"].clone(), meta["left_out"].as_array().unwrap().len(), meta["more_left_out"].as_u64().unwrap() > 0), (0.into(), 10, true));
    let timeline = text(&brief[1]);
    assert!(timeline.contains("Cut to fit budget_tokens") && timeline.starts_with("# "));
    // The last line before the note is whole.
    let last = timeline.lines().rev().find(|l| l.starts_with(|c: char| c.is_ascii_digit())).unwrap();
    assert!(last.contains("box x") && last.ends_with("at (1112, 10), 136x52"), "{last}");
}

#[test]
fn the_brief_has_the_clicks_and_the_app_in_front_within_its_budget() {
    let lib = Lib::new();
    lib.add("steps.showtell", |m| {
        m.id = "STEPS".into();
        m.created_at = "2026-12-20T00:00:00Z".into();
        repro_steps(m);
    });
    let mut c = Client::current(&lib);
    for budget in [1000, 8000] {
        let brief = c.ok("get_brief", json!({ "budget_tokens": budget }));
        assert_eq!(parsed(&brief[0])["id"], "STEPS");
        assert!(tokens(&brief) <= budget, "{budget}: {} tokens", tokens(&brief));
        let timeline = text(&brief[1]);
        for says in ["0:00 in front: Firefox, \"Login · Acme\"", "0:07.12 clicked (1180, 36) in Firefox, \"Login · Acme\"", "0:13.4 right-clicked (300, 420) in Terminal, \"zsh\""] {
            assert!(timeline.contains(says), "{budget}: {says} is not in {timeline}");
        }
    }
    let manifest = parsed(&c.ok("get_recording", json!({ "id": "STEPS" }))[0]);
    assert_eq!(manifest["steps"][1], json!({ "kind": "click", "t": 7120, "button": "left", "at": [1180, 36], "app": "Firefox", "title": "Login · Acme" }));
}

#[test]
fn a_picture_is_a_jpeg_that_shows_the_frame() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let brief = c.ok("get_brief", json!({ "budget_tokens": 50000 }));
    let source = |id: &str| Pixmap::decode_png(&std::fs::read(lib.0.join(format!("walkthrough.showtell/frames/{id}.png"))).unwrap()).unwrap();
    let mut checked = 0;
    for (row, picture) in pictures(&brief).into_iter().filter(|(row, _)| row["crop"].is_null()) {
        let bytes = jpeg(picture);
        assert_eq!(jpeg_size(&bytes), (1280, 800), "{row}");
        let (rgb, source) = (pixels(&bytes), source(row["id"].as_str().unwrap()));
        assert_eq!(rgb.len(), 1280 * 800 * 3);
        let off: u64 = rgb.chunks(3).zip(source.pixels()).map(|(a, b)| u64::from(a[0].abs_diff(b.red())) + u64::from(a[1].abs_diff(b.green())) + u64::from(a[2].abs_diff(b.blue()))).sum();
        assert!(off / (1280 * 800 * 3) < 3, "{row}: a mean of {} off", off / (1280 * 800 * 3));
        checked += 1;
    }
    assert_eq!(checked, 6);

    // As png, the same brief is the pictures of the files, at the size they have.
    let exact = c.ok("get_brief", json!({ "budget_tokens": 50000, "format": "png" }));
    let frame = exact.iter().position(|c| c["type"] == "image" && size(&STANDARD.decode(c["data"].as_str().unwrap()).unwrap()) == (1280, 800)).unwrap();
    assert_eq!(png(&exact[frame]), std::fs::read(lib.0.join("walkthrough.showtell/frames/f02.png")).unwrap());
}

#[test]
fn a_screen_sized_frame_is_scaled_to_1568_and_is_smaller_as_a_jpeg() {
    let lib = Lib::new();
    let frames = lib.0.join("walkthrough.showtell/frames");
    // What a 1920x1200 screen looks like to a PNG encoder: colour that does not repeat.
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1920x1200:rate=1", "-frames:v", "1", "-pix_fmt", "rgb24"])
        .arg(frames.join("f02.png"))
        .status()
        .unwrap();
    assert!(made.success());
    let on_disk = std::fs::read(frames.join("f02.png")).unwrap();
    let mut c = Client::current(&lib);

    let default = c.ok("get_frame", json!({ "id": "latest", "frame_id": "f02" }));
    let bytes = jpeg(&default[1]);
    assert_eq!(jpeg_size(&bytes), (1568, 980));
    assert!(text(&default[0]).contains("scaled down to 1568x980. The file at path is 1920x1200"));
    assert!(bytes.len() * 2 < on_disk.len(), "{} bytes as a JPEG, {} as the PNG", bytes.len(), on_disk.len());

    let exact = c.ok("get_frame", json!({ "id": "latest", "frame_id": "f02", "format": "png", "max_edge": 1920 }));
    assert_eq!(png(&exact[1]), on_disk);
    let small = c.ok("get_frame", json!({ "id": "latest", "frame_id": "f02", "max_edge": 640 }));
    assert_eq!(jpeg_size(&jpeg(&small[1])), (640, 400));

    let near = c.ok("get_frames_near", json!({ "id": "latest@a1", "limit": 2 }));
    assert!(near.iter().skip(1).step_by(2).all(|p| jpeg_size(&jpeg(p)).0 <= 1568));
    let brief = c.ok("get_brief", json!({ "budget_tokens": 50000 }));
    assert!(pictures(&brief).iter().all(|(_, p)| jpeg_size(&jpeg(p)).0.max(jpeg_size(&jpeg(p)).1) <= 1568));
    assert!(tokens(&brief) <= 50000);
}

#[test]
fn the_brief_without_ffmpeg_has_no_close_ups_and_says_why() {
    let lib = Lib::new();
    let mut server = lib.command(&["mcp"]);
    server.env("PATH", "");
    let mut c = Client::current_of(server);
    let brief = c.ok("get_brief", json!({ "budget_tokens": 50000 }));
    let meta = parsed(&brief[0]);
    assert_eq!(meta["pictures"], 6, "the key frames are files, and need no ffmpeg");
    assert!(meta["problem"].as_str().unwrap().contains("ffmpeg is not on PATH"), "{meta}");
    assert!(meta["left_out"].as_array().unwrap().iter().all(|l| l.as_str().unwrap().ends_with("(failed)")), "{meta}");
    assert!(tokens(&brief) <= 50000);
}

/// The walkthrough as processing now makes it: each frame with drawings or a mark has a close-up
/// cut from it, and each with drawings the screen from before, here the start frame.
fn with_requests(lib: &Lib) {
    let dir = lib.0.join("walkthrough.showtell");
    let (mut m, t) = read_bundle(&dir).unwrap();
    let video = m.video.clone();
    let annotations = m.annotations.clone();
    for f in m.frames.iter_mut().filter(|f| !f.annotations.is_empty()) {
        let group: Vec<&showtell_core::Annotation> = f.annotations.iter().filter_map(|id| annotations.iter().find(|a| a.id() == id)).collect();
        let [x, y, w, h] = showtell_core::crop::crop_union(&group, &video).unwrap();
        let first = &f.annotations[0];
        let crop = format!("frames/{first}.crop.png");
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(dir.join(&f.file))
            .args(["-vf", &format!("crop={w}:{h}:{x}:{y}")])
            .arg(dir.join(&crop))
            .status()
            .unwrap();
        assert!(made.success());
        (f.crop, f.crop_file) = (Some([x, y, w, h]), Some(crop));
        if showtell_core::keyframes::before_time(&group).is_some() {
            let before = format!("frames/{first}.before.png");
            std::fs::copy(dir.join("frames/f01.png"), dir.join(&before)).unwrap();
            f.before_file = Some(before);
        }
    }
    write_bundle_files(&dir, &m, &t).unwrap();
}

#[test]
fn the_brief_of_a_recording_with_requests_shows_each_request_close_up_then_whole_then_before() {
    let lib = Lib::new();
    with_requests(&lib);
    let mut c = Client::current(&lib);
    let all = c.ok("get_brief", json!({ "budget_tokens": 50000, "format": "png" }));
    let meta = parsed(&all[0]);
    assert_eq!((&meta["pictures"], &meta["left_out"], &meta["problem"]), (&13.into(), &json!([]), &Value::Null), "{meta}");
    let timeline = text(&all[1]);
    assert!(timeline.contains("## Requests") && timeline.contains("### Request 4, 0:19 (19700 ms)"), "{timeline}");
    assert!(timeline.contains("frames/a1.crop.png") && timeline.contains("frames/a1.before.png"), "the timeline names the pictures: {timeline}");

    let shown: Vec<(String, String)> = all
        .windows(2)
        .filter(|w| w[1]["type"] == "image")
        .map(|w| {
            let about = text(&w[0]);
            let row: Value = serde_json::from_str(about.lines().next().unwrap()).unwrap();
            let file = Path::new(row["path"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned();
            (file, about.lines().nth(1).unwrap_or_default().to_owned())
        })
        .collect();
    let files: Vec<&str> = shown.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(
        files,
        ["a1.crop.png", "m1.crop.png", "a2.crop.png", "a3.crop.png", "f02.png", "f03.png", "f04.png", "f05.png", "a1.before.png", "a2.before.png", "a3.before.png", "f01.png", "f06.png"],
        "close-ups, the frames that show them, the screens before, then the rest"
    );
    assert_eq!(shown[0].1, "Request 1: the close-up of what was drawn or marked.");
    assert_eq!(shown[7].1, "Request 4: the whole frame.");
    assert_eq!(shown[10].1, "Request 4: the screen just before it was drawn.", "a mark has no before, so a3 is request 4");
    assert_eq!(shown[11].1, "", "a frame without a request needs no caption");

    // The close-up is the file the recording kept, not one cut again from the video.
    let close_up = all.iter().position(|c| c["type"] == "image").unwrap();
    assert_eq!(png(&all[close_up]), std::fs::read(lib.0.join("walkthrough.showtell/frames/a1.crop.png")).unwrap());
    let rows = pictures(&all);
    assert_eq!((&rows[0].0["id"], &rows[0].0["crop"]), (&json!("f02"), &json!([1048, 0, 232, 126])));
    let before = &rows[8].0;
    assert_eq!((&before["annotations"], before.get("id"), before["t_ms"].as_u64()), (&json!([]), None, Some(5200 - 250)), "250 ms before the first stroke of a1: {before}");
    assert!(!lib.0.join("walkthrough.showtell/.cache").exists(), "nothing was cut from the video");

    // In the default budget the close-ups and the frames that show a request come first, and what
    // does not fit is named so that it can be asked for.
    let brief = c.ok("get_brief", json!({}));
    let meta = parsed(&brief[0]);
    let left_out: Vec<&str> = meta["left_out"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(left_out.contains(&"before request 1 (frames/a1.before.png)") && left_out.contains(&"frame f06"), "{meta}");
    assert!(pictures(&brief).len() >= 4 && pictures(&brief)[..4].iter().all(|(row, _)| row["path"].as_str().unwrap().ends_with(".crop.png")));
    assert!(tokens(&brief) <= 8000, "{} tokens", tokens(&brief));
}

#[test]
fn the_brief_is_of_the_recording_asked_for() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let brief = c.ok("get_brief", json!({ "id": "01JFBFIXTUREMEET", "budget_tokens": 50000 }));
    assert_eq!(parsed(&brief[0])["id"], MEET);
    assert!(text(&brief[1]).contains("mark m1"));
    assert!(tokens(&brief) <= 50000);

    // Nothing is left of the library, and the brief says so as the other tools do.
    std::fs::remove_dir_all(lib.0.join("walkthrough.showtell")).unwrap();
    std::fs::remove_dir_all(lib.0.join("meeting.showtell")).unwrap();
    assert!(c.turned_down("get_brief", json!({})).contains("no recording in"));

    // The newest that can be read is the brief, and a newer one that cannot is named.
    let lib = Lib::new();
    lib.add_unreadable("newer.showtell", |m| m.id = "NEWER".into());
    let mut c = Client::current(&lib);
    let brief = c.ok("get_brief", json!({}));
    assert_eq!(parsed(&brief[0])["id"], WALK);
    assert!(text(brief.last().unwrap()).starts_with("skipped a recording: "));
}

// ---------------------------------------------------------------- waiting

/// A finished copy of the walkthrough, which appears all at once.
fn finish(lib: &Lib, name: &str, edit: impl FnOnce(&mut showtell_core::Manifest)) {
    let part = lib.0.join(format!("{name}.part"));
    common::copy(&lib.0.join("walkthrough.showtell"), &part);
    let (mut m, t) = read_bundle(&part).unwrap();
    edit(&mut m);
    write_bundle_files(&part, &m, &t).unwrap();
    std::fs::rename(&part, lib.0.join(format!("{name}.showtell"))).unwrap();
}

#[test]
fn waiting_ends_with_the_brief_of_the_recording_that_finishes() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    c.ask_tool("wait_for_recording", json!({ "timeout_ms": 20000, "budget_tokens": 4000 }));
    // What was there when the call began is not new, and a folder that is not finished is not news.
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::create_dir_all(lib.0.join("recording.showtell")).unwrap();
    assert!(c.lines.recv_timeout(Duration::from_millis(1500)).is_err(), "still waiting");
    std::fs::remove_dir_all(lib.0.join("recording.showtell")).unwrap();
    finish(&lib, "fresh", |m| {
        m.id = "FRESH".into();
        m.title = "Fresh from the recorder".into();
    });
    let result = c.result();
    assert_eq!(result["isError"], false);
    let brief = result["content"].as_array().unwrap();
    let meta = parsed(&brief[0]);
    assert_eq!((&meta["id"], &meta["budget_tokens"]), (&"FRESH".into(), &4000.into()));
    assert!(text(&brief[1]).starts_with("# Fresh from the recorder"));
    assert!(tokens(brief) <= 4000);
    assert!(meta["pictures"].as_u64().unwrap() >= 3 && meta["problem"].is_null(), "its files came with it: {meta}");
    assert_eq!(c.close(), Some(0));
}

#[test]
fn waiting_for_what_is_already_there_ends_at_once() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let start = Instant::now();
    let got = c.ok("wait_for_recording", json!({ "after": "none", "timeout_ms": 20000 }));
    assert!(start.elapsed() < Duration::from_secs(5));
    let brief = c.ok("get_brief", json!({}));
    assert_eq!(got[..brief.len()], brief[..]);
    assert_eq!(text(&got[brief.len()]), format!("also new: {MEET}"), "both were there, and the newest is the brief");

    let meeting = c.ok("wait_for_recording", json!({ "after": "none", "mode": "meeting" }));
    assert_eq!(parsed(&meeting[0])["id"], MEET);
    assert_eq!(meeting[..], c.ok("get_brief", json!({ "id": "meeting" }))[..]);
}

#[test]
fn a_wait_that_runs_out_says_how_to_go_on() {
    let lib = Lib::new();
    let mut c = Client::current(&lib);
    let start = Instant::now();
    let said = c.turned_down("wait_for_recording", json!({ "timeout_ms": 1500 }));
    assert!(start.elapsed() >= Duration::from_millis(1400), "{:?}", start.elapsed());
    assert!(said.starts_with("no new recording after waiting 0:01"), "{said}");
    // It names the one that finished last, to resume after.
    let last: String = serde_json::from_str(said.split("with after: ").nth(1).unwrap()).unwrap();
    assert!([WALK, MEET].contains(&last.as_str()), "{said}");
    let first = if last == WALK { MEET } else { WALK };

    // From the first of them, the last is new at once.
    assert_eq!(parsed(&c.ok("wait_for_recording", json!({ "after": first, "timeout_ms": 1 }))[0])["id"], last);

    // A recording that finished in the meantime is found by the call it names, without a gap.
    finish(&lib, "between", |m| m.id = "BETWEEN".into());
    let got = c.ok("wait_for_recording", json!({ "after": last, "timeout_ms": 5000 }));
    assert_eq!(parsed(&got[0])["id"], "BETWEEN");

    // Of another mode, a recording does not end the wait.
    let said = c.turned_down("wait_for_recording", json!({ "mode": "meeting", "after": MEET, "timeout_ms": 1200 }));
    assert!(said.contains("no new recording after waiting"), "{said}");
}
