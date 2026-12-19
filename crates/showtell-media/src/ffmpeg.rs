use crate::making;
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Probe {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub has_audio: bool,
}

/// The AAC encoder. On macOS, Apple's AudioToolbox encoder: Homebrew's ffmpeg
/// 9.1 native `aac` encoder spun at 100% CPU on a 16 kHz mono track in CI.
pub const AAC: &str = if cfg!(target_os = "macos") { "aac_at" } else { "aac" };

/// Goes before `-i` for the video of a bundle, which may come from someone else. Without it ffmpeg
/// looks at what a file holds and not at its name, so a playlist called `video.mp4` makes it read any
/// other media on the disk. An MP4 can refer to other files as well, which ffmpeg leaves alone by default.
pub const BUNDLE_VIDEO: [&str; 4] = ["-protocol_whitelist", "file", "-f", "mov"];

/// The same for a PNG of a bundle.
pub const BUNDLE_PNG: [&str; 4] = ["-protocol_whitelist", "file", "-f", "png_pipe"];

/// The same for a video the user imports, which may have come from anywhere and be in any of the
/// common formats that hold their own media.
pub const IMPORTED_VIDEO: [&str; 4] = ["-protocol_whitelist", "file", "-format_whitelist", "mov,matroska,avi,mpegts,mpeg,flv,ogg,asf,gif"];

pub fn run(args: &[&str]) -> Result<()> {
    output(args).map(drop)
}

/// What ffmpeg writes to stdout.
fn output(args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]).args(args);
    let out = making::output(cmd).context("ffmpeg not found on PATH")?;
    if !out.status.success() {
        bail!("ffmpeg {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

fn ffprobe_json(args: &[&str]) -> Result<serde_json::Value> {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error", "-of", "json"]).args(args);
    let out = making::output(cmd).context("ffprobe not found on PATH")?;
    if !out.status.success() {
        bail!("ffprobe {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

/// Looks at a video before it is imported.
pub fn probe(video: &Path) -> Result<Probe> {
    let entries = ["-show_entries", "stream=codec_type,width,height,avg_frame_rate:format=duration", &video.to_string_lossy()];
    let v = ffprobe_json(&[&IMPORTED_VIDEO[..], &entries].concat())?;
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let vs = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .with_context(|| format!("{} has no video stream", video.display()))?;
    let fps = vs["avg_frame_rate"]
        .as_str()
        .and_then(|r| {
            let (n, d) = r.split_once('/')?;
            let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
            (d > 0.0).then(|| (n / d).round() as u32)
        })
        .unwrap_or(30);
    let duration: f64 = v["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0);
    Ok(Probe {
        duration_ms: (duration * 1000.0).round() as u64,
        width: vs["width"].as_u64().unwrap_or(0) as u32,
        height: vs["height"].as_u64().unwrap_or(0) as u32,
        fps,
        has_audio: streams.iter().any(|s| s["codec_type"] == "audio"),
    })
}

/// First and last packet pts of one stream, in seconds, as stored in the file.
pub fn stream_span(file: &Path, stream: &str) -> Result<Option<(f64, f64)>> {
    let v = ffprobe_json(&["-select_streams", stream, "-show_entries", "packet=pts_time", &file.to_string_lossy()])?;
    let pts: Vec<f64> = v["packets"]
        .as_array()
        .map(|a| a.iter().filter_map(|p| p["pts_time"].as_str()?.parse().ok()).collect())
        .unwrap_or_default();
    let first = pts.iter().cloned().fold(f64::INFINITY, f64::min);
    let last = pts.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    Ok(first.is_finite().then_some((first, last)))
}

/// How much later than asked a picture may be. A drawing that is finished at a time is on the next
/// picture, which comes this soon in showtell's own recordings.
const NEXT_PICTURE_MS: u64 = 33;

/// Writes the picture on screen at a time in an MP4, which may be a bundle's.
pub fn extract_frame(video: &Path, t_ms: u64, out_png: &Path) -> Result<()> {
    extract_filtered(video, t_ms, "null", out_png)
}

/// `extract_frame`, with the picture put through an ffmpeg filter.
pub fn extract_filtered(video: &Path, t_ms: u64, filter: &str, out_png: &Path) -> Result<()> {
    // ffmpeg succeeds without writing a file when it finds no picture, and an old file must not pass
    // for a new one.
    let _ = std::fs::remove_file(out_png);
    take_picture(video, t_ms, filter, &["-update", "1", &out_png.to_string_lossy()])?;
    if !out_png.is_file() {
        bail!("{}", no_picture(video, t_ms));
    }
    Ok(())
}

/// The picture that `extract_frame` writes for a time, as [`probe_screen`] hands out pictures.
pub fn probe_frame(video: &Path, (cols, rows): (usize, usize), t_ms: u64) -> Result<Vec<u8>> {
    let picture = take_picture(video, t_ms, &to_cells((cols, rows)), &["-f", "rawvideo", "-"])?;
    if picture.len() != cols * rows {
        bail!("{}", no_picture(video, t_ms));
    }
    Ok(picture)
}

fn no_picture(video: &Path, t_ms: u64) -> String {
    format!("{} has no picture at {:.3} s", video.display(), t_ms as f64 / 1000.0)
}

fn to_cells((cols, rows): (usize, usize)) -> String {
    format!("scale={cols}:{rows}:flags=area,format=gray")
}

/// Sends the picture on screen at a time through `filter` to `out`.
fn take_picture(video: &Path, t_ms: u64, filter: &str, out: &[&str]) -> Result<Vec<u8>> {
    let t = format!("{:.3}", t_ms.saturating_add(NEXT_PICTURE_MS) as f64 / 1000.0);
    // `-ss` alone gives the first picture after the time. In a video that has one only when the
    // screen changed, that is a later screen. So this decodes from the key frame before the time,
    // which becomes 0, and `fps` takes the last picture shown by 0. Its own rate does not matter, but
    // a low one keeps it from repeating a picture that stays for an hour. `tpad` holds the last
    // picture of the video for times after it, up to ten hours of 30 fps.
    let filters = format!("tpad=stop_mode=clone:stop=1080000,fps=1/3600:round=up:start_time=0,{filter}");
    // Frames are extracted several at a time, and every decoder thread holds its own pictures.
    let input = ["-threads", "2", "-noaccurate_seek", "-ss", &t, "-i", &video.to_string_lossy()];
    output(&[&BUNDLE_VIDEO[..], &input, &["-vf", &filters, "-frames:v", "1"], out].concat())
}

/// Decode `video` once and hand `each` a greyscale picture of it, `size` cells wide and high, at
/// every multiple of `interval_ms`, row by row.
///
/// Frames that no other frame depends on are skipped, which takes less than half the CPU time
/// of a full decode and leaves a probe at most a few frames old. The deblocking filter stays
/// on: without it, the error after a fade grows to look like a changed screen.
pub fn probe_screen(video: &Path, size: (usize, usize), interval_ms: u64, mut each: impl FnMut(&[u8])) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-skip_frame", "noref", "-i"])
        .arg(video)
        // `round=up` makes the picture at t the last one shown by t, never a later one.
        .args(["-map", "0:v:0", "-vf"])
        .arg(format!("fps=1000/{interval_ms}:round=up:start_time=0,{}", to_cells(size)))
        .args(["-f", "rawvideo", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, _at_work) = making::start(cmd).context("ffmpeg not found on PATH")?;
    let mut stdout = child.stdout.take().context("ffmpeg has no stdout")?;
    let mut stderr = child.stderr.take().context("ffmpeg has no stderr")?;
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let mut picture = vec![0u8; size.0 * size.1];
    let read = loop {
        match stdout.read_exact(&mut picture) {
            Ok(()) => each(&picture),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if !status.success() {
        bail!("ffmpeg could not probe {}: {}", video.display(), errors.trim());
    }
    read.context("read probes from ffmpeg")
}

/// Build an ffmpeg timeline `enable` expression for a list of half-open `[start_ms, end_ms)`
/// intervals (`end_ms == None` runs to the end of the video).
pub fn enable_expr(ranges: &[(u64, Option<u64>)]) -> String {
    ranges
        .iter()
        .map(|&(start_ms, end_ms)| {
            let s = format!("{:.3}", start_ms as f64 / 1000.0);
            match end_ms {
                Some(e) => format!("gte(t,{s})*lt(t,{:.3})", e as f64 / 1000.0),
                None => format!("gte(t,{s})"),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Build the ffmpeg arguments to composite timed RGBA overlay PNGs onto `video_in`,
/// copy audio, and mux `vtt` as a mov_text subtitle track.
pub fn composite_args(video_in: &Path, vtt: &Path, layers: &[(PathBuf, String)], out_mp4: &Path) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-i".into(),
        video_in.to_string_lossy().into_owned(),
        "-i".into(),
        vtt.to_string_lossy().into_owned(),
    ];
    let mut chain = Vec::with_capacity(layers.len());
    let mut prev = "[0:v]".to_string();
    for (idx, (png, expr)) in layers.iter().enumerate() {
        args.extend(["-i".into(), png.to_string_lossy().into_owned()]);
        let inp = idx + 2;
        let next = if idx + 1 == layers.len() { "[vout]".to_string() } else { format!("[ov{idx}]") };
        chain.push(format!("{prev}[{inp}:v]overlay=eof_action=repeat:enable='{expr}'{next}"));
        prev = next;
    }
    args.extend([
        "-filter_complex".into(),
        chain.join(";"),
        "-map".into(),
        "[vout]".into(),
        "-map".into(),
        "0:a?".into(),
        "-map".into(),
        "1:0".into(),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-crf".into(),
        "23".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "copy".into(),
        "-c:s".into(),
        "mov_text".into(),
        "-metadata:s:s:0".into(),
        "language=eng".into(),
        "-movflags".into(),
        "+faststart".into(),
        out_mp4.to_string_lossy().into_owned(),
    ]);
    args
}

/// Composite timed RGBA overlay PNGs onto `video_in`, copy audio, and mux `vtt` as mov_text.
pub fn composite_and_mux_subtitles(video_in: &Path, vtt: &Path, layers: &[(PathBuf, String)], out_mp4: &Path) -> Result<()> {
    if layers.is_empty() {
        return mux_subtitles(video_in, vtt, out_mp4);
    }
    let args = composite_args(video_in, vtt, layers, out_mp4);
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run(&refs)
}

/// Copy every stream of `video_in` and add `vtt` as a mov_text subtitle track.
pub fn mux_subtitles(video_in: &Path, vtt: &Path, out_mp4: &Path) -> Result<()> {
    run(&[
        "-i",
        &video_in.to_string_lossy(),
        "-i",
        &vtt.to_string_lossy(),
        "-map",
        "0",
        "-map",
        "1:0",
        "-c",
        "copy",
        "-c:s",
        "mov_text",
        "-metadata:s:s:0",
        "language=eng",
        &out_mp4.to_string_lossy(),
    ])
}

/// 16 kHz mono s16le WAV with a plain 44-byte header.
pub fn to_wav16k(input: &Path, stream: &str, out_wav: &Path) -> Result<()> {
    run(&[
        "-i",
        &input.to_string_lossy(),
        "-map",
        stream,
        "-ac",
        "1",
        "-ar",
        "16000",
        "-c:a",
        "pcm_s16le",
        "-map_metadata",
        "-1",
        "-fflags",
        "+bitexact",
        &out_wav.to_string_lossy(),
    ])
}

pub fn read_wav16k(path: &Path) -> Result<Vec<f32>> {
    let b = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let data = find_data_chunk(&b).with_context(|| format!("{} is not a PCM WAV", path.display()))?;
    Ok(data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect())
}

fn find_data_chunk(b: &[u8]) -> Option<&[u8]> {
    if b.len() < 12 || &b[0..4] != b"RIFF" {
        return None;
    }
    let mut i = 12;
    while i + 8 <= b.len() {
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        if &b[i..i + 4] == b"data" {
            return Some(&b[i + 8..(i + 8 + len).min(b.len())]);
        }
        i += 8 + len + (len & 1);
    }
    None
}

/// RMS level of `pcm[from..to]` in dBFS.
pub fn rms_db(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return -120.0;
    }
    let ms = pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32;
    10.0 * ms.max(1e-12).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_expr_formats_half_open_and_open_ended_ranges() {
        assert_eq!(enable_expr(&[(6600, Some(7000)), (8500, None)]), "gte(t,6.600)*lt(t,7.000)+gte(t,8.500)");
        assert_eq!(enable_expr(&[(0, Some(1500))]), "gte(t,0.000)*lt(t,1.500)");
    }

    #[test]
    fn composite_args_chains_overlays_and_copies_audio() {
        let layers = vec![
            (PathBuf::from("/tmp/ov-000.png"), "gte(t,1.000)*lt(t,2.000)".into()),
            (PathBuf::from("/tmp/ov-001.png"), "gte(t,2.000)".into()),
        ];
        let args = composite_args(Path::new("/tmp/in.mp4"), Path::new("/tmp/c.vtt"), &layers, Path::new("/tmp/out.mp4"));
        let fc = args.windows(2).find(|w| w[0] == "-filter_complex").unwrap()[1].as_str();
        assert_eq!(
            fc,
            "[0:v][2:v]overlay=eof_action=repeat:enable='gte(t,1.000)*lt(t,2.000)'[ov0];\
[ov0][3:v]overlay=eof_action=repeat:enable='gte(t,2.000)'[vout]"
        );
        assert!(args.windows(2).any(|w| w[0] == "-c:a" && w[1] == "copy"));
        assert!(args.windows(2).any(|w| w[0] == "-c:s" && w[1] == "mov_text"));
    }
}
