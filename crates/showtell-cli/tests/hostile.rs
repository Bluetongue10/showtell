//! Bundles made to reach files outside their own folder.

#![cfg(unix)]

mod common;

use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::{Lib, WALK};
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

/// Every read command, and every MCP tool and resource, on the walkthrough.
const READS: [&[&str]; 15] = [
    &["latest", "--path"],
    &["check", "walkthrough@a1"],
    &["show", "walkthrough"],
    &["show", "walkthrough", "--json"],
    &["show", "walkthrough@a1"],
    &["transcript", "walkthrough"],
    &["marks", "walkthrough"],
    &["frames", "walkthrough"],
    &["frames", "walkthrough@f02", "--json"],
    &["frames", "walkthrough", "--near", "0:12.5"],
    &["frames", "walkthrough@a1", "--crop"],
    &["validate", "walkthrough.showtell"],
    &["export", "walkthrough", "--markdown", "--out", "exported"],
    &["export", "walkthrough", "--gh-issue", "--out", "-"],
    &["attach", "walkthrough.showtell", concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/transcripts/demo.srt")],
];

fn mcp_reads() -> Vec<(&'static str, Value)> {
    let tool = |name: &str, arguments: Value| ("tools/call", json!({ "name": name, "arguments": arguments }));
    let mut all = vec![
        tool("latest_recording", json!({})),
        tool("get_brief", json!({ "id": "walkthrough" })),
        tool("get_recording", json!({ "id": "walkthrough" })),
        tool("get_transcript", json!({ "id": "walkthrough" })),
        tool("get_annotations", json!({ "id": "walkthrough" })),
        tool("get_frame", json!({ "id": "walkthrough", "frame_id": "f02" })),
        tool("get_frame", json!({ "id": "walkthrough", "t_ms": 12500 })),
        tool("get_frame", json!({ "id": "walkthrough@a1", "crop": true })),
        tool("get_frames_near", json!({ "id": "walkthrough", "t_ms": 5900 })),
    ];
    for file in ["README.md", "manifest.json", "transcript.json", "captions.vtt", "contact-sheet.png", "frames/f02.png"] {
        all.push(("resources/read", json!({ "uri": format!("showtell://recordings/walkthrough/{file}") })));
    }
    all
}

/// The replies of `showtell mcp` to a list of requests, one a line.
fn mcp(lib: &Lib, requests: &[(&str, Value)]) -> Vec<String> {
    let mut server = lib.command(&["mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = server.stdin.take().unwrap();
    for (id, (method, params)) in requests.iter().enumerate() {
        let mut params = params.clone();
        params["_meta"] = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {} });
        writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).unwrap();
    }
    drop(stdin);
    let out = String::from_utf8(server.wait_with_output().unwrap().stdout).unwrap();
    let replies: Vec<String> = out.lines().map(str::to_owned).collect();
    assert_eq!(replies.len(), requests.len(), "a reply to every request");
    replies
}

/// Puts a link to `to` in the walkthrough, in place of whatever was there.
fn link(lib: &Lib, file: &str, to: &Path) {
    let at = lib.0.join("walkthrough.showtell").join(file);
    let _ = std::fs::remove_file(&at);
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    symlink(to, at).unwrap();
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    all.sort();
    all
}

#[test]
fn a_link_that_leaves_the_bundle_is_not_followed() {
    let secret = "SECRET-KEY-5b1e";
    for file in [
        "README.md",
        "manifest.json",
        "transcript.json",
        "captions.vtt",
        "contact-sheet.png",
        "video.mp4",
        "frames/f02.png",
        "frames",
        ".cache",
        ".cache/t0012500.png",
        ".cache/t0005900-232x126+1048+0.png",
        ".manifest.json.tmp",
        "imports",
    ] {
        let lib = Lib::new();
        // Outside is a twin of the bundle, so every link leads to something that would work, except
        // that the text files there hold the secret.
        let outside = lib.0.join("private");
        std::fs::rename(lib.0.join("meeting.showtell"), &outside).unwrap();
        std::fs::create_dir_all(outside.join(".cache")).unwrap();
        for text in ["README.md", "manifest.json", "transcript.json", "captions.vtt", ".manifest.json.tmp"] {
            std::fs::write(outside.join(text), format!("\"{secret}\"")).unwrap();
        }
        let picture = std::fs::read(outside.join("frames/f02.png")).unwrap();
        for png in [".cache/t0012500.png", ".cache/t0005900-232x126+1048+0.png"] {
            std::fs::write(outside.join(png), &picture).unwrap();
        }
        let (folder, cache) = (files(&outside), files(&outside.join(".cache")));
        link(&lib, file, &outside.join(file));

        for args in READS {
            let o = common::finish({
                let mut c = lib.command(args);
                c.current_dir(&lib.0);
                c
            });
            assert!(!o.out.contains(secret) && !o.err.contains(secret), "{args:?} showed {file}: {}{}", o.out, o.err);
            assert!(o.code != 0 && o.err.contains("leads out of the recording"), "{args:?} used {file}: {}{}", o.out, o.err);
        }
        let requests = mcp_reads();
        for (reply, request) in mcp(&lib, &requests).iter().zip(&requests) {
            assert!(!reply.contains(secret) && !reply.contains(&STANDARD.encode(&picture)), "{request:?} showed {file}");
            assert!(reply.contains("leads out of the recording"), "{request:?} used {file}: {}", &reply[..reply.len().min(400)]);
        }
        assert_eq!((files(&outside), files(&outside.join(".cache"))), (folder, cache), "{file}: nothing was written");
        let kept = |name: &str| std::fs::read_to_string(outside.join(name)).unwrap().contains(secret);
        assert!(["README.md", "manifest.json", "transcript.json", "captions.vtt", ".manifest.json.tmp"].iter().all(|f| kept(f)), "{file}");
        assert!(!lib.run(&["list"]).out.contains(WALK));
    }
}

#[test]
fn a_link_to_a_file_that_is_not_there_yet_does_not_create_it() {
    for file in ["README.md", "captions.vtt", ".manifest.json.tmp"] {
        let lib = Lib::new();
        link(&lib, file, &lib.0.join("new"));
        let o = attach(&lib);
        assert!(o.code != 0 && !lib.0.join("new").exists(), "{file}: {}", o.err);
    }
}

#[test]
fn a_link_inside_the_bundle_works() {
    let lib = Lib::new();
    let dir = lib.0.join("walkthrough.showtell");
    std::fs::rename(dir.join("frames"), dir.join("pictures")).unwrap();
    symlink("pictures", dir.join("frames")).unwrap();
    assert_eq!(lib.run(&["frames", "walkthrough@a1", "--path"]).out.trim(), dir.join("frames/f02.png").to_str().unwrap());
    // The folder of a recording may itself be a link, to another disk for example.
    std::fs::rename(&dir, lib.0.join("elsewhere")).unwrap();
    symlink(lib.0.join("elsewhere"), &dir).unwrap();
    assert_eq!(lib.run(&["frames", "walkthrough"]).out.lines().count(), 6);
}

#[test]
fn a_pipe_in_the_bundle_does_not_keep_a_reader_waiting() {
    for file in ["README.md", "manifest.json", "transcript.json"] {
        let lib = Lib::new();
        let at = lib.0.join("walkthrough.showtell").join(file);
        std::fs::remove_file(&at).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&at).status().unwrap().success());
        let mut show = lib.command(&["show", lib.0.join("walkthrough.showtell").to_str().unwrap()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let ended = (0..500).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            show.try_wait().unwrap()
        });
        let _ = show.kill();
        assert_eq!(ended.and_then(|e| e.code()), Some(3), "{file}");
    }
}

fn ffmpeg(args: &[&str]) {
    assert!(std::process::Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().unwrap().success(), "{args:?}");
}

/// Files that are not media but tell ffmpeg to play `media`.
fn playlists(media: &Path) -> [String; 2] {
    [
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:21\n#EXTINF:21.0,\nfile://{}\n#EXT-X-ENDLIST\n", media.display()),
        format!("ffconcat version 1.0\nfile '{}'\n", media.file_name().unwrap().to_str().unwrap()),
    ]
}

#[test]
fn a_playlist_in_place_of_a_picture_or_a_video_opens_nothing_else() {
    let lib = Lib::new();
    let dir = lib.0.join("walkthrough.showtell");
    set(&lib, "/frames/1", json!({ "id": "f02", "t": 5900, "reason": "annotation", "annotations": ["a1"], "file": "frames/f02.png", "clean_file": "frames/f02.clean.png" }));
    // The concat playlist can only name a file beside it, so a copy goes there.
    let holiday = lib.0.join("holiday.ts");
    ffmpeg(&["-f", "lavfi", "-i", "color=lime:s=1280x800:r=5:d=21", "-pix_fmt", "yuv420p", holiday.to_str().unwrap()]);
    std::fs::copy(&holiday, dir.join("holiday.ts")).unwrap();
    std::fs::copy(&holiday, dir.join("frames/holiday.ts")).unwrap();

    for playlist in playlists(&holiday) {
        std::fs::write(dir.join("video.mp4"), &playlist).unwrap();
        std::fs::write(dir.join("frames/f02.clean.png"), &playlist).unwrap();
        for args in [&["frames", "walkthrough", "--near", "0:12.5"][..], &["frames", "walkthrough@a1", "--crop"]] {
            let o = lib.run(args);
            assert!(o.code == 1 && o.out.is_empty() && o.err.contains("video.mp4") && o.err.contains("Invalid data"), "{args:?}: {}{}", o.out, o.err);
        }
        let frame = |arguments: Value| ("tools/call", json!({ "name": "get_frame", "arguments": arguments }));
        let asked = [
            frame(json!({ "id": "walkthrough", "t_ms": 12500 })),
            frame(json!({ "id": "walkthrough@a1", "crop": true })),
            frame(json!({ "id": "walkthrough@a1", "clean": true })),
            frame(json!({ "id": "walkthrough@a1", "clean": true, "crop": true })),
        ];
        for (reply, asked) in mcp(&lib, &asked).iter().zip(&asked) {
            assert!(reply.contains("\"isError\":true") && !reply.contains("\"image\""), "{asked:?}: {}", &reply[..reply.len().min(400)]);
        }

        let video = lib.0.join("talk.mp4");
        std::fs::write(&video, &playlist).unwrap();
        let srt = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/transcripts/demo.srt");
        let o = lib.run(&["import", video.to_str().unwrap(), "--transcript", srt]);
        assert!(o.code == 1 && o.err.contains("talk.mp4 is not a video that can be read"), "import: {}{}", o.out, o.err);
        assert_eq!(lib.run(&["list"]).out.lines().count(), 2, "nothing was imported");
    }
}

#[test]
fn a_tiny_file_that_claims_to_be_a_huge_picture_does_not_end_the_server() {
    // 200000 x 400000 px, which would take 320 GB.
    let huge = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x03\x0d@\x00\x06\x1a\x80\x08\x06\x00\x00\x00\x02J:\x9a\x00\x00\x00\x0bIDATx\x9cc`\x00\x02\x00\x00\x05\x00\x01z^\xab?\x00\x00\x00\x00IEND\xaeB`\x82";
    let lib = Lib::new();
    std::fs::write(lib.0.join("walkthrough.showtell/frames/f02.png"), huge).unwrap();
    let ask = |name: &str, arguments: Value| ("tools/call", json!({ "name": name, "arguments": arguments }));
    let replies = mcp(&lib, &[ask("get_frame", json!({ "id": "walkthrough", "frame_id": "f02" })), ask("get_transcript", json!({ "id": "walkthrough" }))]);
    assert!(replies[0].contains("\"isError\":true") && replies[0].contains("200000x400000"), "{}", replies[0]);
    assert!(replies[1].contains("\"isError\":false"), "{}", replies[1]);
}
