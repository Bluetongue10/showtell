use crate::ffmpeg;
use crate::making::Unfinished;
use crate::pipeline::{os_name, pick_frames_deduped, render_and_write};
use showtell_core::*;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub fn now_stamps() -> (String, String) {
    let date = |fmt: &str, utc: bool| {
        let mut c = std::process::Command::new("date");
        if utc {
            c.arg("-u");
        }
        c.arg(fmt).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    };
    (date("+%Y-%m-%dT%H:%M:%SZ", true), date("+%Y-%m-%d_%H%M", false))
}

pub fn new_id() -> String {
    format!("{:016X}", crate::capture::wall_us())
}

/// The rate of the imported video. Some have a picture only when the screen changed, and then the
/// average is far too low.
fn constant_rate(average: u32) -> u32 {
    if (24..=60).contains(&average) { average } else { 30 }
}

/// Any video plus a transcript file becomes a new `import` bundle. An error's first line says what
/// failed and for which file, for the person who chose them. The cause follows.
pub fn import_media(video: &Path, transcript_file: &Path, out_dir: &Path, title: Option<&str>, cadence: Cadence) -> Result<PathBuf> {
    for file in [video, transcript_file] {
        std::fs::File::open(file).with_context(|| match file.try_exists() {
            Ok(false) => format!("There is no file at {}", file.display()),
            _ => format!("{} cannot be opened", file.display()),
        })?;
    }
    let vname = video.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let probe = ffmpeg::probe(video).map_err(|err| match err.is::<std::io::Error>() {
        true => err,
        false => err.context(format!("{vname} is not a video that can be read. Choose a video file, such as an .mp4, .mov, .mkv or .webm")),
    })?;
    let fname = transcript_file.file_name().context("transcript path has no file name")?.to_string_lossy().into_owned();
    let imported = std::fs::read(transcript_file).map_err(Into::into).and_then(|bytes| import::parse_transcript(&bytes, &fname)).with_context(|| {
        format!("{fname} is not a transcript that can be read. Choose a .vtt or .srt file, a text file with times, or a transcript.json from showtell")
    })?;

    let (created_at, stamp) = now_stamps();
    let title = title
        .map(str::to_string)
        .unwrap_or_else(|| video.file_stem().map(|s| s.to_string_lossy().replace(['-', '_'], " ")).unwrap_or_else(|| "Imported video".into()));
    let id = new_id();
    let dir = bundle::claim_dir(out_dir, &stamp, &title, &id)?;
    let _unfinished = Unfinished::new(&dir)?;
    let video_in = dir.join("source.mp4");
    let fill = || -> Result<()> {
        std::fs::create_dir_all(dir.join("imports"))?;
        let import_rel = format!("imports/{fname}");
        std::fs::copy(transcript_file, dir.join(&import_rel))?;

        let mut t = Transcript::empty("und");
        let al = align::Alignment { offset_ms: 0, matched_words: 0, total_words: 0, confidence: Confidence::Low };
        attach::apply_import(&mut t, &imported, &al, &import_rel);

        let fps = constant_rate(probe.fps);
        // Repeats pictures so that each one lasts as long as it was on screen, and the last one to the
        // end of the sound. Then a seek finds the right one in any program, and so does the search for
        // scene changes.
        let mut filter = format!("fps={fps}:start_time=0");
        if probe.duration_ms > 0 {
            let end = probe.duration_ms as f64 / 1000.0;
            filter += &format!(",tpad=stop_mode=clone:stop_duration={end},trim=end={end}");
        }
        let encode = [
            "-i", &video.to_string_lossy(), "-map", "0:v:0", "-map", "0:a?", "-vf", &filter, "-c:v", "libx264", "-preset", "veryfast",
            "-pix_fmt", "yuv420p", "-c:a", ffmpeg::AAC, "-movflags", "+faststart", &video_in.to_string_lossy(),
        ];
        ffmpeg::run(&[&ffmpeg::IMPORTED_VIDEO[..], &encode].concat())?;
        let grid = scenes::Grid::for_video(probe.width, probe.height);
        let (frames, screenshot_cadence) = pick_frames_deduped(&video_in, grid, vec![], cadence, &[], &t.words, probe.duration_ms);
        let mut m = Manifest {
            schema: BUNDLE_SCHEMA.into(),
            id,
            title,
            created_at,
            duration_ms: probe.duration_ms,
            mode: Mode::Import,
            recorder: Recorder { version: env!("CARGO_PKG_VERSION").into(), os: os_name(), capture: "import".into(), extra: Default::default() },
            video: Video { file: "video.mp4".into(), width: probe.width, height: probe.height, fps, overlay: Overlay::Excluded, subtitles: None, extra: Default::default() },
            source: Some(Source {
                kind: SourceKind::File,
                name: vname.clone(),
                width_px: probe.width,
                height_px: probe.height,
                scale: None,
                id: None,
                app: None,
                title: None,
            }),
            audio: Audio::default(),
            transcript: TranscriptRef { file: "transcript.json".into(), language: t.language.clone(), granularity: t.granularity, error: None },
            captions: None,
            imports: vec![Import { file: import_rel, format: imported.format.clone(), offset_ms: 0, matched_words: 0, confidence: Confidence::High }],
            pauses: vec![],
            annotations: vec![],
            frames,
            screenshot_cadence,
            contact_sheet: None,
            steps: vec![],
            steps_note: None,
            readme: "README.md".into(),
            extra: Default::default(),
        };
        render_and_write(&dir, &mut m, &t, &video_in)
    };
    if let Err(failed) = fill() {
        // The next try gets an id of its own and would never find this folder.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(failed.context(format!("{vname} could not be made into a recording. The file may be damaged, or the disk may be full")));
    }
    std::fs::remove_file(&video_in)?;
    Ok(dir)
}
