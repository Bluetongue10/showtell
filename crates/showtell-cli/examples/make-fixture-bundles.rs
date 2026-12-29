//! Builds `fixtures/bundles/{walkthrough,meeting}.showtell` from the audio and word fixtures.
//! Usage: `cargo run -p showtell-cli --example make-fixture-bundles -- <fixtures dir>`. Needs ffmpeg.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context};
use showtell_core::bundle::write_bundle_files;
use showtell_core::keyframes::select_frames;
use showtell_core::segment::{build_segments, SEGMENT_GAP_MS};
use showtell_core::*;
use serde::Deserialize;

const W: u32 = 1280;
const H: u32 = 800;

#[derive(Deserialize)]
struct Raw {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

fn words(path: &Path, track: TrackId, speaker: &str, keep: impl Fn(&Raw) -> bool, shift: u64) -> anyhow::Result<Vec<Word>> {
    let raw: Vec<Raw> = serde_json::from_slice(&std::fs::read(path).with_context(|| path.display().to_string())?)?;
    Ok(raw
        .into_iter()
        .filter(|r| keep(r))
        .map(|r| Word { start_ms: r.start_ms + shift, end_ms: r.end_ms + shift, text: r.text, confidence: None, track, speaker: speaker.into() })
        .collect())
}

fn ffmpeg(args: &[&str]) -> anyhow::Result<()> {
    let st = Command::new("ffmpeg").args(["-nostdin", "-loglevel", "error", "-y"]).args(args).status().context("running ffmpeg")?;
    if !st.success() {
        bail!("ffmpeg {:?} failed", args);
    }
    Ok(())
}

fn stroke(id: &str, t_start: Ms, t_end: Ms, bbox: BBox) -> Stroke {
    Stroke { id: id.into(), t_start, t_end, t_cleared: None, color: Some("#FF3B30".into()), bbox }
}

fn on_device(id: TrackId, audio: &str) -> TranscriptTrack {
    TranscriptTrack {
        id,
        origin: Origin::OnDevice,
        audio: Some(audio.into()),
        engine: Some("transcribe.cpp 0.6.0".into()),
        model: Some("parakeet-tdt-0.6b-v3".into()),
        file: None,
        used_for: None,
    }
}

fn manifest(id: &str, title: &str, mode: Mode, duration_ms: Ms, tracks: Vec<AudioTrack>, annotations: Vec<Annotation>, frames: Vec<Frame>) -> Manifest {
    Manifest {
        schema: BUNDLE_SCHEMA.into(),
        id: id.into(),
        title: title.into(),
        created_at: "2026-12-16T11:31:00Z".into(),
        duration_ms,
        mode,
        recorder: Recorder { version: "0.1.0".into(), os: "Debian 13 (X11)".into(), capture: "ffmpeg-x11grab".into(), extra: Default::default() },
        video: Video { file: "video.mp4".into(), width: W, height: H, fps: 5, overlay: Overlay::Burned, subtitles: None, extra: Default::default() },
        source: Some(Source { kind: SourceKind::Display, name: ":12".into(), width_px: W, height_px: H, scale: None, id: None, app: None, title: None }),
        audio: Audio { tracks },
        transcript: TranscriptRef { file: "transcript.json".into(), language: "en".into(), granularity: Granularity::Word, error: None },
        captions: Some("captions.vtt".into()),
        imports: vec![],
        pauses: vec![],
        annotations,
        frames,
        screenshot_cadence: None,
        contact_sheet: Some("contact-sheet.png".into()),
        steps: vec![],
        steps_note: None,
        readme: "README.md".into(),
        extra: Default::default(),
    }
}

fn audio_track(id: TrackId, file: &str, device: &str) -> AudioTrack {
    AudioTrack { id, file: file.into(), device: device.into(), sample_rate: 16000, channels: 1, missing: None }
}

/// A flat page mock-up: header bar, search field, login button, error banner.
const PAGE: &str = "drawbox=x=0:y=0:w=1280:h=72:color=0x1f2937:t=fill,drawbox=x=820:y=18:w=360:h=36:color=white:t=fill,\
drawbox=x=1120:y=16:w=120:h=40:color=0x2563eb:t=fill,drawbox=x=160:y=600:w=960:h=48:color=0xfecaca:t=fill";

fn video(dir: &Path, audio_inputs: &[&Path], duration_ms: Ms) -> anyhow::Result<()> {
    let d = format!("{:.3}", duration_ms as f64 / 1000.0);
    let color = format!("color=c=0xF3F3EF:s={W}x{H}:r=5:d={d}");
    let mut args: Vec<String> = vec!["-f".into(), "lavfi".into(), "-i".into(), color];
    for a in audio_inputs {
        args.extend(["-i".into(), a.display().to_string()]);
    }
    let mix = if audio_inputs.len() > 1 { format!("[1:a][2:a]amix=inputs=2:duration=longest[a]") } else { "[1:a]anull[a]".into() };
    args.extend([
        "-filter_complex".into(),
        format!("[0:v]{PAGE}[v];{mix}"),
        "-map".into(),
        "[v]".into(),
        "-map".into(),
        "[a]".into(),
        "-c:v".into(),
        "libx264".into(),
        "-crf".into(),
        "35".into(),
        "-preset".into(),
        "veryfast".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "24k".into(),
        "-t".into(),
        d,
        "-movflags".into(),
        "+faststart".into(),
        dir.join("video.mp4").display().to_string(),
    ]);
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Frames at a quarter of the video size would break the coordinate promise, so they are
/// full size; flat colours keep them small.
fn frames(dir: &Path, m: &Manifest) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir.join("frames"))?;
    for f in &m.frames {
        let mut vf = String::from("null");
        for id in &f.annotations {
            if let Some(s) = m.annotations.iter().find(|a| a.id() == id).and_then(|a| a.stroke()) {
                let [x, y, w, h] = s.bbox;
                vf.push_str(&format!(",drawbox=x={x}:y={y}:w={w}:h={h}:color=0xFF3B30:t=4"));
            }
        }
        ffmpeg(&[
            "-ss",
            &format!("{:.3}", f.t as f64 / 1000.0),
            "-i",
            &dir.join("video.mp4").display().to_string(),
            "-frames:v",
            "1",
            "-vf",
            &vf,
            &dir.join(&f.file).display().to_string(),
        ])?;
    }
    let cols = m.frames.len().min(4);
    let rows = m.frames.len().div_ceil(cols);
    ffmpeg(&[
        "-start_number",
        "1",
        "-i",
        &dir.join("frames/f%02d.png").display().to_string(),
        "-vf",
        &format!("scale=320:-1,tile={cols}x{rows}:padding=4:color=white"),
        "-frames:v",
        "1",
        &dir.join("contact-sheet.png").display().to_string(),
    ])
}

fn fresh(dir: &Path) -> anyhow::Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir.join("audio"))?;
    Ok(())
}

fn walkthrough(fix: &Path) -> anyhow::Result<PathBuf> {
    let dir = fix.join("bundles/walkthrough.showtell");
    fresh(&dir)?;
    let duration_ms = 21_000;
    let words = words(&fix.join("transcripts/narration.ondevice.json"), TrackId::Mic, "you", |_| true, 0)?;
    let mut t = Transcript::empty("en");
    t.speakers.push(Speaker { id: "you".into(), label: "You".into(), source: SpeakerSource::Mic });
    t.tracks.push(on_device(TrackId::Mic, "audio/mic.wav"));
    t.segments = build_segments(&words, SEGMENT_GAP_MS);
    t.words = words;
    let annotations = vec![
        Annotation::Box { stroke: stroke("a1", 5200, 5900, [1112, 10, 136, 52]) },
        Annotation::Arrow { stroke: stroke("a2", 14200, 14700, [900, 60, 220, 200]), from: [900, 260], to: [1120, 60] },
        Annotation::Spotlight { stroke: Stroke { color: None, ..stroke("a3", 17600, 18300, [150, 590, 980, 68]) }, shape: SpotShape::Rect },
        Annotation::Ink {
            stroke: Stroke { color: Some("#FFCC00".into()), ..stroke("a4", 18800, 19700, [170, 650, 400, 14]) },
            style: InkStyle::Highlighter,
            width: 12,
            points: vec![[170, 657, 0], [370, 660, 400], [570, 658, 900]],
        },
        Annotation::Mark { id: "m1".into(), t: 9600, label: Some("login under search".into()), at: Some([1180, 36]) },
    ];
    let frames_ = select_frames(&annotations, &t.words, duration_ms, &[], 20, &keyframes::never_same);
    let tracks = vec![audio_track(TrackId::Mic, "audio/mic.wav", "mic")];
    let m = manifest("01JFBFIXTUREWALKTHROUGH000", "Login button misaligned on narrow windows", Mode::Walkthrough, duration_ms, tracks, annotations, frames_);
    let mic = fix.join("audio/narration.wav");
    ffmpeg(&["-i", &mic.display().to_string(), "-af", "apad", "-t", "21", "-c:a", "pcm_s16le", &dir.join("audio/mic.wav").display().to_string()])?;
    video(&dir, &[&mic], duration_ms)?;
    frames(&dir, &m)?;
    write_bundle_files(&dir, &m, &t)?;
    Ok(dir)
}

/// The first three call utterances on the system track, then one narration line on the mic.
fn meeting(fix: &Path) -> anyhow::Result<PathBuf> {
    let dir = fix.join("bundles/meeting.showtell");
    fresh(&dir)?;
    const CALL_END: u64 = 22_300;
    const MIC_SHIFT: u64 = 21_800;
    let duration_ms = 25_800;
    let mut words = words(&fix.join("transcripts/call-2spk.ondevice.json"), TrackId::System, "call", |r| r.end_ms <= CALL_END, 0)?;
    words.extend(super_words(fix, MIC_SHIFT)?);
    words.sort_by_key(|w| w.start_ms);
    let mut t = Transcript::empty("en");
    t.speakers.push(Speaker { id: "you".into(), label: "You".into(), source: SpeakerSource::Mic });
    t.speakers.push(Speaker { id: "call".into(), label: "Call".into(), source: SpeakerSource::System });
    t.tracks.push(on_device(TrackId::Mic, "audio/mic.wav"));
    t.tracks.push(on_device(TrackId::System, "audio/system.wav"));
    t.segments = build_segments(&words, SEGMENT_GAP_MS);
    t.words = words;
    let annotations = vec![
        Annotation::Box { stroke: stroke("a1", 18200, 18900, [1112, 10, 136, 52]) },
        Annotation::Arrow { stroke: stroke("a2", 19500, 19900, [700, 300, 420, 260]), from: [700, 560], to: [1120, 300] },
        Annotation::Mark { id: "m1".into(), t: 11_200, label: Some("which step fails".into()), at: None },
        Annotation::Mark { id: "m2".into(), t: 23_500, label: Some("narrow window".into()), at: Some([640, 400]) },
    ];
    let frames_ = select_frames(&annotations, &t.words, duration_ms, &[], 20, &keyframes::never_same);
    let tracks = vec![audio_track(TrackId::Mic, "audio/mic.wav", "mic"), audio_track(TrackId::System, "audio/system.wav", "speakers.monitor")];
    let m = manifest("01JFBFIXTUREMEETING0000000", "Checkout sync", Mode::Meeting, duration_ms, tracks, annotations, frames_);
    let d = format!("{:.3}", duration_ms as f64 / 1000.0);
    let mic = dir.join("audio/mic.wav");
    let sys = dir.join("audio/system.wav");
    ffmpeg(&[
        "-i",
        &fix.join("audio/narration.wav").display().to_string(),
        "-af",
        &format!("atrim=0:3.8,adelay={MIC_SHIFT}:all=1,apad"),
        "-t",
        &d,
        "-c:a",
        "pcm_s16le",
        &mic.display().to_string(),
    ])?;
    ffmpeg(&[
        "-i",
        &fix.join("audio/call-2spk.wav").display().to_string(),
        "-af",
        &format!("atrim=0:{:.3},apad", CALL_END as f64 / 1000.0),
        "-t",
        &d,
        "-c:a",
        "pcm_s16le",
        &sys.display().to_string(),
    ])?;
    video(&dir, &[&mic, &sys], duration_ms)?;
    frames(&dir, &m)?;
    write_bundle_files(&dir, &m, &t)?;
    Ok(dir)
}

/// The first narration sentence, shifted onto the mic after the call lines.
fn super_words(fix: &Path, shift: u64) -> anyhow::Result<Vec<Word>> {
    words(&fix.join("transcripts/narration.ondevice.json"), TrackId::Mic, "you", |r| r.end_ms <= 3800, shift)
}

fn main() -> anyhow::Result<()> {
    let fix = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "fixtures".into()));
    for dir in [walkthrough(&fix)?, meeting(&fix)?] {
        let r = showtell_core::validate::validate_bundle(&dir);
        if !r.errors.is_empty() {
            bail!("{} does not validate: {:#?}", dir.display(), r.errors);
        }
        println!("wrote {}", dir.display());
    }
    Ok(())
}
