//! `showtell integrate`: tell a coding agent about showtell, by registering its MCP server and
//! writing a skill file, or installing showtell as a plugin.

mod plugin;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Args;
use showtell_core::integrations::{install, remove, App, Change, APPS};

#[derive(Args)]
pub struct IntegrateArgs {
    #[arg(value_parser = ["claude-code", "codex"])]
    app: String,
    /// Print the commands that would run, and the file that would change with what it would hold.
    #[arg(long)]
    dry_run: bool,
    /// Take the MCP server and showtell's text out again.
    #[arg(long)]
    remove: bool,
    /// Install showtell as the app's plugin, which brings its MCP server and skill, instead of the MCP
    /// server and skill file alone. With --remove, take the plugin out. Takes out the server and skill
    /// file that `showtell integrate` wrote, so that the app does not have two.
    #[arg(long)]
    plugin: bool,
}

pub fn run(a: IntegrateArgs) -> Result<ExitCode> {
    let app = APPS.iter().find(|app| app.id == a.app).context("unknown app")?;
    if a.plugin {
        return plugin::run(app, &a);
    }
    let path = app.skill_path(var)?;
    let exe = std::env::current_exe()?;
    let skill = |mcp: bool| if a.remove { remove(&path) } else { install(&path, &exe, mcp) };
    // Stops here, with nothing changed, when the skill file there is not showtell's.
    skill(true)?;

    let (has_server, code) = match change_server(app, &exe, &a) {
        Ok(has_server) => (has_server, ExitCode::SUCCESS),
        // The commands work without the server, so the agent still hears of them.
        Err(e) => {
            eprintln!("error: {e:#}");
            (false, ExitCode::FAILURE)
        }
    };
    change_skill(&skill(has_server)?, &a)?;
    Ok(code)
}

/// Registers the server or takes it out, and returns whether the app has it.
fn change_server(app: &App, exe: &std::path::Path, a: &IntegrateArgs) -> Result<bool> {
    let todo = if a.remove { app.unregister(var)? } else { app.register(var, exe)? };
    let Some(todo) = todo else {
        let effect = if a.remove { "its MCP servers were not checked" } else { "the MCP server was not registered" };
        println!("{} is not on PATH, so {effect}", app.program());
        return Ok(false);
    };
    let lines = todo.lines();
    if lines.is_empty() {
        println!("the MCP server is {} registered with {}", if a.remove { "not" } else { "already" }, app.program());
    }
    if !a.dry_run {
        todo.apply()?;
    }
    for line in lines {
        println!("{} {line}", if a.dry_run { "would run" } else { "ran" });
    }
    Ok(!a.remove)
}

fn change_skill(change: &Change, a: &IntegrateArgs) -> Result<()> {
    let shown = change.path.display();
    if !change.is_needed() {
        println!("{}: {shown}", if a.remove { "nothing to remove" } else { "already up to date" });
        return Ok(());
    }
    let (would, did) = verbs(change);
    if a.dry_run {
        println!("would {would} {shown}");
        if let Some(after) = &change.after {
            print!("\n{after}");
        }
        return Ok(());
    }
    let backup = change.apply()?;
    println!("{did} {shown}");
    if let Some(b) = backup {
        println!("kept the file as it was in {}", b.display());
    }
    Ok(())
}

/// What a change does to its file, as a verb to come and a verb done.
fn verbs(change: &Change) -> (&'static str, &'static str) {
    match (&change.before, &change.after) {
        (None, _) => ("create", "created"),
        (Some(_), None) => ("delete", "deleted"),
        (Some(_), Some(_)) => ("update", "updated"),
    }
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}
