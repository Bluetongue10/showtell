//! `showtell mcp`: the recordings on this computer as an MCP server, one JSON-RPC message a line on
//! stdin and stdout.
//!
//! Follows https://modelcontextprotocol.io/specification/2026-07-28, in which every request names
//! its version in `_meta`, and the two versions before it, which start with `initialize`. The
//! server only reads, apart from frames it extracts into a bundle's `.cache/`, and opens no socket.

mod tools;

use std::io::{BufRead, ErrorKind, Write};
use std::process::ExitCode;

use anyhow::Result;
use serde_json::{json, Value};
use showtell_core::library::{library_dir, Library};

use tools::Tool;

const VERSION: &str = "2026-07-28";
/// Versions that start with an `initialize` handshake, newest first.
const HANDSHAKE_VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

/// How long a client may keep the tool list, which changes only when showtell is updated.
const FRESH_MS: u64 = 3_600_000;

struct Server {
    lib: Library,
    tools: Vec<Tool>,
    /// Whether the client opened with `initialize`, so its later requests carry no version.
    shook_hands: bool,
}

struct Refusal {
    code: i64,
    message: String,
    data: Option<Value>,
}

pub fn run() -> Result<ExitCode> {
    let mut server = Server { lib: Library::open(&library_dir()), tools: tools::all(), shook_hands: false };
    match server.serve(std::io::stdin().lock(), std::io::stdout()) {
        // A client that goes away ends the session, however it does it.
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(ExitCode::SUCCESS),
    }
}

impl Server {
    fn serve(&mut self, mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        let mut line = vec![];
        while input.read_until(b'\n', &mut line)? > 0 {
            if let Some(reply) = self.answer(&line) {
                // JSON text has no raw newlines, so a message never spans two lines.
                output.write_all(format!("{reply}\n").as_bytes())?;
                output.flush()?;
            }
            line.clear();
        }
        Ok(())
    }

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
        id?;
        if usable_id.is_none() || message["jsonrpc"] != "2.0" {
            return Some(refuse(usable_id, INVALID_REQUEST, "a request needs \"jsonrpc\": \"2.0\" and a string or integer id"));
        }
        Some(match self.request(method, &message["params"]) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(r) => {
                let mut reply = refuse(id, r.code, r.message);
                if let Some(data) = r.data {
                    reply["error"]["data"] = data;
                }
                reply
            }
        })
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, Refusal> {
        if method == "initialize" {
            return self.initialize(params);
        }
        let per_request = self.names_version(method, params)?;
        let (mut result, fresh_ms) = match method {
            "server/discover" if per_request => {
                (json!({ "supportedVersions": [VERSION], "capabilities": capabilities(), "instructions": tools::INSTRUCTIONS }), Some(FRESH_MS))
            }
            "ping" if !per_request => (json!({}), None),
            "tools/list" => (json!({ "tools": self.tools.iter().map(Tool::describe).collect::<Vec<_>>() }), Some(FRESH_MS)),
            "tools/call" => (self.call(params)?, None),
            _ => return Err(Refusal::new(METHOD_NOT_FOUND, format!("this server has no method {method:?}"))),
        };
        if per_request {
            result["resultType"] = "complete".into();
            result["_meta"] = json!({ "io.modelcontextprotocol/serverInfo": server_info() });
            if let Some(ms) = fresh_ms {
                result["ttlMs"] = ms.into();
                result["cacheScope"] = "public".into();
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
}

impl Refusal {
    fn new(code: i64, message: impl Into<String>) -> Refusal {
        Refusal { code, message: message.into(), data: None }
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
    json!({ "tools": {} })
}

fn server_info() -> Value {
    json!({ "name": "showtell", "title": "showtell recordings", "version": env!("CARGO_PKG_VERSION") })
}
