//! Stills for the setup screen's live preview. X11 records a display or a
//! window as an area of the screen, so a still of a source is a still of its
//! area, scaled down and encoded as JPEG.

use anyhow::{ensure, Context, Result};
use std::process::{Command, Stdio};

/// One JPEG still of a screen area.
pub struct Still {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Wall-clock milliseconds when the grab started.
    pub taken_ms: u64,
}

/// The ffmpeg arguments for one still of `area`, `[x, y, width, height]` in
/// X11 pixels on X display `display`, scaled to at most `max_edge` pixels on
/// its long edge and written as JPEG to stdout. Also returns the still's size.
pub fn x11_still_args(display: &str, area: [i32; 4], max_edge: u32) -> Result<(Vec<String>, (u32, u32))> {
    let [x, y, w, h] = area;
    ensure!(w > 0 && h > 0, "the area {w}x{h} is empty");
    let (sw, sh) = crate::capture::video_size(w as u32, h as u32, max_edge.max(2));
    let args = [
        "-hide_banner", "-loglevel", "error", "-f", "x11grab", "-draw_mouse", "1",
        "-video_size", &format!("{w}x{h}"), "-i", &format!("{display}+{},{}", x.max(0), y.max(0)),
        "-frames:v", "1", "-vf", &format!("scale={sw}:{sh}:flags=bilinear"),
        "-f", "image2pipe", "-c:v", "mjpeg", "-q:v", "5", "-",
    ]
    .map(String::from)
    .to_vec();
    Ok((args, (sw, sh)))
}

/// Grabs one still of `area` on the X display in `DISPLAY`.
pub fn grab_x11(area: [i32; 4], max_edge: u32) -> Result<Still> {
    let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
    let (args, (width, height)) = x11_still_args(&display, area, max_edge)?;
    let taken_ms = crate::capture::wall_us() / 1000;
    let out = Command::new("ffmpeg").args(&args).stdin(Stdio::null()).output().context("ffmpeg not found on PATH")?;
    ensure!(
        out.status.success() && !out.stdout.is_empty(),
        "ffmpeg x11grab: {}",
        String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("no image").trim()
    );
    Ok(Still { jpeg: out.stdout, width, height, taken_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arg<'a>(args: &'a [String], flag: &str) -> &'a str {
        let i = args.iter().position(|a| a == flag).unwrap_or_else(|| panic!("no {flag} in {args:?}"));
        &args[i + 1]
    }

    #[test]
    fn a_4k_display_is_grabbed_whole_and_scaled_to_the_long_edge() {
        let (args, size) = x11_still_args(":1", [0, 0, 3840, 2160], 960).unwrap();
        assert_eq!(size, (960, 540));
        assert_eq!(arg(&args, "-video_size"), "3840x2160");
        assert_eq!(arg(&args, "-i"), ":1+0,0");
        assert_eq!(arg(&args, "-frames:v"), "1");
        assert_eq!(arg(&args, "-vf"), "scale=960:540:flags=bilinear");
        assert_eq!(arg(&args, "-c:v"), "mjpeg");
        assert_eq!(args.last().map(String::as_str), Some("-"));
    }

    #[test]
    fn a_window_area_keeps_its_offset_and_portrait_shape_and_is_never_upscaled() {
        let (args, size) = x11_still_args(":0", [1920, 40, 1080, 1920], 240).unwrap();
        assert_eq!(arg(&args, "-i"), ":0+1920,40");
        assert_eq!(size, (134, 240));
        let (_, small) = x11_still_args(":0", [10, 10, 300, 200], 960).unwrap();
        assert_eq!(small, (300, 200));
    }

    #[test]
    fn an_empty_area_is_refused() {
        assert!(x11_still_args(":0", [0, 0, 0, 1080], 960).is_err());
        assert!(x11_still_args(":0", [0, 0, 1920, -1], 960).is_err());
    }
}
