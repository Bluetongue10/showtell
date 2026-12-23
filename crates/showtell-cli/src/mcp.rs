//! `showtell mcp`: the recordings on this computer as an MCP server, one JSON-RPC message a line on
//! stdin and stdout.
//!
//! Follows https://modelcontextprotocol.io/specification/2026-07-28, in which every request names
//! its version in `_meta`, and the two versions before it, which start with `initialize`. The
//! server only reads, apart from frames it extracts into a bundle's `.cache/`, and opens no socket.

mod brief;
mod resources;
mod tools;

use std::io::{BufRead, ErrorKind, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};
use showtell_core::library::{library_dir, Finished, Library};

use tools::Tool;

const VERSION: &str = "2026-07-28";
/// Versions that start with an `initialize` handshake, newest first.
const HANDSHAKE_VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;
/// Versions before the current one have a code of their own for this.
const RESOURCE_NOT_FOUND: i64 = -32002;

const SUBSCRIPTION: &str = "io.modelcontextprotocol/subscriptionId";
/// How often the library is looked at while a client wants to hear of new recordings.
const POLL: Duration = Duration::from_secs(1);

/// For how many ms a client may keep an answer, and who may share it.
type Freshness = (u64, &'static str);
/// What changes only when showtell is updated.
const LASTING: Freshness = (3_600_000, "public");
/// What the user's recordings decide.
const CHANGING: Freshness = (0, "private");

struct Server {
    lib: Library,
    tools: Vec<Tool>,
    /// Whether the client opened with `initialize`, so its later requests carry no version.
    shook_hands: bool,
    /// Who hears that the list of recordings changed: a subscription, by the id of the request
    /// that opened it, or `None` for a client that shook hands, which hears it without asking.
    listeners: Vec<Option<Value>>,
    /// The recordings when the listeners were last told.
    known: Finished,
}

struct Refusal {
    code: i64,
    message: String,
    data: Option<Value>,
}

pub fn run() -> Result<ExitCode> {
    let server = Server { lib: Library::open(&library_dir()), tools: tools::all(), shook_hands: false, listeners: vec![], known: Finished::new() };
    let server = Arc::new(Mutex::new(server));
    let watched = Arc::clone(&server);
    // Ends with the process, or when the client is gone.
    std::thread::spawn(move || watch(&watched));
    match serve(&server) {
        // A client that goes away ends the session, however it does it.
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(ExitCode::SUCCESS),
    }
}

fn serve(server: &Mutex<Server>) -> std::io::Result<()> {
    let mut input = std::io::stdin().lock();
    let mut line = vec![];
    while input.read_until(b'\n', &mut line)? > 0 {
        let mut server = lock(server);
        if let Some(reply) = server.answer(&line) {
            send(&reply)?;
        }
        line.clear();
    }
    Ok(())
}

fn watch(server: &Mutex<Server>) -> std::io::Result<()> {
    loop {
        std::thread::sleep(POLL);
        let mut server = lock(server);
        for notice in server.news() {
            send(&notice)?;
        }
    }
}

/// Whoever holds the server may write to stdout, so messages never mix and an answer is never
/// overtaken by a notification that follows from it.
fn lock(server: &Mutex<Server>) -> MutexGuard<'_, Server> {
    server.lock().unwrap_or_else(PoisonError::into_inner)
}

/// JSON text has no raw newlines, so a message never spans two lines.
fn send(message: &Value) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(format!("{message}\n").as_bytes())?;
    out.flush()
}

impl Server {
    /// The reply to one line, or `None` when the protocol forbids one.
    fn answer(&mut self, line: &[u8]) -> Option<Value> {
        if line.trim_ascii().is_empty() {
            return None;
        }
        let message: Value = match serde_json::from_slice(line) {
            Ok(m) => m,
            Err(e) => return Some(refuse(None, PARSE_ERROR, format!("not a JSON message: {e}"))),
        };
        let id = message.get("id");
        let usable_id = id.filter(|id| id.is_string() || id.is_i64() || id.is_u64());
        let Some(method) = message["method"].as_str() else {
            // This server sends no requests, so a response answers nothing.
            let is_response = message.get("result").or(message.get("error")).is_some();
            return (!is_response).then(|| refuse(usable_id, INVALID_REQUEST, "send one JSON-RPC request or notification on each line"));
        };
        // Without an id it is a notification, which is never answered, even when it is wrong.
        let Some(id) = id else {
            self.hear(method, &message["params"]);
            return None;
        };
        if usable_id.is_none() || message["jsonrpc"] != "2.0" {
            return Some(refuse(usable_id, INVALID_REQUEST, "a request needs \"jsonrpc\": \"2.0\" and a string or integer id"));
        }
        let params = &message["params"];
        let reply = match method {
            "subscriptions/listen" => self.subscribe(id, params),
            _ => self.request(method, params).map(|result| json!({ "jsonrpc": "2.0", "id": id, "result": result })),
        };
        Some(reply.unwrap_or_else(|r| {
            let mut reply = refuse(Some(id), r.code, r.message);
            if let Some(data) = r.data {
                reply["error"]["data"] = data;
            }
            reply
        }))
    }

    fn hear(&mut self, notification: &str, params: &Value) {
        match notification {
            "notifications/initialized" if self.shook_hands => self.add_listener(None),
            "notifications/cancelled" => self.listeners.retain(|l| l.as_ref() != Some(&params["requestId"])),
            _ => {}
        }
    }

    /// Opens a subscription. It gets a result only when it ends, so what goes back now is the
    /// notification that says which events it will carry.
    fn subscribe(&mut self, id: &Value, params: &Value) -> Result<Value, Refusal> {
        if !self.names_version("subscriptions/listen", params)? {
            return Err(Refusal::no_method("subscriptions/listen"));
        }
        let Some(asked) = params["notifications"].as_object() else {
            return Err(Refusal::new(INVALID_PARAMS, "subscriptions/listen needs the notifications to send"));
        };
        let mut carries = json!({});
        if asked.get("resourcesListChanged") == Some(&Value::Bool(true)) {
            carries["resourcesListChanged"] = true.into();
            self.add_listener(Some(id.clone()));
        }
        Ok(json!({
            "jsonrpc": "2.0",
            "method": "notifications/subscriptions/acknowledged",
            "params": { "_meta": { SUBSCRIPTION: id }, "notifications": carries },
        }))
    }

    fn add_listener(&mut self, listener: Option<Value>) {
        if self.listeners.is_empty() {
            self.known = self.lib.finished().unwrap_or_default();
        }
        if !self.listeners.contains(&listener) {
            self.listeners.push(listener);
        }
    }

    /// What to tell the listeners, if the recordings changed since they were last told.
    fn news(&mut self) -> Vec<Value> {
        if self.listeners.is_empty() {
            return vec![];
        }
        // A folder that cannot be read for a moment is not a change.
        let Ok(now) = self.lib.finished() else { return vec![] };
        if now == self.known {
            return vec![];
        }
        self.known = now;
        let notice = |listener: &Option<Value>| {
            let mut notice = json!({ "jsonrpc": "2.0", "method": "notifications/resources/list_changed" });
            if let Some(id) = listener {
                notice["params"] = json!({ "_meta": { SUBSCRIPTION: id } });
            }
            notice
        };
        self.listeners.iter().map(notice).collect()
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, Refusal> {
        if method == "initialize" {
            return self.initialize(params);
        }
        let per_request = self.names_version(method, params)?;
        let (mut result, freshness) = match method {
            "server/discover" if per_request => {
                (json!({ "supportedVersions": [VERSION], "capabilities": capabilities(), "instructions": tools::INSTRUCTIONS }), Some(LASTING))
            }
            "ping" if !per_request => (json!({}), None),
            "tools/list" => (json!({ "tools": self.tools.iter().map(Tool::describe).collect::<Vec<_>>() }), Some(LASTING)),
            "tools/call" => (self.call(params)?, None),
            "resources/list" => (resources::list(&self.lib), Some(CHANGING)),
            "resources/templates/list" => (resources::templates(), Some(LASTING)),
            "resources/read" => (self.read(params, per_request)?, Some(CHANGING)),
            _ => return Err(Refusal::no_method(method)),
        };
        if per_request {
            result["resultType"] = "complete".into();
            result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": server_info() });
            if let Some((ms, scope)) = freshness {
                result["ttlMs"] = ms.into();
                result["cacheScope"] = scope.into();
            }
        }
        Ok(result)
    }

    /// Whether the request names its version itself, rather than relying on a handshake. An error
    /// when it does neither, or names a version that does not work that way.
    fn names_version(&self, method: &str, params: &Value) -> Result<bool, Refusal> {
        let meta = &params["_meta"];
        match &meta["io.modelcontextprotocol/protocolVersion"] {
            Value::Null if self.shook_hands || method == "ping" => Ok(false),
            Value::Null => Err(Refusal::new(
                INVALID_PARAMS,
                format!("name the protocol version in params._meta[\"io.modelcontextprotocol/protocolVersion\"] ({VERSION}), or start with initialize ({})", HANDSHAKE_VERSIONS.join(", ")),
            )),
            v if v == VERSION => match meta["io.modelcontextprotocol/clientCapabilities"].is_object() {
                true => Ok(true),
                false => Err(Refusal::new(INVALID_PARAMS, "params._meta needs \"io.modelcontextprotocol/clientCapabilities\"")),
            },
            v => Err(Refusal {
                code: UNSUPPORTED_VERSION,
                message: "Unsupported protocol version".into(),
                data: Some(json!({ "supported": [VERSION], "requested": v })),
            }),
        }
    }

    fn initialize(&mut self, params: &Value) -> Result<Value, Refusal> {
        let Some(asked) = params["protocolVersion"].as_str() else {
            return Err(Refusal::new(INVALID_PARAMS, "initialize needs a protocolVersion"));
        };
        self.shook_hands = true;
        let version = HANDSHAKE_VERSIONS.into_iter().find(|v| *v == asked).unwrap_or(HANDSHAKE_VERSIONS[0]);
        Ok(json!({ "protocolVersion": version, "capabilities": capabilities(), "serverInfo": server_info(), "instructions": tools::INSTRUCTIONS }))
    }

    /// An unknown tool is a protocol error. Anything wrong after that is an answer the model can
    /// read and act on, with `isError` set.
    fn call(&self, params: &Value) -> Result<Value, Refusal> {
        let name = params["name"].as_str().ok_or_else(|| Refusal::new(INVALID_PARAMS, "tools/call needs the name of a tool"))?;
        let tool = self.tools.iter().find(|t| t.name == name).ok_or_else(|| Refusal::new(INVALID_PARAMS, format!("Unknown tool: {name}")))?;
        let arguments = match &params["arguments"] {
            Value::Null => json!({}),
            a if a.is_object() => a.clone(),
            _ => return Err(Refusal::new(INVALID_PARAMS, "the arguments of a tool must be an object")),
        };
        Ok(match tool.call(&self.lib, arguments) {
            Ok(content) => json!({ "content": content, "isError": false }),
            Err(e) => json!({ "content": [tools::text(format!("{e:#}"))], "isError": true }),
        })
    }

    fn read(&self, params: &Value, per_request: bool) -> Result<Value, Refusal> {
        let uri = params["uri"].as_str().ok_or_else(|| Refusal::new(INVALID_PARAMS, "resources/read needs a uri"))?;
        resources::read(&self.lib, uri).map_err(|e| Refusal {
            code: if per_request { INVALID_PARAMS } else { RESOURCE_NOT_FOUND },
            message: format!("Resource not found: {e:#}"),
            data: Some(json!({ "uri": uri })),
        })
    }
}

impl Refusal {
    fn new(code: i64, message: impl Into<String>) -> Refusal {
        Refusal { code, message: message.into(), data: None }
    }

    fn no_method(method: &str) -> Refusal {
        Refusal::new(METHOD_NOT_FOUND, format!("this server has no method {method:?}"))
    }
}

/// An error reply. MCP leaves the id out when the request had none that could be read, where plain
/// JSON-RPC has `null`.
fn refuse(id: Option<&Value>, code: i64, message: impl Into<String>) -> Value {
    let mut reply = json!({ "jsonrpc": "2.0", "error": { "code": code, "message": message.into() } });
    if let Some(id) = id {
        reply["id"] = id.clone();
    }
    reply
}

fn capabilities() -> Value {
    json!({ "tools": {}, "resources": { "listChanged": true } })
}

fn server_info() -> Value {
    json!({ "name": "showtell", "title": "showtell recordings", "version": env!("CARGO_PKG_VERSION") })
}
