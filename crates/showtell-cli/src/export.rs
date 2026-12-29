//! `showtell export`: a recording's drawing requests as the body of a GitHub issue or a pull request comment.
//! Each request has what was drawn, the words said around it and one picture: its close-up, or its frame
//! when the recording kept no close-up. Nothing is posted. `--gh-issue` prints the `gh` command that would
//! post the body, and the pictures to drag into the issue, because `gh` cannot upload them.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::Args;
use serde::Serialize;

use showtell_core::integrations::quoted;
use showtell_core::library::{library_dir, Library, Recording};
use showtell_core::readme::{clock, describe_annotation, every_request, gaps, step_lines, Request};
use showtell_core::Transcript;

use crate::query::{answer, read, usage};

#[derive(Args)]
pub struct ExportArgs {
    /// `latest`, an id or the start of one, a folder name, or a path.
    #[arg(value_name = "RECORDING")]
    recording: String,
    #[command(flatten)]
    format: Format,
    /// For --markdown, the folder for issue.md and its pictures, `<recording>-issue` here unless given. For
    /// --gh-issue, the file for the body, `<recording>-issue.md` here unless given, or - to print it.
    #[arg(long, value_name = "PATH")]
    out: Option<PathBuf>,
    /// Print what was written as JSON, with the body.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct Format {
    /// Write issue.md, with a copy of each request's picture beside it.
    #[arg(long)]
    markdown: bool,
    /// Write the body of a GitHub issue, and print the `gh issue create` command that would post it and the
    /// pictures to drag into it. Runs nothing.
    #[arg(long)]
    gh_issue: bool,
}

#[derive(Serialize)]
struct Exported {
    id: String,
    title: String,
    /// The file the body is in, or none when it was printed.
    path: Option<PathBuf>,
    requests: usize,
    /// One picture a request, in their order: the copies beside issue.md, or for --gh-issue the recording's own
    /// files to drag into the issue.
    pictures: Vec<PathBuf>,
    /// For --gh-issue, the command that would post the body.
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    body: String,
}

pub fn run(a: ExportArgs) -> Result<ExitCode> {
    answer(export(&a))
}

fn export(a: &ExportArgs) -> Result<String> {
    let (rec, at) = read(Library::open(&library_dir()).resolve(&a.recording)?);
    if at.is_some() {
        return Err(usage("export takes a whole recording, without @ and a moment"));
    }
    let t = rec.transcript()?;
    let asked = every_request(&rec.manifest, &t);
    if asked.is_empty() {
        eprintln!("nothing was drawn or marked in {}, so the body has no requests", rec.manifest.id);
    }
    let stem = rec.dir.file_stem().map_or(rec.manifest.id.clone(), |s| s.to_string_lossy().into_owned());
    let out = |default: String| -> Result<PathBuf> { Ok(std::path::absolute(a.out.clone().unwrap_or_else(|| default.into()))?) };
    let mut done = Exported { id: rec.manifest.id.clone(), title: rec.manifest.title.clone(), path: None, requests: asked.len(), pictures: vec![], command: None, body: String::new() };

    if a.format.markdown {
        if a.out.as_deref() == Some(Path::new("-")) {
            return Err(usage("--markdown writes a folder; use --gh-issue - to print the body"));
        }
        let dir = out(format!("{stem}-issue"))?;
        let names: Vec<String> = asked.iter().enumerate().map(|(i, r)| format!("request-{}.{}", i + 1, extension(picture(r)))).collect();
        done.body = body(&rec, &t, &asked, |n, r| format!("![Request {n}: {}]({})", about(r), names[n - 1]));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        for (r, name) in asked.iter().zip(&names) {
            let to = dir.join(name);
            std::fs::copy(rec.dir.join(picture(r)), &to).with_context(|| format!("copying {} to {}", picture(r), to.display()))?;
            done.pictures.push(to);
        }
        let file = dir.join("issue.md");
        std::fs::write(&file, &done.body).with_context(|| format!("writing {}", file.display()))?;
        done.path = Some(file);
        if a.json {
            return Ok(serde_json::to_string(&done)? + "\n");
        }
        let path = done.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        return Ok(format!("wrote {path} with {} requests, and a picture of each beside it\n", asked.len()));
    }

    done.body = body(&rec, &t, &asked, |n, r| format!("<!-- Request {n}: drag {} here, {} -->", file_name(picture(r)), about(r)));
    done.pictures = asked.iter().map(|r| rec.dir.join(picture(r))).collect();
    let printed = a.out.as_deref() == Some(Path::new("-"));
    if !printed {
        let file = out(format!("{stem}-issue.md"))?;
        std::fs::write(&file, &done.body).with_context(|| format!("writing {}", file.display()))?;
        done.path = Some(file);
    }
    let body_file = done.path.as_ref().map_or("-".to_owned(), |p| quoted(&p.to_string_lossy()));
    let command = format!("gh issue create --title {} --body-file {body_file}", quoted(&done.title));
    let mut how = match &done.path {
        Some(path) => format!("wrote {}\nTo open the issue, run:\n  {command}\n", path.display()),
        None => format!("To open the issue, pipe the body into:\n  {command}\n"),
    };
    if !done.pictures.is_empty() {
        how.push_str("gh cannot upload pictures. Open the new issue, choose Edit, and drag each of these onto the line in the body that names it:\n");
        for p in &done.pictures {
            let _ = writeln!(how, "  {}", p.display());
        }
    }
    done.command = Some(command);
    if a.json {
        return Ok(serde_json::to_string(&done)? + "\n");
    }
    if printed {
        // The body goes to a pipe, and how to post it to the screen.
        eprint!("{how}");
        return Ok(done.body);
    }
    Ok(how)
}

/// The body, with `picture(n, request)` for the picture of request `n`.
fn body(rec: &Recording, t: &Transcript, asked: &[Request], picture: impl Fn(usize, &Request) -> String) -> String {
    let m = &rec.manifest;
    let made = m.created_at.get(..16).unwrap_or(&m.created_at).replace('T', " ");
    let mut out = format!("From the showtell recording **{}** (`{}`), made {made} UTC, {} long.", escape(&m.title), m.id, clock(m.duration_ms));
    out.push_str(match asked.len() {
        0 => " Nothing was drawn or marked in it.\n",
        _ => " Each request below is a drawing or mark, with what was said from 2 s before it to 2 s after it, and a picture of it.\n",
    });
    for gap in gaps(m) {
        let _ = write!(out, "\n{}\n", escape(&gap));
    }
    if !m.steps.is_empty() {
        out.push_str("\n### Steps to reproduce\n\nThe app in front and each click, at its time into the recording. Positions are pixels of the video.\n\n");
        for (at, line) in step_lines(&m.steps) {
            let _ = writeln!(out, "- {} {}", clock(at), escape(&line));
        }
    }
    for (i, r) in asked.iter().enumerate() {
        let n = i + 1;
        let drew: Vec<String> = r.drawn.iter().map(|a| escape(&describe_annotation(a))).collect();
        let _ = write!(out, "\n### Request {n}, {}\n\nDrew: {}\n\n", clock(r.t), drew.join("; "));
        if r.said.is_empty() {
            out.push_str("Said: nothing within 2 s\n\n");
        } else {
            out.push_str("Said:\n\n");
            for l in &r.said {
                let _ = writeln!(out, "- {} {}: \"{}\"", clock(l.start_ms), escape(t.speaker_label(&l.speaker)), escape(&l.text));
            }
            out.push('\n');
        }
        let _ = writeln!(out, "{}", picture(n, r));
    }
    out
}

/// The picture of a request: its close-up, or else the frame that shows it.
fn picture<'a>(r: &Request<'a>) -> &'a str {
    r.frame.crop_file.as_deref().unwrap_or(&r.frame.file)
}

fn about(r: &Request) -> &'static str {
    if r.frame.crop_file.is_some() { "close-up of what it points at" } else { "the whole frame" }
}

fn file_name(file: &str) -> String {
    Path::new(file).file_name().map_or(file.into(), |n| n.to_string_lossy().into_owned())
}

fn extension(file: &str) -> String {
    Path::new(file).extension().map_or("png".into(), |e| e.to_string_lossy().into_owned())
}

/// Text that Markdown shows as it is, on one line. A recording can come from someone else, so its words are
/// never markup.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' | '\r' => out.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '~' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}
