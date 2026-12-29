//! Processing after stop: finalise the video, transcribe, merge and dedupe,
//! pick key frames, render frames and the contact sheet, then write captions,
//! README and, last, manifest.json.

use crate::ffmpeg::{self, rms_db};
use crate::making::Unfinished;
use crate::session::{to_annotations, RecordingSession, Timeline};
use crate::transcribe::{Engine, RawWord, ENGINE, UNDETERMINED};
use showtell_core::*;
use anyhow::Result;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    Done,
    Failed,
}

pub const STEPS: [&str; 6] = [
    "Finalise video",
    "Transcribe on-device",
    "Merge and dedupe",
    "Pick key frames",
    "Render frames and contact sheet",
    "Write captions, README and manifest",
];

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub name: String,
    pub status: StepStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub title: String,
    pub duration_ms: u64,
    pub steps: Vec<Step>,
    pub progress: f32,
    pub eta_s: Option<u32>,
}

impl Progress {
    pub fn new(title: &str) -> Self {
        Progress {
            title: title.into(),
            duration_ms: 0,
            steps: STEPS.iter().map(|s| Step { name: s.to_string(), status: StepStatus::Pending, detail: String::new() }).collect(),
            progress: 0.0,
            eta_s: None,
        }
    }
}

pub struct Failure {
    pub step: String,
    pub error: anyhow::Error,
}

pub use showtell_core::library::library_dir;

/// Where a recording's capture is kept until its bundle is made, and after, so it can be processed again.
pub fn work_dir(id: &str) -> PathBuf {
    library_dir().join(".work").join(id)
}

/// A segment that was stopped before its first picture came has no video, as when Resume is clicked
/// twice, and the process can die that early too. Such a segment is left out, and what happened in it
/// counts as in the pause around it.
pub fn measure_timeline(s: &RecordingSession) -> Result<Timeline> {
    let (mut spans, mut segments) = (vec![], vec![]);
    let mut off = 0u64;
    let mut video_short_ms = 0;
    for (i, seg) in s.segments.iter().enumerate() {
        let (v0, v1) = match ffmpeg::stream_span(&seg.files.video, "v:0") {
            Ok(Some(span)) => span,
            Err(e) if e.is::<std::io::Error>() => return Err(e),
            no_video => {
                let why = no_video.err().and_then(|e| format!("{e:#}").lines().last().map(|l| format!(" ({l})"))).unwrap_or_default();
                eprintln!("showtell: warning: {} has no video and is left out{why}", seg.files.video.display());
                continue;
            }
        };
        let to_wall = |t: f64| (t * 1e6) as u64 + seg.files.pts_epoch_us;
        let (v0, v1) = (to_wall(v0), to_wall(v1));
        let stop = match seg.stop_wall_us {
            Some(stop) => stop,
            None => {
                let sound = ["a:0", "a:1"].into_iter().filter_map(|a| ffmpeg::stream_span(&seg.files.video, a).ok()?);
                sound.map(|(_, end)| to_wall(end)).fold(v1, u64::max)
            }
        };
        let stop = stop.max(v0 + 1000);
        // A frame lasts a frame interval past its pts, so only count a real gap.
        let short = stop.saturating_sub(v1) / 1000;
        if short > 1000 {
            video_short_ms += short;
        }
        spans.push((v0, stop, off));
        segments.push(i);
        off += (stop - v0) / 1000;
    }
    anyhow::ensure!(!spans.is_empty(), "Nothing was recorded. The recording was stopped before the first picture of the screen came.");
    Ok(Timeline { spans, segments, video_short_ms })
}

/// Concatenate the segments, cutting the pauses, with every audio track
/// aligned to the first video frame of its segment.
fn finalise_video(s: &RecordingSession, tl: &Timeline, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out.join("audio"))?;
    let system = s.cfg.system.is_some();
    let n_audio = if system { 2 } else { 1 };
    let mut args: Vec<String> = vec![];
    let mut graph = String::new();
    let mut concat_in = String::new();
    let segments = tl.segments.iter().map(|&i| &s.segments[i]);
    for (i, (seg, &(v0, stop, _))) in segments.zip(&tl.spans).enumerate() {
        args.extend(["-i".into(), seg.files.video.to_string_lossy().into_owned()]);
        let d = (stop - v0) as f64 / 1e6;
        // Holding the last frame for the whole segment keeps the video as long
        // as the narration when the video ended early. `tpad` spaces its copies by
        // the frame rate it is given, and from ffmpeg 7.1 `setpts` passes on none,
        // so `fps` comes first.
        graph += &format!(
            "[{i}:v:0]setpts=PTS-STARTPTS,fps={fps},tpad=stop_mode=clone:stop_duration={hold:.3},trim=end={d:.3},setpts=PTS-STARTPTS[v{i}];",
            hold = d + 1.0,
            fps = s.cfg.fps
        );
        concat_in += &format!("[v{i}]");
        for a in 0..n_audio {
            let samples = ((stop - v0) * 48) / 1000;
            let norm = format!(
                "aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=mono,asetpts=N/SR/TB,apad,atrim=end_sample={samples},asetpts=PTS-STARTPTS[a{i}_{a}];"
            );
            match ffmpeg::stream_span(&seg.files.video, &format!("a:{a}"))? {
                None => graph += &format!("anullsrc=r=48000:cl=mono,{norm}"),
                Some((a0, _)) => {
                    let lead = (a0 * 1e6) as i64 + seg.files.pts_epoch_us as i64 - v0 as i64;
                    let shift = if lead >= 0 {
                        format!("adelay={}:all=1", lead / 1000)
                    } else {
                        format!("atrim=start={:.3},asetpts=PTS-STARTPTS", (-lead) as f64 / 1e6)
                    };
                    graph += &format!("[{i}:a:{a}]aresample=48000:async=1000,asetpts=PTS-STARTPTS,{shift},{norm}");
                }
            }
            concat_in += &format!("[a{i}_{a}]");
        }
    }
    let k = tl.spans.len();
    graph += &format!("{concat_in}concat=n={k}:v=1:a={n_audio}[v]");
    for a in 0..n_audio {
        graph += &format!("[t{a}]");
    }
    graph += ";";
    for a in 0..n_audio {
        graph += &format!("[t{a}]asplit=2[mix{a}][w{a}];[w{a}]aresample=16000,aformat=sample_fmts=s16:channel_layouts=mono[wav{a}];");
    }
    if system {
        graph += "[mix0][mix1]amix=inputs=2:normalize=0:duration=longest[aac]";
    } else {
        graph += "[mix0]anull[aac]";
    }
    let video = out.join("video.nosubs.mp4");
    let crf = if s.cfg.backend != crate::capture::Backend::X11 && !s.annotations.is_empty() { "18" } else { "23" };
    args.extend([
        "-filter_complex".into(), graph,
        "-map".into(), "[v]".into(), "-map".into(), "[aac]".into(),
        "-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into(), "-crf".into(), crf.into(),
        "-pix_fmt".into(), "yuv420p".into(), "-c:a".into(), ffmpeg::AAC.into(), "-b:a".into(), "128k".into(),
        "-movflags".into(), "+faststart".into(), video.to_string_lossy().into_owned(),
        "-map".into(), "[wav0]".into(), "-c:a".into(), "pcm_s16le".into(), "-map_metadata".into(), "-1".into(),
        "-fflags".into(), "+bitexact".into(), out.join("audio/mic.wav").to_string_lossy().into_owned(),
    ]);
    if system {
        args.extend([
            "-map".into(), "[wav1]".into(), "-c:a".into(), "pcm_s16le".into(), "-map_metadata".into(), "-1".into(),
            "-fflags".into(), "+bitexact".into(), out.join("audio/system.wav").to_string_lossy().into_owned(),
        ]);
    }
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    ffmpeg::run(&refs)
}

fn norm(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Words of one track grouped into segments at pauses and sentence ends.
fn segment_words(words: &[RawWord]) -> Vec<Vec<RawWord>> {
    let mut out: Vec<Vec<RawWord>> = vec![];
    for w in words {
        let start_new = match out.last() {
            None => true,
            Some(cur) => {
                let last = cur.last().unwrap();
                w.start_ms.saturating_sub(last.end_ms) > 800
                    || cur.len() >= 30
                    || (last.text.ends_with(['.', '?', '!']) && cur.len() >= 4)
            }
        };
        if start_new {
            out.push(vec![]);
        }
        out.last_mut().unwrap().push(w.clone());
    }
    out
}

pub struct TrackWords {
    pub track: TrackId,
    pub speaker: &'static str,
    pub words: Vec<RawWord>,
    pub pcm: Vec<f32>,
    /// What the model detected in this track, when it detects.
    pub language: Option<String>,
}

/// The language of the recording: what the model detected in the track with the most words, or
/// `fallback` when it detected none.
fn spoken_language(tracks: &[TrackWords], fallback: &str) -> String {
    let fullest = tracks.iter().filter(|t| t.language.is_some()).max_by_key(|t| t.words.len());
    fullest.and_then(|t| t.language.clone()).unwrap_or_else(|| fallback.to_owned())
}

/// Merge tracks by time. Drop a mic segment that is mostly an echo of an
/// overlapping system segment (≥70% shared words, mic ≥10 dB quieter). The transcript's language is
/// the one the model detected, or `fallback_language` when it detected none.
pub fn merge_and_dedupe(tracks: Vec<TrackWords>, fallback_language: &str) -> (Transcript, usize) {
    let language = spoken_language(&tracks, fallback_language);
    let mut segs: Vec<(TrackId, &'static str, Vec<RawWord>)> = vec![];
    for t in &tracks {
        for s in segment_words(&t.words) {
            segs.push((t.track, t.speaker, s));
        }
    }
    let level = |track: TrackId, a: u64, b: u64| {
        tracks
            .iter()
            .find(|t| t.track == track)
            .map(|t| {
                let (a, b) = ((a * 16) as usize, (b * 16) as usize);
                rms_db(&t.pcm[a.min(t.pcm.len())..b.min(t.pcm.len())])
            })
            .unwrap_or(-120.0)
    };
    let mut dropped = 0;
    let keep: Vec<bool> = segs
        .iter()
        .map(|(track, _, ws)| {
            if *track != TrackId::Mic {
                return true;
            }
            let (a, b) = (ws[0].start_ms, ws.last().unwrap().end_ms);
            let sys_words: Vec<String> = segs
                .iter()
                .filter(|(t, _, o)| *t == TrackId::System && o[0].start_ms < b + 500 && o.last().unwrap().end_ms + 500 > a)
                .flat_map(|(_, _, o)| o.iter().map(|w| norm(&w.text)))
                .collect();
            if sys_words.is_empty() {
                return true;
            }
            let shared = ws.iter().filter(|w| sys_words.contains(&norm(&w.text))).count();
            let echo = shared as f32 / ws.len() as f32 >= 0.7 && level(TrackId::Mic, a, b) <= level(TrackId::System, a, b) - 10.0;
            if echo {
                dropped += 1;
            }
            !echo
        })
        .collect();
    let mut kept: Vec<_> = segs.into_iter().zip(keep).filter(|(_, k)| *k).map(|(s, _)| s).collect();
    kept.sort_by_key(|(_, _, ws)| ws[0].start_ms);

    let mut t = Transcript::empty(&language);
    for (track, speaker, ws) in kept {
        let first = t.words.len() as u32;
        for w in &ws {
            t.words.push(Word {
                start_ms: w.start_ms,
                end_ms: w.end_ms.max(w.start_ms),
                text: w.text.clone(),
                confidence: w.confidence,
                track,
                speaker: speaker.into(),
            });
        }
        t.segments.push(Segment {
            start_ms: ws[0].start_ms,
            end_ms: ws.last().unwrap().end_ms,
            track,
            speaker: speaker.into(),
            text: ws.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
            words: Some([first, t.words.len() as u32 - 1]),
        });
    }
    (t, dropped)
}

/// Run `f` on every item, four at a time. Each call here starts its own ffmpeg.
/// The results are in no particular order.
fn in_parallel<T: Send, R: Send>(items: impl Iterator<Item = T> + Send, f: impl Fn(T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let items = Mutex::new(items);
    let work = || {
        let mut done = vec![];
        loop {
            let Some(item) = items.lock().unwrap().next() else { return Ok(done) };
            done.push(f(item)?);
        }
    };
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        let done: Result<Vec<_>> = workers.into_iter().map(|w| w.join().expect("a worker panicked")).collect();
        Ok(done?.into_iter().flatten().collect())
    })
}

fn contact_sheet(bundle: &Path, frames: &[Frame], out_png: &Path) -> Result<()> {
    if frames.is_empty() {
        return Ok(());
    }
    let tmp = bundle.join(".sheet");
    std::fs::create_dir(&tmp)?;
    let made = tile_frames(bundle, frames, &tmp, out_png);
    let _ = std::fs::remove_dir_all(&tmp);
    made
}

fn tile_frames(bundle: &Path, frames: &[Frame], tmp: &Path, out_png: &Path) -> Result<()> {
    let font = ["/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf", "/System/Library/Fonts/Menlo.ttc"]
        .into_iter()
        .find(|f| Path::new(f).exists());
    in_parallel(frames.iter().enumerate(), |(i, f)| {
        let label = format!("{}  {}  {}", f.id, fmt_mss(f.t), f.reason.label());
        let label_file = tmp.join(format!("t{:02}.txt", i + 1));
        std::fs::write(&label_file, &label)?;
        let draw = match font {
            Some(font) => format!(",drawbox=x=0:y=ih-34:w=iw:h=34:color=0x0E1012@0.85:t=fill,drawtext=fontfile={font}:textfile={}:fontcolor=0x52EEBF:fontsize=18:x=12:y=h-26", label_file.display()),
            None => String::new(),
        };
        let src = bundle.join(&f.file).to_string_lossy().into_owned();
        let dst = tmp.join(format!("t{:02}.png", i + 1)).to_string_lossy().into_owned();
        let labelled = ffmpeg::run(&["-i", &src, "-vf", &format!("scale=480:-2{draw}"), &dst]);
        // Some ffmpeg builds (Homebrew's among them, at times) ship without drawtext.
        if labelled.is_err() && !draw.is_empty() {
            ffmpeg::run(&["-i", &src, "-vf", "scale=480:-2", &dst])?;
        } else {
            labelled?;
        }
        Ok(())
    })?;
    let cols = frames.len().min(4);
    let rows = frames.len().div_ceil(cols);
    ffmpeg::run(&[
        "-framerate", "1", "-start_number", "1", "-i", &tmp.join("t%02d.png").to_string_lossy(),
        "-vf", &format!("tile={cols}x{rows}:padding=6:margin=6:color=0xF3F3EF"),
        "-frames:v", "1", "-update", "1", &out_png.to_string_lossy(),
    ])
}

pub fn fmt_mss(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(target_os = "macos")]
pub fn os_name() -> String {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .map(|o| format!("macOS {}", String::from_utf8_lossy(&o.stdout).trim()))
        .unwrap_or_else(|| "macOS".into())
}

#[cfg(not(target_os = "macos"))]
pub fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())))
        .map(|n| format!("{n}, X11"))
        .unwrap_or_else(|| "Linux X11".into())
}

/// For each frame with drawings or a mark, the request's close-up cut from the frame and the screen
/// from before its first stroke. A picture that cannot be made is left out, which is not worth losing
/// the recording for.
fn render_requests(dir: &Path, m: &mut Manifest, video_in: &Path) -> Result<()> {
    let (video, annotations) = (&m.video, &m.annotations);
    in_parallel(m.frames.iter_mut().filter(|f| !f.annotations.is_empty()), |f| {
        let group: Vec<&Annotation> = f.annotations.iter().filter_map(|id| annotations.iter().find(|a| a.id() == id)).collect();
        let name = &f.annotations[0];
        if let Some(area @ [x, y, w, h]) = crop::crop_union(&group, video) {
            let file = format!("frames/{name}.crop.png");
            // The picture is converted first, because cropping a yuv420p one moves an odd edge by a pixel.
            let filter = format!("format=rgb24,crop={w}:{h}:{x}:{y}");
            let from = dir.join(&f.file).to_string_lossy().into_owned();
            let cut = ffmpeg::run(&[&ffmpeg::BUNDLE_PNG[..], &["-i", &from, "-frames:v", "1", "-vf", &filter, "-update", "1", &dir.join(&file).to_string_lossy()]].concat());
            match cut {
                Ok(()) => (f.crop, f.crop_file) = (Some(area), Some(file)),
                Err(e) => eprintln!("showtell: warning: no close-up of {name}: {e:#}"),
            }
        }
        if let Some(t) = keyframes::before_time(&group) {
            let file = format!("frames/{name}.before.png");
            match ffmpeg::extract_frame(video_in, t, &dir.join(&file)) {
                Ok(()) => f.before_file = Some(file),
                Err(e) => eprintln!("showtell: warning: no picture from before {name}: {e:#}"),
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Render frames and the contact sheet, in place of any that the folder has.
fn render_pictures(dir: &Path, m: &mut Manifest, video_in: &Path) -> Result<()> {
    bundle::discard_pictures(dir, &m.id)?;
    std::fs::create_dir(dir.join("frames"))?;
    let draw_ink = m.video.overlay != Overlay::Burned && m.mode != Mode::Import;
    in_parallel(m.frames.iter_mut(), |f| {
        if !draw_ink {
            return ffmpeg::extract_frame(video_in, f.t, &dir.join(&f.file));
        }
        let clean = f.file.replace(".png", ".clean.png");
        ffmpeg::extract_frame(video_in, f.t, &dir.join(&clean))?;
        ink::render_frame(&dir.join(&clean), &dir.join(&f.file), &m.annotations, f.t)?;
        f.clean_file = Some(clean);
        Ok(())
    })?;
    render_requests(dir, m, video_in)?;
    contact_sheet(dir, &m.frames, &dir.join("contact-sheet.png"))?;
    m.contact_sheet = (!m.frames.is_empty()).then(|| "contact-sheet.png".into());
    Ok(())
}

/// Render frames and the contact sheet, then write captions, mux them into
/// video.mp4, and write README and manifest.json last.
pub fn render_and_write(dir: &Path, m: &mut Manifest, t: &Transcript, video_in: &Path) -> Result<()> {
    render_pictures(dir, m, video_in)?;
    write_captioned(dir, m, t, video_in)
}

pub fn write_captioned(dir: &Path, m: &mut Manifest, t: &Transcript, video_in: &Path) -> Result<()> {
    let vtt = dir.join("captions.vtt");
    std::fs::write(&vtt, captions::render_vtt(t))?;
    let out = dir.join("video.mp4.tmp.mp4");
    ffmpeg::mux_subtitles(video_in, &vtt, &out)?;
    std::fs::rename(&out, dir.join("video.mp4"))?;
    m.captions = Some("captions.vtt".into());
    m.video.subtitles = Some("mov_text".into());
    bundle::write_bundle_files(dir, m, t)
}

fn write_composited_captioned(dir: &Path, m: &mut Manifest, t: &Transcript, video_in: &Path, spans: &[ink::OverlaySpan]) -> Result<()> {
    let ov_dir = dir.join(".overlays");
    std::fs::create_dir_all(&ov_dir)?;
    // Group spans that show the exact same annotations so each unique overlay
    // PNG is rendered and decoded only once.
    let mut grouped: Vec<(Vec<usize>, Vec<(Ms, Option<Ms>)>)> = vec![];
    for span in spans {
        if let Some((_, ranges)) = grouped.iter_mut().find(|(anns, _)| *anns == span.annotations) {
            ranges.push((span.start_ms, span.end_ms));
        } else {
            grouped.push((span.annotations.clone(), vec![(span.start_ms, span.end_ms)]));
        }
    }
    let mut layers: Vec<(PathBuf, String)> = Vec::with_capacity(grouped.len());
    let build = (|| -> Result<()> {
        for (i, (indices, ranges)) in grouped.iter().enumerate() {
            let png = ov_dir.join(format!("ov-{i:03}.png"));
            ink::render_overlay(m.video.width, m.video.height, &m.annotations, indices, &png)?;
            layers.push((png, ffmpeg::enable_expr(ranges)));
        }
        let vtt = dir.join("captions.vtt");
        std::fs::write(&vtt, captions::render_vtt(t))?;
        let out = dir.join("video.mp4.tmp.mp4");
        ffmpeg::composite_and_mux_subtitles(video_in, &vtt, &layers, &out)?;
        std::fs::rename(&out, dir.join("video.mp4"))?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&ov_dir);
    build?;
    m.video.overlay = Overlay::Composited;
    m.captions = Some("captions.vtt".into());
    m.video.subtitles = Some("mov_text".into());
    bundle::write_bundle_files(dir, m, t)
}

/// How long before and after a look at one of showtell's windows it may have been on screen. It
/// covers the time between two looks and a desktop's fade.
const OWN_WINDOW_SLACK_MS: u64 = 1000;

/// Where showtell's own windows hide the user's screen in the video.
pub fn own_window_covers(s: &RecordingSession, tl: &Timeline, grid: scenes::Grid) -> Vec<scenes::Cover> {
    let covers = s.own_windows.iter().map(|w| {
        let span = (tl.to_ms(w.from_us).saturating_sub(OWN_WINDOW_SLACK_MS), tl.to_ms(w.to_us) + OWN_WINDOW_SLACK_MS);
        grid.cover(w.area, s.cfg.logical_bounds(), span)
    });
    covers.collect()
}

/// Look through the finished video for scene changes and pick the key frames. When ffmpeg cannot look
/// through it, the bundle is made without scene changes and has no cadence, which is not worth losing
/// the recording for.
pub fn pick_frames(
    video: &Path,
    grid: scenes::Grid,
    covers: Vec<scenes::Cover>,
    cadence: Cadence,
    annotations: &[Annotation],
    words: &[Word],
    duration_ms: u64,
) -> (Vec<Frame>, Option<ScreenshotCadence>) {
    pick(video, grid, covers, cadence, annotations, words, duration_ms, false)
}

/// [`pick_frames`], keeping one frame for the start, the end and a mark when the video shows the same
/// screen at each. This is what a bundle is made with. The frame says what else it was kept for.
pub fn pick_frames_deduped(
    video: &Path,
    grid: scenes::Grid,
    covers: Vec<scenes::Cover>,
    cadence: Cadence,
    annotations: &[Annotation],
    words: &[Word],
    duration_ms: u64,
) -> (Vec<Frame>, Option<ScreenshotCadence>) {
    pick(video, grid, covers, cadence, annotations, words, duration_ms, true)
}

#[allow(clippy::too_many_arguments)]
fn pick(
    video: &Path,
    grid: scenes::Grid,
    covers: Vec<scenes::Cover>,
    cadence: Cadence,
    annotations: &[Annotation],
    words: &[Word],
    duration_ms: u64,
    dedupe: bool,
) -> (Vec<Frame>, Option<ScreenshotCadence>) {
    let interval_ms = cadence.interval_ms();
    let size = (grid.cols, grid.rows);
    let look = || {
        let fixed = keyframes::fixed_times(annotations, duration_ms);
        let pictured = in_parallel(fixed.into_iter(), |t| Ok((t, ffmpeg::probe_frame(video, size, t)?)))?;
        // The probes are kept only to compare them, which is all a merge needs.
        let shown: std::collections::HashMap<Ms, Vec<u8>> = if dedupe { pictured.iter().cloned().collect() } else { Default::default() };
        let mut scenes = scenes::SceneDetector::new(grid, interval_ms, pictured, covers);
        ffmpeg::probe_screen(video, size, interval_ms, |probe| scenes.push(probe))?;
        anyhow::Ok((scenes.finish(), shown))
    };
    let (changes, shown, used) = match look() {
        Ok((changes, shown)) => {
            let used = ScreenshotCadence { name: cadence.name(), interval_ms, changes_found: changes.len() as u32 };
            (changes, shown, Some(used))
        }
        Err(e) => {
            eprintln!("showtell: warning: no key frames for scene changes, because the video could not be looked through: {e:#}");
            (vec![], Default::default(), None)
        }
    };
    let same = |a: Ms, b: Ms| dedupe && matches!((shown.get(&a), shown.get(&b)), (Some(x), Some(y)) if scenes::same_screen(x, y));
    (keyframes::select_frames(annotations, words, duration_ms, &changes, cadence.max_frames(), &same), used)
}

/// Why the mic is silence in the bundle, with where when that is not all of it, and whether any of it was recorded.
fn mic_gaps(s: &RecordingSession, tl: &Timeline) -> (Option<String>, bool) {
    let silent: Vec<(&str, Ms, Ms)> = tl
        .segments
        .iter()
        .zip(&tl.spans)
        .filter_map(|(&i, &(v0, stop, off))| Some((s.segments[i].files.mic_missing.as_deref()?, off, off + (stop - v0) / 1000)))
        .collect();
    let heard = silent.len() < tl.segments.len();
    let Some(&(why, ..)) = silent.first() else { return (None, heard) };
    if !heard {
        return (Some(why.to_owned()), heard);
    }
    let when: Vec<String> = silent.iter().map(|&(_, from, to)| format!("from {} to {}", fmt_mss(from), fmt_mss(to))).collect();
    (Some(format!("{why}, {}", when.join(" and "))), heard)
}

/// Make the bundle of a kept capture in `library`. Doing it again replaces that bundle. When transcription fails, the
/// bundle has no words and says why, and doing it again fills them in.
pub fn process(
    engine: &dyn Fn() -> Result<Engine>,
    s: &RecordingSession,
    library: &Path,
    mut report: impl FnMut(&Progress),
) -> std::result::Result<PathBuf, Failure> {
    let mut p = Progress::new(&s.title);
    let began = std::time::Instant::now();
    macro_rules! step {
        ($i:expr, $body:expr) => {{
            p.steps[$i].status = StepStatus::Running;
            p.progress = $i as f32 / STEPS.len() as f32;
            report(&p);
            let r: Result<_> = $body;
            match r {
                Ok(v) => {
                    p.steps[$i].status = StepStatus::Done;
                    v
                }
                Err(error) => {
                    p.steps[$i].status = StepStatus::Failed;
                    p.steps[$i].detail = format!("{error:#}");
                    report(&p);
                    return Err(Failure { step: STEPS[$i].into(), error });
                }
            }
        }};
    }
    let (tl, dir, _unfinished) = step!(0, (|| {
        let tl = measure_timeline(s)?;
        let dir = bundle::claim_dir(library, &s.local_stamp, &s.title, &s.id)?;
        let unfinished = Unfinished::new(&dir)?;
        finalise_video(s, &tl, &dir)?;
        Ok((tl, dir, unfinished))
    })());
    p.duration_ms = tl.duration_ms();
    let size = std::fs::metadata(dir.join("video.nosubs.mp4")).map(|m| m.len()).unwrap_or(0);
    p.steps[0].detail = format!("video.mp4 · {} MB", size / 1_000_000);
    let left_out = s.segments.len() - tl.segments.len();
    if left_out > 0 {
        p.steps[0].detail += &format!(" · {left_out} part{} without video left out", if left_out == 1 { "" } else { "s" });
    }
    if tl.video_short_ms > 0 {
        let short = format!("{:.1} s", tl.video_short_ms as f64 / 1000.0);
        eprintln!("showtell: warning: the video ended {short} before the recording stopped; its last frame is held for the rest");
        p.steps[0].detail += &format!(" · video ended {short} early, last frame held");
    }

    let (mic_missing, mic_heard) = mic_gaps(s, &tl);
    let mut inputs = vec![];
    if mic_heard {
        inputs.push((TrackId::Mic, "you", dir.join("audio/mic.wav")));
    }
    if s.cfg.system.is_some() {
        inputs.push((TrackId::System, "call", dir.join("audio/system.wav")));
    }
    p.steps[1].status = StepStatus::Running;
    p.progress = 1.0 / STEPS.len() as f32;
    report(&p);
    let heard = (|| -> Result<_> {
        if inputs.is_empty() {
            return Ok((vec![], None, UNDETERMINED));
        }
        let engine = engine()?;
        let mut tracks = vec![];
        let n = inputs.len() as f32;
        for (i, (track, speaker, wav)) in inputs.iter().enumerate() {
            let pcm = ffmpeg::read_wav16k(wav)?;
            let mut session = engine.session()?;
            let words = session.transcribe(&pcm, |f| {
                p.steps[1].detail = format!("{}%", (((i as f32 + f) / n) * 100.0) as u32);
                p.progress = (1.0 + (i as f32 + f) / n) / STEPS.len() as f32;
                let el = began.elapsed().as_secs_f32();
                p.eta_s = Some((el / p.progress.max(0.05) - el).max(0.0) as u32);
                report(&p);
            })?;
            tracks.push(TrackWords { track: *track, speaker, words, pcm, language: session.language() });
        }
        Ok((tracks, Some(engine.model_id().to_string()), engine.fallback_language()))
    })();
    // Without words the drawings and frames still reach the agent, so a failure here does not stop the bundle.
    let (tracks, model_id, fallback_language, transcript_error) = match heard {
        Ok((tracks, model_id, language)) => {
            p.steps[1].status = StepStatus::Done;
            p.steps[1].detail = format!("{} s audio", tl.duration_ms() / 1000);
            (tracks, model_id, language, None)
        }
        Err(e) => {
            eprintln!("showtell: warning: the bundle has no transcript: {e:#}");
            p.steps[1].status = StepStatus::Failed;
            p.steps[1].detail = format!("{e:#}");
            report(&p);
            (vec![], None, UNDETERMINED, Some(format!("{e:#}")))
        }
    };

    let (mut transcript, dropped) = step!(2, Ok(merge_and_dedupe(tracks, fallback_language)));
    p.steps[2].detail = format!("{} words · {} echoes dropped", transcript.words.len(), dropped);
    let engine_used = model_id.as_ref().map(|_| ENGINE.to_string());
    if mic_heard {
        transcript.speakers.push(Speaker { id: "you".into(), label: "You".into(), source: SpeakerSource::Mic });
        transcript.tracks.push(TranscriptTrack {
            id: TrackId::Mic, origin: Origin::OnDevice, audio: Some("audio/mic.wav".into()),
            engine: engine_used.clone(), model: model_id.clone(), file: None, used_for: None,
        });
    }
    if s.cfg.system.is_some() {
        transcript.speakers.push(Speaker { id: "call".into(), label: "Call".into(), source: SpeakerSource::System });
        transcript.tracks.push(TranscriptTrack {
            id: TrackId::System, origin: Origin::OnDevice, audio: Some("audio/system.wav".into()),
            engine: engine_used.clone(), model: model_id.clone(), file: None, used_for: None,
        });
    }

    let video_in = dir.join("video.nosubs.mp4");
    let (annotations, (frames, screenshot_cadence)) = step!(3, (|| {
        let annotations = to_annotations(&s.annotations, &tl)?;
        let [_, _, w, h] = s.cfg.logical_bounds();
        let grid = scenes::Grid::for_screen(w.max(0) as u32, h.max(0) as u32);
        let picked = pick_frames_deduped(&video_in, grid, own_window_covers(s, &tl, grid), s.screenshot_cadence, &annotations, &transcript.words, tl.duration_ms());
        Ok((annotations, picked))
    })());
    let found = match &screenshot_cadence {
        Some(c) => format!("{} scene changes found", c.changes_found),
        None => "could not look for scene changes".into(),
    };
    p.steps[3].detail = format!("{} frames · {found}", frames.len());

    let (steps, steps_note) = crate::steps::for_bundle(&s.work_dir, &tl, &s.cfg);
    let mut audio_tracks = vec![AudioTrack {
        id: TrackId::Mic, file: "audio/mic.wav".into(), device: s.cfg.mic_label.clone(), sample_rate: 16000, channels: 1, missing: mic_missing,
    }];
    if let Some(sys) = &s.cfg.system {
        audio_tracks.push(AudioTrack { id: TrackId::System, file: "audio/system.wav".into(), device: sys.clone(), sample_rate: 16000, channels: 1, missing: None });
    }
    let mut m = Manifest {
        schema: BUNDLE_SCHEMA.into(),
        id: s.id.clone(),
        title: s.title.clone(),
        created_at: s.created_at.clone(),
        duration_ms: tl.duration_ms(),
        mode: s.mode,
        recorder: Recorder { version: env!("CARGO_PKG_VERSION").into(), os: os_name(), capture: s.cfg.backend.label().into(), extra: Default::default() },
        video: Video { file: "video.mp4".into(), width: s.cfg.width, height: s.cfg.height, fps: s.cfg.fps, overlay: s.cfg.backend.overlay(), subtitles: None, extra: Default::default() },
        source: Some(s.cfg.manifest_source()),
        audio: Audio { tracks: audio_tracks },
        transcript: TranscriptRef { file: "transcript.json".into(), language: transcript.language.clone(), granularity: Granularity::Word, error: transcript_error },
        captions: None,
        imports: vec![],
        pauses: tl.pauses(),
        annotations,
        frames,
        screenshot_cadence,
        contact_sheet: None,
        steps,
        steps_note,
        readme: "README.md".into(),
        extra: Default::default(),
    };
    step!(4, render_pictures(&dir, &mut m, &video_in));
    step!(5, (|| {
        let spans = if s.cfg.backend != crate::capture::Backend::X11 {
            ink::overlay_spans(&m.annotations, m.duration_ms)
        } else {
            vec![]
        };
        if spans.is_empty() {
            write_captioned(&dir, &mut m, &transcript, &video_in)?;
        } else {
            write_composited_captioned(&dir, &mut m, &transcript, &video_in, &spans)?;
        }
        std::fs::remove_file(&video_in)?;
        Ok(())
    })());
    p.progress = 1.0;
    p.eta_s = Some(0);
    report(&p);
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(track: TrackId, words: usize, language: Option<&str>) -> TrackWords {
        let word = |i: usize| RawWord { start_ms: i as u64 * 300, end_ms: i as u64 * 300 + 200, text: format!("w{i}"), confidence: None };
        TrackWords { track, speaker: "you", words: (0..words).map(word).collect(), pcm: vec![], language: language.map(str::to_owned) }
    }

    #[test]
    fn the_transcript_is_in_the_language_the_model_heard_or_else_the_configured_one() {
        let language = |tracks: Vec<TrackWords>, fallback| merge_and_dedupe(tracks, fallback).0.language;
        assert_eq!(language(vec![track(TrackId::Mic, 5, Some("de"))], "en"), "de");
        assert_eq!(language(vec![track(TrackId::Mic, 5, None)], "en"), "en", "an English-only model detects nothing");
        assert_eq!(language(vec![track(TrackId::Mic, 5, None)], "und"), "und");
        let call = [track(TrackId::Mic, 2, Some("en")), track(TrackId::System, 9, Some("fr"))];
        assert_eq!(language(call.into(), "und"), "fr", "the track with the most words decides");
        let silent_mic = [track(TrackId::Mic, 9, None), track(TrackId::System, 3, Some("es"))];
        assert_eq!(language(silent_mic.into(), "und"), "es", "a track that detects nothing does not outvote one that does");
    }
}
