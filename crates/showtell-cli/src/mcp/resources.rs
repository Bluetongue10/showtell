//! The files of a recording as resources, `showtell://recordings/{id}/{file}`. Only text and
//! pictures that the manifest names can be read. Video and audio never go over MCP.

use std::path::Path;

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

use showtell_core::library::{Library, Named, Recording};
use showtell_core::timecode::format_time;

use crate::query::name;

const ROOT: &str = "showtell://recordings/";
/// How many recordings are listed. The template reaches the others.
const LISTED: usize = 50;

/// The README of each of the newest recordings, which is where to start reading one.
pub fn list(lib: &Library) -> Value {
    let recordings = lib.recordings().recordings;
    let rows = recordings.iter().take(LISTED).map(|r| {
        let m = &r.manifest;
        json!({
            "uri": format!("{ROOT}{}/{}", m.id, m.readme),
            "name": m.title,
            "description": format!("What was said, drawn and shown, and when. {}, {} long", name(&m.mode), format_time(m.duration_ms)),
            "mimeType": mime(&m.readme),
            "annotations": { "lastModified": m.created_at },
        })
    });
    json!({ "resources": rows.collect::<Vec<_>>() })
}

pub fn templates() -> Value {
    json!({ "resourceTemplates": [{
        "uriTemplate": format!("{ROOT}{{id}}/{{+file}}"),
        "name": "A file of a recording",
        "description": "README.md, manifest.json, transcript.json, captions.vtt, contact-sheet.png or a frame such as frames/f01.png. The id may be `latest`.",
    }] })
}

pub fn read(lib: &Library, uri: &str) -> Result<Value> {
    let (id, file) = uri.strip_prefix(ROOT).and_then(|rest| rest.split_once('/')).with_context(|| format!("a resource here is {ROOT}<id>/<file>"))?;
    let Named { rec, skipped, .. } = lib.find(id)?;
    if let Some(why) = skipped.first() {
        bail!("{id} is not clear, as a newer recording was skipped: {why}. Name a recording by its id, such as {}", rec.manifest.id);
    }
    let readable = readable(&rec);
    let Some(mime) = mime(file).filter(|_| readable.contains(&file)) else {
        bail!("{id} has no file {file:?} that can be read here. It has {}", readable.join(", "));
    };
    let bytes = std::fs::read(rec.dir.join(file)).with_context(|| format!("reading {file}"))?;
    let mut contents = json!({ "uri": uri, "mimeType": mime });
    if mime.starts_with("image/") {
        contents["blob"] = STANDARD.encode(bytes).into();
    } else {
        contents["text"] = String::from_utf8(bytes).with_context(|| format!("{file} is not text"))?.into();
    }
    Ok(json!({ "contents": [contents] }))
}

fn readable(rec: &Recording) -> Vec<&str> {
    let m = &rec.manifest;
    let frames = m.frames.iter().flat_map(|f| [Some(&f.file), f.clean_file.as_ref(), f.crop_file.as_ref(), f.before_file.as_ref()]);
    let named = [Some(&m.readme), Some(&m.transcript.file), m.captions.as_ref(), m.contact_sheet.as_ref()].into_iter().chain(frames);
    let files = named.flatten().map(String::as_str).filter(|f| mime(f).is_some());
    std::iter::once("manifest.json").chain(files).collect()
}

fn mime(file: &str) -> Option<&'static str> {
    match Path::new(file).extension()?.to_str()? {
        "json" => Some("application/json"),
        "md" => Some("text/markdown"),
        "vtt" => Some("text/vtt"),
        "png" => Some("image/png"),
        _ => None,
    }
}
