use crate::ffmpeg;
use crate::pipeline::{os_name, pick_frames, render_and_write};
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

/// Any video plus a transcript file becomes a new `import` bundle.
pub fn import_media(video: &Path, transcript_file: &Path, out_dir: &Path, title: Option<&str>, cadence: Cadence) -> Result<PathBuf> {
    let probe = ffmpeg::probe(video)?;
    let bytes = std::fs::read(transcript_file).with_context(|| format!("read {}", transcript_file.display()))?;
    let fname = transcript_file.file_name().context("transcript path has no file name")?.to_string_lossy().into_owned();
    let imported = import::parse_transcript(&bytes, &fname)?;

    let (created_at, stamp) = now_stamps();
    let title = title
        .map(str::to_string)
        .unwrap_or_else(|| video.file_stem().map(|s| s.to_string_lossy().replace(['-', '_'], " ")).unwrap_or_else(|| "Imported video".into()));
    let id = new_id();
    let dir = bundle::claim_dir(out_dir, &stamp, &title, &id)?;
    let video_in = dir.join("source.mp4");
    let fill = || -> Result<()> {
        std::fs::create_dir_all(dir.join("imports"))?;
        let import_rel = format!("imports/{fname}");
        std::fs::copy(transcript_file, dir.join(&import_rel))?;

        let mut t = Transcript::empty("en");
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
        let (frames, screenshot_cadence) = pick_frames(&video_in, grid, vec![], cadence, &[], &t.words, probe.duration_ms);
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
                name: video.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                width_px: probe.width,
                height_px: probe.height,
                id: None,
                app: None,
                title: None,
            }),
            audio: Audio::default(),
            transcript: TranscriptRef { file: "transcript.json".into(), language: "en".into(), granularity: t.granularity },
            captions: None,
            imports: vec![Import { file: import_rel, format: imported.format.clone(), offset_ms: 0, matched_words: 0, confidence: Confidence::High }],
            pauses: vec![],
            annotations: vec![],
            frames,
            screenshot_cadence,
            contact_sheet: None,
            readme: "README.md".into(),
            extra: Default::default(),
        };
        render_and_write(&dir, &mut m, &t, &video_in)
    };
    if let Err(failed) = fill() {
        // The next try gets an id of its own and would never find this folder.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(failed);
    }
    std::fs::remove_file(&video_in)?;
    Ok(dir)
}
