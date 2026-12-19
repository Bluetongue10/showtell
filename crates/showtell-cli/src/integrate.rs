//! `showtell integrate`: tell a coding agent that showtell's commands exist.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Args;
use showtell_core::integrations::{install, remove, APPS};

#[derive(Args)]
pub struct IntegrateArgs {
    #[arg(value_parser = ["claude-code", "codex"])]
    app: String,
    /// Print the file that would change, and what it would hold, without writing.
    #[arg(long)]
    dry_run: bool,
    /// Take showtell's text out again.
    #[arg(long)]
    remove: bool,
}

pub fn run(a: IntegrateArgs) -> Result<ExitCode> {
    let app = APPS.iter().find(|app| app.id == a.app).context("unknown app")?;
    let path = app.skill_path(|v| std::env::var_os(v).map(PathBuf::from))?;
    let change = if a.remove { remove(&path)? } else { install(&path, &std::env::current_exe()?)? };
    let shown = path.display();
    if !change.is_needed() {
        println!("{}: {shown}", if a.remove { "nothing to remove" } else { "already up to date" });
        return Ok(ExitCode::SUCCESS);
    }
    let (would, did) = match (&change.before, &change.after) {
        (None, _) => ("create", "created"),
        (Some(_), None) => ("delete", "deleted"),
        (Some(_), Some(_)) => ("update", "updated"),
    };
    if a.dry_run {
        println!("would {would} {shown}");
        if let Some(after) = &change.after {
            print!("\n{after}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let backup = change.apply()?;
    println!("{did} {shown}");
    if let Some(b) = backup {
        println!("kept the file as it was in {}", b.display());
    }
    Ok(ExitCode::SUCCESS)
}
