//! showtell's entry in an app's own list of MCP servers. For an app with a program that adds one, the
//! program writes it, so showtell never edits the app's settings. For the others, showtell writes the
//! entry in the app's file (`config.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use super::{config, App, Change, Servers};

pub(super) type Vars<'a> = &'a dyn Fn(&str) -> Option<PathBuf>;

/// The commands of an app's program that work with its list of servers.
pub(super) struct Commands {
    pub program: &'static str,
    /// showtell's entry as it is now.
    pub entry: fn(Vars) -> Result<Option<Entry>>,
    pub add: &'static [&'static str],
    /// What takes an entry's JSON and adds it as it was. `None` for an app whose `add` replaces the
    /// entry that is there, so that there is never a moment without one.
    pub restore: Option<&'static [&'static str]>,
    pub remove: &'static [&'static str],
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
pub(super) struct Entry {
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    env: Option<BTreeMap<String, String>>,
    /// All of it, with what showtell does not know.
    #[serde(skip)]
    json: Value,
}

/// What registers the server with an app, or takes it out. Nothing is changed until it is applied.
#[derive(Debug)]
pub enum ServerChange {
    /// The app's program, which is not on PATH, so nothing could be asked or changed.
    NoProgram(&'static str),
    /// The app's commands that are left to run.
    Commands(Registration),
    /// showtell's entry in the app's file of servers, and the entry as it will be, if it stays.
    File(Change, Option<Value>),
}

/// The app's commands that are left to run. Nothing is changed until `apply`.
#[derive(Debug)]
pub struct Registration {
    program: &'static str,
    commands: Vec<Vec<String>>,
    /// Puts back the entry that the first command takes out, if a later one fails.
    restore: Option<Vec<String>>,
}

impl App {
    /// What registers `exe` as the app's `showtell` server.
    pub fn register(&self, var: impl Fn(&str) -> Option<PathBuf>, exe: &Path) -> Result<ServerChange> {
        let servers = match &self.servers {
            Servers::File(file) => return config::add(&file.path(self, &var)?, file, exe, &var),
            Servers::Program(servers) if !on_path(servers.program, &var) => return Ok(ServerChange::NoProgram(servers.program)),
            Servers::Program(servers) => servers,
        };
        let now = (servers.entry)(&var)?;
        // Codex starts a server without the user's variables, so the entry has to carry the folder.
        let mut env = now.as_ref().and_then(|e| e.env.clone()).unwrap_or_default();
        if let Some(dir) = library(&var)? {
            env.insert("SHOWTELL_LIBRARY".into(), dir);
        }
        let wanted = Entry { command: Some(utf8(exe)?), args: vec!["mcp".into()], env: Some(env.clone()), json: Value::Null };
        let mut commands = Vec::new();
        let mut restore = None;
        if now.as_ref().is_none_or(|now| !now.same_as(&wanted)) {
            // Claude Code refuses to add a name that is there.
            if let (Some(now), Some(again)) = (&now, servers.restore) {
                commands.push(words(servers.remove));
                restore = Some([words(again), vec![now.json.to_string()]].concat());
            }
            let mut add = words(servers.add);
            for (name, value) in &env {
                add.extend(["--env".into(), format!("{name}={value}")]);
            }
            add.extend(["--".into(), utf8(exe)?, "mcp".into()]);
            commands.push(add);
        }
        Ok(ServerChange::Commands(Registration { program: servers.program, commands, restore }))
    }

    /// What takes the `showtell` server out again.
    pub fn unregister(&self, var: impl Fn(&str) -> Option<PathBuf>) -> Result<ServerChange> {
        let servers = match &self.servers {
            Servers::File(file) => return config::remove(&file.path(self, &var)?),
            Servers::Program(servers) if !on_path(servers.program, &var) => return Ok(ServerChange::NoProgram(servers.program)),
            Servers::Program(servers) => servers,
        };
        let commands = (servers.entry)(&var)?.map(|_| words(servers.remove)).into_iter().collect();
        Ok(ServerChange::Commands(Registration { program: servers.program, commands, restore: None }))
    }
}

impl Entry {
    fn same_as(&self, other: &Entry) -> bool {
        let env = |e: &Entry| e.env.clone().unwrap_or_default();
        self.command == other.command && self.args == other.args && env(self) == env(other)
    }
}

impl Registration {
    pub(super) fn new(program: &'static str, commands: Vec<Vec<String>>) -> Registration {
        Registration { program, commands, restore: None }
    }

    /// The app's program, which runs the commands.
    pub fn program(&self) -> &'static str {
        self.program
    }

    /// The commands as a shell takes them.
    pub fn lines(&self) -> Vec<String> {
        self.commands.iter().map(|args| self.line(args)).collect()
    }

    fn line(&self, args: &[String]) -> String {
        args.iter().fold(self.program.to_owned(), |line, arg| line + " " + &quoted(arg))
    }

    pub fn apply(&self) -> Result<()> {
        for (i, args) in self.commands.iter().enumerate() {
            let Err(e) = self.run(args) else { continue };
            return Err(match self.restore.as_ref().filter(|_| i > 0) {
                None => e,
                Some(restore) => match self.run(restore) {
                    Ok(()) => e.context("the MCP server that was registered before is kept"),
                    Err(again) => anyhow!("{e:#}. The MCP server that was registered before is gone, because {again:#}. To get it back, run: {}", self.line(restore)),
                },
            });
        }
        Ok(())
    }

    fn run(&self, args: &[String]) -> Result<()> {
        let out = run(self.program, args)?;
        if !out.ok {
            bail!("`{}` failed: {}", self.line(args), out.said());
        }
        Ok(())
    }
}

/// `mcpServers.showtell` of the user's own settings. `claude mcp get` would start the server.
pub(super) fn claude_entry(var: Vars) -> Result<Option<Entry>> {
    let set = |name: &str| var(name).filter(|p| !p.as_os_str().is_empty());
    let path = set("CLAUDE_CONFIG_DIR").or_else(|| set("HOME")).context("HOME is not set")?.join(".claude.json");
    let Some(text) = super::read(&path)? else { return Ok(None) };
    let settings: Value = serde_json::from_str(&text).with_context(|| format!("{} is not valid JSON", path.display()))?;
    Ok(settings.pointer("/mcpServers/showtell").map(entry))
}

pub(super) fn codex_entry(_: Vars) -> Result<Option<Entry>> {
    let out = run("codex", &words(&["mcp", "get", "showtell", "--json"]))?;
    if out.ok {
        let found: Value = serde_json::from_str(&out.stdout).context("`codex mcp get showtell --json` did not print JSON")?;
        return Ok(Some(entry(&found["transport"])));
    }
    if out.stderr.contains("No MCP server named") {
        return Ok(None);
    }
    bail!("`codex mcp get showtell --json` failed: {}", out.said())
}

/// An entry showtell cannot read is still an entry, and differs from the one it wants.
fn entry(v: &Value) -> Entry {
    Entry { json: v.clone(), ..serde_json::from_value(v.clone()).unwrap_or_default() }
}

pub(super) struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn said(&self) -> &str {
        let said = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        said.trim()
    }
}

pub(super) fn run(program: &str, args: &[String]) -> Result<Output> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().with_context(|| format!("running {program}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Ok(Output { ok: out.status.success(), stdout: text(&out.stdout), stderr: text(&out.stderr) })
}

pub(super) fn on_path(program: &str, var: Vars) -> bool {
    var("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// `SHOWTELL_LIBRARY` as an absolute path, when it is set. An app may start the server without the user's
/// variables, so its entry carries the library.
pub(super) fn library(var: &dyn Fn(&str) -> Option<PathBuf>) -> Result<Option<String>> {
    var("SHOWTELL_LIBRARY").filter(|d| !d.as_os_str().is_empty()).map(|dir| utf8(&std::path::absolute(dir)?)).transpose()
}

pub(super) fn utf8(path: &Path) -> Result<String> {
    Ok(path.to_str().with_context(|| format!("{} is not UTF-8, which the app's command needs", path.display()))?.into())
}

pub(super) fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

/// `arg` as a POSIX shell reads it back.
pub fn quoted(arg: &str) -> String {
    let plain = !arg.is_empty() && arg.chars().all(|c| c.is_alphanumeric() || "-_./=:@%+,".contains(c));
    if plain { arg.into() } else { format!("'{}'", arg.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_printed_command_can_be_pasted_into_a_shell() {
        let r = Registration { program: "claude", commands: vec![words(&["mcp", "--", "/opt/my tools/it's", "mcp"])], restore: None };
        assert_eq!(r.lines(), [r"claude mcp -- '/opt/my tools/it'\''s' mcp"]);
    }

    #[test]
    fn an_entry_showtell_cannot_read_is_not_the_one_it_wants() {
        let wanted = Entry { command: Some("/opt/showtell".into()), args: vec!["mcp".into()], ..Entry::default() };
        let read = |v| entry(&v).same_as(&wanted);
        assert!(read(serde_json::json!({ "command": "/opt/showtell", "args": ["mcp"], "env": {} })));
        assert!(!read(serde_json::json!({ "type": "http", "url": "https://example.com" })));
        assert!(!read(serde_json::json!("nonsense")));
    }
}
