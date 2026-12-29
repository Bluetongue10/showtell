//! `showtell integrate <app> --plugin`: showtell's plugin folder, and the app's own commands that install it.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use showtell_core::integrations::{remove, App, Change, Registration};

use super::{var, verbs, IntegrateArgs};

pub fn run(app: &App, a: &IntegrateArgs) -> Result<ExitCode> {
    let program = app.plugin_program()?;
    let root = app.plugin_root(var)?;
    if a.remove { take_out(app, program, &root, a) } else { put_in(app, program, &root, a) }
}

fn put_in(app: &App, program: &str, root: &Path, a: &IntegrateArgs) -> Result<ExitCode> {
    let files = app.plugin_files(var, root, &std::env::current_exe()?)?;
    let changed = files.iter().any(Change::is_needed);
    // Both fail before anything is written, when the folder or the app's marketplace is someone else's.
    let todo = app.plugin_register(var, root, changed)?;
    let (server, skill) = old_ways(app);

    if changed {
        for change in files.iter().filter(|c| c.is_needed()) {
            change_file(change, a)?;
        }
    } else {
        println!("already up to date: {}", root.display());
    }
    match todo {
        None => println!("{program} is not on PATH, so the plugin was not installed. Run this again once it is"),
        Some(todo) if todo.lines().is_empty() => println!("the plugin is already installed in {program}"),
        Some(todo) => commands(&todo, a)?,
    }
    // The plugin brings the server and the skill, so the ones from `showtell integrate` would be a second copy.
    if let Some(server) = server {
        commands(&server, a)?;
    }
    if let Some(skill) = skill {
        change_file(&skill, a)?;
    }
    Ok(ExitCode::SUCCESS)
}

fn take_out(app: &App, program: &str, root: &Path, a: &IntegrateArgs) -> Result<ExitCode> {
    let (gone, kept) = app.plugin_removals(root)?;
    match app.plugin_unregister(var, root)? {
        None => println!("{program} is not on PATH, so its plugins were not checked"),
        Some(todo) if todo.lines().is_empty() => println!("the plugin is not installed in {program}"),
        Some(todo) => commands(&todo, a)?,
    }
    if gone.is_empty() {
        println!("nothing to remove: {}", root.display());
    }
    for change in &gone {
        change_file(change, a)?;
    }
    for path in kept {
        println!("kept {}, which is not as showtell wrote it", path.display());
    }
    if !a.dry_run {
        app.prune_plugin(root);
    }
    Ok(ExitCode::SUCCESS)
}

/// What `showtell integrate <app>` made, that the plugin makes needless, and is still there. A server or a
/// skill file that cannot be read is left alone.
fn old_ways(app: &App) -> (Option<Registration>, Option<Change>) {
    let server = app.unregister_own(var).ok().flatten().filter(|todo| !todo.lines().is_empty());
    let skill = app.skill_path(var).and_then(|path| remove(&path)).ok().filter(Change::is_needed);
    (server, skill)
}

fn commands(todo: &Registration, a: &IntegrateArgs) -> Result<()> {
    if !a.dry_run {
        todo.apply()?;
    }
    for line in todo.lines() {
        println!("{} {line}", if a.dry_run { "would run" } else { "ran" });
    }
    Ok(())
}

fn change_file(change: &Change, a: &IntegrateArgs) -> Result<()> {
    let (would, did) = verbs(change);
    let shown = change.path.display();
    if a.dry_run {
        println!("would {would} {shown}");
    } else {
        let backup = change.apply()?;
        println!("{did} {shown}");
        if let Some(b) = backup {
            println!("kept the file as it was in {}", b.display());
        }
    }
    Ok(())
}
