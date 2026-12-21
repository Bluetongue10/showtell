//! `showtell models`: which speech model transcribes, and the models you add yourself.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Subcommand, ValueEnum};
use showtell_media::models::{Entry, Models, NewModel, Scope, Status};

#[derive(Subcommand)]
pub enum ModelsCommand {
    /// List the models, mark the one in use, and say which are on this computer.
    List {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Use a model from now on. It downloads the first time a recording is transcribed.
    Use {
        /// An id from `showtell models list`.
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Add a model of your own: a GGUF file on this computer, or an https:// download.
    ///
    /// Adding does not switch to it. A file on this computer is read where it is. A download is saved once,
    /// in showtell's models folder.
    Add {
        /// The absolute path of the file (or ~/...), or an https:// URL to download it from.
        source: String,
        /// What the list calls it.
        #[arg(long)]
        label: String,
        /// How the model is named in `showtell models use` and in transcript.json. Made from the label when absent.
        #[arg(long)]
        id: Option<String>,
        /// What it transcribes.
        #[arg(long, value_enum, default_value_t = Language::English)]
        language: Language,
        /// A note for the list, such as "German only".
        #[arg(long)]
        note: Option<String>,
        /// The SHA-256 the download must have. Only for URLs.
        #[arg(long)]
        sha256: Option<String>,
        /// Use it from now on, as `models use` does.
        #[arg(long = "use")]
        use_now: bool,
        #[arg(long)]
        json: bool,
    },
    /// Take a model you added out of the list. A file you pointed to stays where it is.
    Remove {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, ValueEnum, PartialEq, Eq, Debug)]
pub enum Language {
    /// Understands English only. Usually the smaller and more accurate choice for English speech.
    English,
    /// Understands more than one language.
    Multilingual,
}

impl From<Language> for Scope {
    fn from(l: Language) -> Scope {
        match l {
            Language::English => Scope::English,
            Language::Multilingual => Scope::Multilingual,
        }
    }
}

pub fn run(cmd: ModelsCommand) -> Result<ExitCode> {
    run_with(&Models::system(), cmd, &std::env::current_dir().context("the current folder")?)
}

/// `cwd` makes a relative path absolute.
fn run_with(models: &Models, cmd: ModelsCommand, cwd: &Path) -> Result<ExitCode> {
    match cmd {
        ModelsCommand::List { json } => list(models, json)?,
        ModelsCommand::Use { id, json } => {
            let e = models.select(&id)?;
            show(&e, json, &format!("using {} ({})", e.id, status_words(&e)))?;
            if !json {
                note_override(models);
            }
        }
        ModelsCommand::Add { source, label, id, language, note, sha256, use_now, json } => {
            let source = if source.starts_with("https://") || source.starts_with("http://") || source.starts_with("~/") || Path::new(&source).is_absolute() {
                source
            } else {
                cwd.join(&source).to_string_lossy().into_owned()
            };
            let mut e = models.add(NewModel { id, label, source, scope: Some(language.into()), note, sha256 })?;
            if use_now {
                e = models.select(&e.id)?;
            }
            let what = if e.selected { "added and using" } else { "added" };
            show(&e, json, &format!("{what} {} ({}, {})", e.id, e.scope.label(), status_words(&e)))?;
        }
        ModelsCommand::Remove { id, json } => {
            let e = models.remove(&id)?;
            show(&e, json, &format!("removed {}", e.id))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn show(e: &Entry, json: bool, human: &str) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(e)?);
    } else {
        println!("{human}");
    }
    Ok(())
}

fn status_words(e: &Entry) -> &'static str {
    match e.status {
        Status::Ready => "on this computer",
        Status::Download => "downloads on first use",
        Status::Missing => "file is missing",
    }
}

fn note_override(models: &Models) {
    if let Some(p) = models.override_path() {
        eprintln!("note: SHOWTELL_MODEL is set, so {} transcribes until it is unset", p.display());
    }
}

fn list(models: &Models, json: bool) -> Result<()> {
    let entries = models.list();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "selected": models.selected_id(),
                "override": models.override_path(),
                "models": entries,
            }))?
        );
        return Ok(());
    }
    let width = entries.iter().map(|e| e.id.len()).max().unwrap_or(0);
    for e in &entries {
        let size = e.size_bytes.map(|b| format!("{} MB", (b + 500_000) / 1_000_000)).unwrap_or_else(|| "-".into());
        let mut tags = vec![];
        if e.default {
            tags.push("default");
        }
        if !e.builtin {
            tags.push("yours");
        }
        let tags = if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) };
        println!(
            "{} {:<width$}  {:<12}  {:>7}  {}{}",
            if e.selected { "*" } else { " " },
            e.id,
            e.scope.label(),
            size,
            status_words(e),
            tags,
        );
        println!("  {:<width$}  {}{}", "", e.name, e.license.as_deref().map(|l| format!(" · {l}")).unwrap_or_default());
    }
    println!("\n* is the model in use. Switch with `showtell models use <id>`; add your own with `showtell models add`.");
    if let Some(p) = models.override_path() {
        println!("SHOWTELL_MODEL is set, so {} transcribes whichever model is marked.", p.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Command};
    use clap::Parser;

    fn parse(args: &str) -> ModelsCommand {
        let Command::Models { command } = Cli::try_parse_from(args.split(' ')).unwrap().command else { panic!("not models") };
        command
    }

    #[test]
    fn the_subcommands_and_their_defaults_parse() {
        assert!(matches!(parse("showtell models list"), ModelsCommand::List { json: false }));
        assert!(matches!(parse("showtell models list --json"), ModelsCommand::List { json: true }));
        assert!(matches!(parse("showtell models use parakeet-tdt-0.6b-v3"), ModelsCommand::Use { ref id, .. } if id == "parakeet-tdt-0.6b-v3"));
        assert!(matches!(parse("showtell models remove mine"), ModelsCommand::Remove { ref id, .. } if id == "mine"));
        let ModelsCommand::Add { language, use_now, id, .. } = parse("showtell models add /m/a.gguf --label A") else { panic!() };
        assert_eq!((language, use_now, id), (Language::English, false, None));
        let ModelsCommand::Add { language, use_now, .. } = parse("showtell models add https://h/a.gguf --label A --language multilingual --use") else { panic!() };
        assert_eq!((language, use_now), (Language::Multilingual, true));
        for bad in ["showtell models", "showtell models add /m/a.gguf", "showtell models add /m/a.gguf --label A --language klingon", "showtell models use"] {
            assert!(Cli::try_parse_from(bad.split(' ')).is_err(), "{bad}");
        }
    }
}
