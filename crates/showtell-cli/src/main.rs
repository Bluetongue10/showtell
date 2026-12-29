mod check;
mod exact_frame;
mod export;
mod integrate;
mod mcp;
mod models;
mod query;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use clap::{Parser, Subcommand, ValueEnum};

use showtell_core::{align, attach, bundle, import, schema, validate, Cadence, Import};
use showtell_media::capture::Resolution;
use showtell_media::sources::{self, SourceSelection};

#[derive(Parser)]
#[command(name = "showtell", version, about = "Screen recordings that coding agents can read")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(flatten)]
    Query(query::Query),
    /// Check a fix: does what a drawing or mark points at look different now?
    ///
    /// Takes a fresh still of the display or window the recording captured, compares the area of the
    /// drawing's close-up with the screen from just before it was drawn, and writes the two side by
    /// side with the changed pixels. Exits 0 when the area changed, 4 when it did not and 5 when it
    /// cannot be checked.
    Check(check::CheckArgs),
    /// Tell a coding agent about showtell: register the MCP server with it and write a skill file, or install the plugin.
    Integrate(integrate::IntegrateArgs),
    /// Write a recording's drawing requests, with the words and a picture of each, as Markdown for a GitHub issue or a pull request comment. Posts nothing.
    Export(export::ExportArgs),
    /// Serve the recordings to a coding agent as MCP tools, on stdin and stdout.
    Mcp,
    /// Choose the speech model that transcribes, or add one of your own.
    Models {
        #[command(subcommand)]
        command: models::ModelsCommand,
    },
    /// Check a bundle against the schema and its own references.
    Validate { bundle: PathBuf },
    /// Print the JSON Schema generated from the bundle types.
    Schema {
        #[arg(value_enum, default_value_t = SchemaKind::Manifest)]
        kind: SchemaKind,
    },
    /// Attach a meeting transcript (VTT, SRT, timestamped text, transcript.json) to a bundle.
    Attach { bundle: PathBuf, file: PathBuf },
    /// Make a bundle from an existing video and a transcript file.
    Import {
        video: PathBuf,
        #[arg(long)]
        transcript: PathBuf,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
        /// How often to look for a changed screen: lite, balanced, heavy or seconds.
        #[arg(long, default_value_t)]
        cadence: Cadence,
    },
    /// Run processing again on a kept capture (`~/Recordings/showtell/.work/<id>`).
    Process {
        work_dir: PathBuf,
        /// How often to look for a changed screen: lite, balanced, heavy or seconds.
        /// Defaults to the cadence the capture was made with.
        #[arg(long)]
        cadence: Option<Cadence>,
    },
    /// List connected monitors and open application windows.
    Sources {
        /// Print machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Record a display or window for a fixed time without the app, then process it into a bundle.
    Record {
        #[arg(long, default_value_t = 8)]
        seconds: u64,
        /// Also record system audio, as Meeting mode does.
        #[arg(long)]
        meeting: bool,
        /// Recording size preset: native, 1080p or 720p.
        #[arg(long, default_value_t)]
        resolution: Resolution,
        /// Display ID or name to record (see `showtell sources`).
        #[arg(long, conflicts_with = "window")]
        display: Option<String>,
        /// Window ID to record (see `showtell sources`).
        #[arg(long, conflicts_with = "display")]
        window: Option<String>,
        /// How often to look for a changed screen: lite, balanced, heavy or seconds.
        #[arg(long, default_value_t)]
        cadence: Cadence,
        /// Add a box and a mark halfway through, to exercise frame rendering.
        #[arg(long)]
        demo_annotations: bool,
        /// Stop after capture and print the work folder instead of processing.
        #[arg(long)]
        capture_only: bool,
        /// Do not note the app in front and the clicks as repro steps.
        #[arg(long)]
        no_steps: bool,
    },
    /// Start or stop recording in the running app (same as the start/stop shortcut).
    Toggle,
    /// Toggle draw mode in the running app.
    Draw,
    /// Pause or resume the running recording.
    Pause,
    /// Mark this moment in the running recording.
    Mark,
    /// Show or hide the transcript overlay.
    Overlay,
    /// Show the control panel.
    Panel,
}

#[derive(Clone, Copy, ValueEnum)]
enum SchemaKind {
    Manifest,
    Transcript,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Query(q) => query::run(q),
        Command::Check(a) => check::run(a),
        Command::Integrate(a) => integrate::run(a),
        Command::Export(a) => export::run(a),
        Command::Mcp => mcp::run(),
        Command::Models { command } => models::run(command),
        Command::Validate { bundle } => cmd_validate(&bundle),
        Command::Schema { kind } => cmd_schema(kind),
        Command::Attach { bundle, file } => cmd_attach(&bundle, &file),
        Command::Sources { json } => cmd_sources(json),
        Command::Record { seconds, meeting, resolution, display, window, cadence, demo_annotations, capture_only, no_steps } => {
            cmd_record(seconds, meeting, resolution, display.as_deref(), window.as_deref(), cadence, demo_annotations, capture_only, !no_steps)
        }
        Command::Import { video, transcript, title, out, cadence } => cmd_import(&video, &transcript, title.as_deref(), out.as_deref(), cadence),
        Command::Process { work_dir, cadence } => cmd_process(&work_dir, cadence),
        Command::Toggle => cmd_control("toggle"),
        Command::Draw => cmd_control("draw"),
        Command::Pause => cmd_control("pause"),
        Command::Mark => cmd_control("mark"),
        Command::Overlay => cmd_control("overlay"),
        Command::Panel => cmd_control("panel"),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_validate(dir: &Path) -> anyhow::Result<ExitCode> {
    let report = validate::validate_bundle(dir);
    for w in &report.warnings {
        eprintln!("warning: {w}");
    }
    for e in &report.errors {
        eprintln!("error: {e}");
    }
    if !report.errors.is_empty() {
        eprintln!("invalid: {} ({} errors)", dir.display(), report.errors.len());
        // As in the read commands: 3 for a broken bundle, 1 when there is nothing at the path.
        return Ok(ExitCode::from(if dir.exists() { 3 } else { 1 }));
    }
    let (m, t) = bundle::read_bundle(dir)?;
    println!("ok: {} ({} annotations, {} frames, {} words)", dir.display(), m.annotations.len(), m.frames.len(), t.words.len());
    Ok(ExitCode::SUCCESS)
}

fn cmd_schema(kind: SchemaKind) -> anyhow::Result<ExitCode> {
    let v = match kind {
        SchemaKind::Manifest => schema::manifest_schema(),
        SchemaKind::Transcript => schema::transcript_schema(),
    };
    print!("{}", schema::to_pretty(&v));
    Ok(ExitCode::SUCCESS)
}

fn cmd_attach(dir: &Path, file: &Path) -> anyhow::Result<ExitCode> {
    let (mut m, mut t) = bundle::read_bundle(dir)?;
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let name = file.file_name().and_then(|n| n.to_str()).context("transcript file has no name")?.to_owned();
    let imp = import::parse_transcript(&bytes, &name)?;
    let al = align::align(&imp.cues, &t.words);

    let rel = format!("imports/{name}");
    std::fs::create_dir_all(dir.join("imports"))?;
    std::fs::write(dir.join(&rel), &bytes)?;

    attach::apply_import(&mut t, &imp, &al, &rel);
    m.transcript.granularity = t.granularity;
    m.transcript.language = t.language.clone();
    m.imports.retain(|i| i.file != rel);
    m.imports.push(Import { file: rel.clone(), format: imp.format.clone(), offset_ms: al.offset_ms, matched_words: al.matched_words, confidence: al.confidence });
    m.captions = Some("captions.vtt".into());
    bundle::write_bundle_files(dir, &m, &t)?;

    let names: Vec<&str> = t.speakers.iter().filter(|s| s.source == showtell_core::SpeakerSource::Import).map(|s| s.label.as_str()).collect();
    println!(
        "attached {rel} ({}): offset {:+} ms, {}/{} words matched, {} confidence; speakers: {}",
        imp.format,
        al.offset_ms,
        al.matched_words,
        al.total_words,
        if al.confidence == showtell_core::Confidence::High { "high" } else { "low" },
        if names.is_empty() { "none named".to_owned() } else { names.join(", ") },
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_import(video: &Path, transcript: &Path, title: Option<&str>, out: Option<&Path>, cadence: Cadence) -> anyhow::Result<ExitCode> {
    let out = out.map(Path::to_path_buf).unwrap_or_else(showtell_media::pipeline::library_dir);
    let dir = showtell_media::importer::import_media(video, transcript, &out, title, cadence)?;
    println!("{}", dir.display());
    cmd_validate(&dir)
}

fn cmd_process(work_dir: &Path, cadence: Option<Cadence>) -> anyhow::Result<ExitCode> {
    use showtell_media::{pipeline, session::RecordingSession, transcribe::Engine};
    let mut session = RecordingSession::load(work_dir)?;
    session.screenshot_cadence = cadence.unwrap_or(session.screenshot_cadence);
    let mut last = String::new();
    let result = pipeline::process(&Engine::load, &session, &pipeline::library_dir(), |p| {
        let running = p.steps.iter().find(|s| s.status == pipeline::StepStatus::Running).map(|s| s.name.clone()).unwrap_or_default();
        if running != last {
            eprintln!("{:>3.0}%  {running}", p.progress * 100.0);
            last = running;
        }
    });
    match result {
        Ok(dir) => {
            println!("{}", dir.display());
            cmd_validate(&dir)
        }
        Err(f) => Err(f.error.context(format!("step failed: {}", f.step))),
    }
}

fn cmd_sources(as_json: bool) -> anyhow::Result<ExitCode> {
    let found = sources::discover()?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&found)?);
        return Ok(ExitCode::SUCCESS);
    }
    println!("Displays:");
    if found.displays.is_empty() {
        println!("  (none)");
    } else {
        for d in &found.displays {
            let main = if d.main { "  (main)" } else { "" };
            let logical = if (d.width, d.height) != (d.pixel_width, d.pixel_height) {
                format!(" ({}x{} pt)", d.width, d.height)
            } else {
                String::new()
            };
            println!("  {:<12} {:<32} {}x{}{}{}", d.id, d.name, d.pixel_width, d.pixel_height, logical, main);
        }
    }
    println!("\nWindows:");
    if found.windows.is_empty() {
        println!("  (none)");
    } else {
        for w in &found.windows {
            println!("  {:<12} {:<44} {}x{}", w.id, w.label(), w.pixel_width, w.pixel_height);
        }
    }
    if !found.notes.is_empty() {
        println!();
        for note in &found.notes {
            println!("Note: {note}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_record(
    seconds: u64,
    meeting: bool,
    resolution: Resolution,
    display: Option<&str>,
    window: Option<&str>,
    screenshot_cadence: Cadence,
    demo_annotations: bool,
    capture_only: bool,
    steps: bool,
) -> anyhow::Result<ExitCode> {
    use showtell_core::Mode;
    use showtell_media::capture::{wall_us, CaptureConfig, FfmpegCapture, Probe};
    use showtell_media::session::{RecordingSession, WallAnnotation};
    use showtell_media::{ffmpeg, importer, pipeline, process};
    use std::time::Duration;

    let (selection, strict) = match (display, window) {
        (Some(d), None) => (SourceSelection::display(d, None), true),
        (None, Some(w)) => (SourceSelection::window(w, None, None), true),
        (None, None) => (SourceSelection::main_display(), false),
        (Some(_), Some(_)) => anyhow::bail!("use either --display or --window, not both"),
    };
    let (cfg, fallback) = CaptureConfig::from_probe(&Probe::take()?, &selection, meeting, resolution, strict)?;
    if let Some(note) = fallback {
        eprintln!("warning: {note}");
    }
    let id = importer::new_id();
    let (created_at, local_stamp) = importer::now_stamps();
    let work_dir = pipeline::work_dir(&id);
    std::fs::create_dir_all(&work_dir)?;
    let mode = if meeting { Mode::Meeting } else { Mode::Walkthrough };
    let title = format!("{} from the CLI", if meeting { "Meeting" } else { "Walkthrough" });
    let mut session = RecordingSession { id, title, mode, created_at, local_stamp, cfg: cfg.clone(), screenshot_cadence, work_dir: work_dir.clone(), segments: vec![], annotations: vec![], own_windows: vec![] };
    let mut capture = FfmpegCapture::new(cfg.clone(), work_dir.join("ffmpeg.log"));
    eprintln!("recording {} at {}x{} for {seconds} s ({})", cfg.source_name(), cfg.width, cfg.height, cfg.backend.label());
    let asked_to_quit = process::quit_requests()?;
    let half = Duration::from_millis(seconds * 500);
    let watch = steps.then(|| showtell_media::steps::Watch::start(&cfg, &work_dir));
    session.start_segment(&mut capture)?;
    let mut quit = asked_to_quit.recv_timeout(half).ok();
    if demo_annotations {
        let (w, h) = (cfg.width as i64, cfg.height as i64);
        let now = wall_us();
        session.annotations.push(WallAnnotation::Drawn {
            id: "a1".into(),
            ann: serde_json::json!({ "kind": "box", "color": "#FF514D", "bbox": [w / 4, h / 4, w / 2, h / 2] }),
            start_us: now - 400_000,
            end_us: now,
            cleared_us: None,
        });
        session.annotations.push(WallAnnotation::Mark { id: "m1".into(), wall_us: now, at: Some([(w / 2) as i32, (h / 2) as i32]), label: Some("cli".into()) });
    }
    quit = quit.or_else(|| asked_to_quit.recv_timeout(half).ok());
    session.stop_segment(&mut capture)?;
    drop(watch);
    quit = quit.or_else(|| asked_to_quit.try_recv().ok());
    // From here a signal ends the process again.
    drop(asked_to_quit);
    if let Some(signal) = quit {
        eprintln!("stopped early. Make the bundle of what was recorded with: showtell process {}", work_dir.display());
        return Ok(ExitCode::from(128 + signal as u8));
    }
    let segment = session.segments.last().context("nothing was recorded")?;
    let (files, spawn, stop) = (&segment.files, segment.spawn_wall_us, segment.stop_wall_us.unwrap_or(segment.spawn_wall_us));
    for (name, stream) in [("video", "v:0"), ("mic", "a:0"), ("system", "a:1")] {
        if let Some((first, last)) = ffmpeg::stream_span(&files.video, stream)? {
            let first_wall = first + files.pts_epoch_us as f64 / 1e6;
            eprintln!("{name}: starts {:+.3} s from start, spans {:.3} s of {:.3} s", first_wall - spawn as f64 / 1e6, last - first, (stop - spawn) as f64 / 1e6);
        }
    }
    for raw in [Some(&files.live_mic), files.live_system.as_ref()].into_iter().flatten() {
        let bytes = std::fs::metadata(raw).map(|m| m.len()).unwrap_or(0);
        eprintln!("{}: {:.3} s of 16 kHz PCM", raw.file_name().unwrap_or_default().to_string_lossy(), bytes as f64 / 32000.0);
    }
    if capture_only {
        println!("{}", work_dir.display());
        return Ok(ExitCode::SUCCESS);
    }
    cmd_process(&work_dir, None)
}

fn control_socket() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("showtell.sock")
}

fn cmd_control(action: &str) -> anyhow::Result<ExitCode> {
    use std::io::{BufRead, BufReader, Write};
    let path = control_socket();
    let mut s = std::os::unix::net::UnixStream::connect(&path)
        .map_err(|e| anyhow::anyhow!("showtell is not running ({}: {e}). Start the showtell app first", path.display()))?;
    writeln!(s, "{action}")?;
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply)?;
    println!("{action}: {}", reply.trim());
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_cli_parses_resolution_and_defaults_to_1080p() {
        let def = Cli::try_parse_from(["showtell", "record"]).unwrap();
        assert!(matches!(def.command, Command::Record { resolution: Resolution::P1080, .. }));

        for (arg, expected) in [("native", Resolution::Native), ("1080p", Resolution::P1080), ("720p", Resolution::P720)] {
            let cli = Cli::try_parse_from(["showtell", "record", "--resolution", arg]).unwrap();
            assert!(matches!(cli.command, Command::Record { resolution, .. } if resolution == expected));
        }

        assert!(Cli::try_parse_from(["showtell", "record", "--resolution", "4k"]).is_err());
    }

    #[test]
    fn record_process_and_import_take_a_cadence() {
        let parse = |args: &str| Cli::try_parse_from(args.split(' ')).map(|c| c.command);
        assert!(matches!(parse("showtell record").unwrap(), Command::Record { cadence: Cadence::Balanced, .. }));
        assert!(matches!(parse("showtell record --cadence heavy").unwrap(), Command::Record { cadence: Cadence::Heavy, .. }));
        assert!(matches!(parse("showtell process dir").unwrap(), Command::Process { cadence: None, .. }));
        assert!(matches!(parse("showtell process dir --cadence lite").unwrap(), Command::Process { cadence: Some(Cadence::Lite), .. }));
        let Command::Import { cadence, .. } = parse("showtell import v.mp4 --transcript t.vtt --cadence 1.5").unwrap() else { panic!() };
        assert_eq!(cadence.interval_ms(), 1500);
        assert!(parse("showtell record --cadence 0").is_err());
        assert!(parse("showtell record --cadence often").is_err());
    }

    #[test]
    fn cli_parses_sources_and_display_or_window_flags() {
        let s = Cli::try_parse_from(["showtell", "sources"]).unwrap();
        assert!(matches!(s.command, Command::Sources { json: false }));

        let sj = Cli::try_parse_from(["showtell", "sources", "--json"]).unwrap();
        assert!(matches!(sj.command, Command::Sources { json: true }));

        let d = Cli::try_parse_from(["showtell", "record", "--display", "HDMI-1"]).unwrap();
        assert!(matches!(d.command, Command::Record { display: Some(ref id), window: None, .. } if id == "HDMI-1"));

        let w = Cli::try_parse_from(["showtell", "record", "--window", "0x2a00003"]).unwrap();
        assert!(matches!(w.command, Command::Record { display: None, window: Some(ref id), .. } if id == "0x2a00003"));

        assert!(Cli::try_parse_from(["showtell", "record", "--display", "1", "--window", "2"]).is_err());
    }
}
