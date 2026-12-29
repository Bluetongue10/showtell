//! showtell's entry in an app's own JSON file of MCP servers, for an app that has no program to add one.
//!
//! Only `mcpServers.showtell` changes. The other servers and settings stay, in their order and with the
//! file's indent. A file that is not plain JSON, such as one with comments, is left alone.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};

use super::server::{library, utf8, ServerChange, Vars};
use super::{read, App, Change};

const SERVERS: &str = "mcpServers";
const NAME: &str = "showtell";

/// Where an app keeps its servers, and what it needs in an entry.
pub(super) struct ServerFile {
    /// The file, in the app's folder.
    pub path: &'static str,
    /// What the app needs in an entry besides `command`, `args` and `env`, as a JSON object. An entry
    /// that has one of them already keeps its own.
    pub fields: &'static str,
}

impl ServerFile {
    pub fn path(&self, app: &App, var: impl Fn(&str) -> Option<PathBuf>) -> Result<PathBuf> {
        Ok(app.home(var)?.join(self.path))
    }
}

/// The change that makes the entry run `exe mcp`, with `SHOWTELL_LIBRARY` when it is set. What else the entry
/// has stays, as do its variables.
pub(super) fn add(path: &Path, file: &ServerFile, exe: &Path, var: Vars) -> Result<ServerChange> {
    let before = read(path)?;
    let unchanged = parse(path, before.as_deref())?;
    let mut doc = unchanged.clone();
    let servers = match doc.entry(SERVERS).or_insert_with(|| json!({})) {
        Value::Object(servers) => servers,
        _ => bail!("{SERVERS} in {} is not a list of servers, so showtell left the file alone", path.display()),
    };
    let mut entry = match servers.get(NAME) {
        None => Map::new(),
        Some(Value::Object(entry)) => entry.clone(),
        Some(_) => bail!("{SERVERS}.{NAME} in {} is not a server, so showtell left the file alone", path.display()),
    };
    let fields: Map<String, Value> = serde_json::from_str(file.fields).expect("the fields of an app are a JSON object");
    for (key, value) in fields {
        entry.entry(key).or_insert(value);
    }
    entry.insert("command".into(), utf8(exe)?.into());
    entry.insert("args".into(), json!(["mcp"]));
    let mut env = entry.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(dir) = library(var)? {
        env.insert("SHOWTELL_LIBRARY".into(), dir.into());
    }
    match env.is_empty() {
        true => entry.remove("env"),
        false => entry.insert("env".into(), env.into()),
    };
    servers.insert(NAME.into(), entry.clone().into());
    let after = if doc == unchanged { before.clone() } else { Some(render(&doc, before.as_deref())) };
    Ok(ServerChange::File(Change { path: path.into(), before, after }, Some(entry.into())))
}

/// The change that takes the entry out, and the file with it when nothing else is left in it.
pub(super) fn remove(path: &Path) -> Result<ServerChange> {
    let before = read(path)?;
    let mut doc = parse(path, before.as_deref())?;
    let servers = doc.get_mut(SERVERS).and_then(Value::as_object_mut);
    let after = match servers.map(|s| (s.remove(NAME), s.is_empty())) {
        None | Some((None, _)) => before.clone(),
        Some((Some(_), empty)) => {
            if empty {
                doc.remove(SERVERS);
            }
            (!doc.is_empty()).then(|| render(&doc, before.as_deref()))
        }
    };
    Ok(ServerChange::File(Change { path: path.into(), before, after }, None))
}

/// The file's object, or an empty one for a file that is not there or is empty.
fn parse(path: &Path, text: Option<&str>) -> Result<Map<String, Value>> {
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return Ok(Map::new()) };
    let doc: Value = serde_json::from_str(text).with_context(|| format!("{} is not plain JSON, so showtell left it alone. Add or remove its {SERVERS}.{NAME} entry by hand", path.display()))?;
    match doc {
        Value::Object(doc) => Ok(doc),
        _ => bail!("{} does not hold a JSON object, so showtell left it alone", path.display()),
    }
}

/// The object as JSON, indented as `old` is, with its line ends.
fn render(doc: &Map<String, Value>, old: Option<&str>) -> String {
    let old = old.unwrap_or_default();
    let indent = old.lines().skip(1).map(|l| &l[..l.len() - l.trim_start().len()]).find(|i| !i.is_empty()).unwrap_or("  ");
    let mut text = Vec::new();
    let mut out = serde_json::Serializer::with_formatter(&mut text, serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes()));
    doc.serialize(&mut out).expect("a JSON value serializes");
    let text = String::from_utf8(text).expect("JSON is UTF-8") + "\n";
    if old.contains("\r\n") { text.replace('\n', "\r\n") } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(fields: &'static str) -> ServerFile {
        ServerFile { path: "mcp.json", fields }
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("showtell-config-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn change(c: ServerChange) -> Change {
        match c {
            ServerChange::File(change, _) => change,
            other => panic!("{other:?}"),
        }
    }

    fn no_vars(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn the_fields_of_every_app_are_a_json_object() {
        for app in &super::super::APPS {
            if let super::super::Servers::File(f) = &app.servers {
                assert!(serde_json::from_str::<Map<String, Value>>(f.fields).is_ok(), "{}", app.id);
            }
        }
    }

    #[test]
    fn the_entry_keeps_what_the_user_set_on_it_and_the_file_keeps_its_indent_and_line_ends() {
        let dir = Dir::new("keeps");
        let path = dir.0.join("mcp.json");
        let mine = "{\r\n\t\"theme\": 1,\r\n\t\"mcpServers\": {\r\n\t\t\"showtell\": {\"type\": \"local\", \"command\": \"/old/showtell\", \"disabled\": true, \"env\": {\"RUST_LOG\": \"debug\"}}\r\n\t}\r\n}\r\n";
        std::fs::write(&path, mine).unwrap();
        let library = |v: &str| (v == "SHOWTELL_LIBRARY").then(|| PathBuf::from("/my recordings"));
        let c = change(add(&path, &file(r#"{"type": "stdio", "tools": ["*"]}"#), Path::new("/opt/showtell"), &library).unwrap());
        let after = c.after.unwrap();
        assert!(after.starts_with("{\r\n\t\"theme\": 1,\r\n\t\"mcpServers\": {\r\n\t\t\"showtell\": {\r\n\t\t\t\"type\": \"local\",") && after.ends_with("}\r\n"), "{after}");
        let entry: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(
            entry["mcpServers"]["showtell"],
            json!({ "type": "local", "command": "/opt/showtell", "disabled": true, "env": { "RUST_LOG": "debug", "SHOWTELL_LIBRARY": "/my recordings" }, "args": ["mcp"], "tools": ["*"] })
        );
    }

    #[test]
    fn an_empty_file_takes_the_entry_and_a_file_that_is_not_an_object_of_servers_is_left_alone() {
        let dir = Dir::new("shapes");
        let path = dir.0.join("mcp.json");
        std::fs::write(&path, "\n").unwrap();
        let after = change(add(&path, &file("{}"), Path::new("/opt/showtell"), &no_vars).unwrap()).after.unwrap();
        assert_eq!(after, "{\n  \"mcpServers\": {\n    \"showtell\": {\n      \"command\": \"/opt/showtell\",\n      \"args\": [\n        \"mcp\"\n      ]\n    }\n  }\n}\n");
        for text in ["[]", r#"{"mcpServers": []}"#, r#"{"mcpServers": {"showtell": "off"}}"#, "{ // mine\n}"] {
            std::fs::write(&path, text).unwrap();
            assert!(add(&path, &file("{}"), Path::new("/opt/showtell"), &no_vars).is_err(), "{text}");
        }
        assert!(remove(&path).is_err(), "a file with comments");
    }
}
