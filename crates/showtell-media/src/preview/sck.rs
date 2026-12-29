//! macOS stills. ScreenCaptureKit names a display or a window by ID, not by
//! area, so a still is one `showtell-sck still` run for that source. The helper
//! has ScreenCaptureKit shrink the source to the size asked for and prints
//! `showtell-still <width> <height>` and a newline, then that many BGRA pixels.
//! Only the small result crosses the pipe, so a 5K display costs no more to read
//! than its preview, and no process stays running between stills.
//!
//! The parsing and arguments are plain Rust so they are tested on every
//! platform; the tests also run the real `grab_with` against a stand-in helper.

use super::{tag_of, Still};
use crate::capture::{sck, video_size, wall_us};
use anyhow::{bail, ensure, Context, Result};
use showtell_core::SourceKind;
use std::path::Path;
use std::process::{Command, Stdio};

/// The helper's exit status when Screen Recording is off.
pub const EXIT_PERMISSION: i32 = 4;
/// The helper's exit status when the display or window is not there.
pub const EXIT_GONE: i32 = 5;
/// The most pixels along an edge that a helper answer may claim, far above any preview.
const MAX_EDGE: u32 = 8192;
const MAGIC: &str = "showtell-still";

/// What the helper captures: a macOS display ID or window ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Display(u32),
    Window(u32),
}

impl Target {
    /// The source the panel names by its kind and the ID that discovery listed.
    pub fn parse(kind: SourceKind, id: &str) -> Result<Target> {
        let number = || id.trim().parse::<u32>().with_context(|| format!("{id:?} is not a macOS display or window ID"));
        match kind {
            SourceKind::Display => Ok(Target::Display(number()?)),
            SourceKind::Window => Ok(Target::Window(number()?)),
            other => bail!("a {other:?} source has no live preview"),
        }
    }
}

/// The arguments of `showtell-sck still` for a still of `size` pixels. The
/// helper leaves out the windows of the process `exclude_pid`, as recordings do.
pub fn args(target: Target, size: (u32, u32), exclude_pid: u32) -> Vec<String> {
    let (flag, id) = match target {
        Target::Display(id) => ("--display", id),
        Target::Window(id) => ("--window", id),
    };
    ["still", flag, &id.to_string(), "--width", &size.0.to_string(), "--height", &size.1.to_string(), "--exclude-pid", &exclude_pid.to_string()]
        .map(String::from)
        .to_vec()
}

/// One still of `target`, whose `area` is `[x, y, width, height]` in points, at
/// most `max_edge` pixels on its long edge, from the helper next to the app.
pub fn grab(target: Target, area: [i32; 4], max_edge: u32) -> Result<Still> {
    grab_with(&sck::helper(), target, area, max_edge, std::process::id())
}

pub fn grab_with(helper: &Path, target: Target, area: [i32; 4], max_edge: u32, exclude_pid: u32) -> Result<Still> {
    let [_, _, w, h] = area;
    ensure!(w > 0 && h > 0, "the area {w}x{h} is empty");
    take(helper, &args(target, video_size(w as u32, h as u32, max_edge.max(2)), exclude_pid))
}

/// One still of `target` shrunk to exactly `size`, without the mouse pointer,
/// which is not part of what is on screen.
pub fn grab_sized(target: Target, size: (u32, u32)) -> Result<Still> {
    grab_sized_with(&sck::helper(), target, size, std::process::id())
}

pub fn grab_sized_with(helper: &Path, target: Target, size: (u32, u32), exclude_pid: u32) -> Result<Still> {
    ensure!(size.0 > 0 && size.1 > 0, "the size {}x{} is empty", size.0, size.1);
    take(helper, &[args(target, size, exclude_pid), vec!["--no-cursor".into()]].concat())
}

fn take(helper: &Path, args: &[String]) -> Result<Still> {
    let taken_ms = wall_us() / 1000;
    let out = Command::new(helper).args(args).stdin(Stdio::null()).output().with_context(|| format!("cannot run {}", helper.display()))?;
    if !out.status.success() {
        let code = out.status.code();
        return Err(HelperFailed { code, message: failure(code, &String::from_utf8_lossy(&out.stderr)) }.into());
    }
    let (width, height, bgra) = parse_frame(&out.stdout)?;
    let rgb = bgra_to_rgb(bgra);
    Ok(Still { tag: tag_of(width, &rgb), rgb, width, height, taken_ms })
}

/// A helper run that failed: its exit status (`None` when a signal ended it) and what it said.
#[derive(Debug)]
pub struct HelperFailed {
    pub code: Option<i32>,
    pub message: String,
}

impl std::fmt::Display for HelperFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HelperFailed {}

/// What went wrong, for a helper that ended with `code` (`None` when a signal ended it) and said `stderr`.
pub fn failure(code: Option<i32>, stderr: &str) -> String {
    if code == Some(EXIT_PERMISSION) {
        return sck::SCREEN_PERMISSION.into();
    }
    match stderr.lines().rev().find_map(|l| l.strip_prefix("showtell-sck:")).map(str::trim).filter(|l| !l.is_empty()) {
        Some(why) => why.into(),
        None => match code {
            Some(code) => format!("showtell-sck still exited with status {code}"),
            None => "showtell-sck still was stopped before it finished".into(),
        },
    }
}

/// The size and the BGRA pixels of a helper answer.
pub fn parse_frame(out: &[u8]) -> Result<(u32, u32, &[u8])> {
    let end = out.iter().position(|&b| b == b'\n').context("showtell-sck still gave no image header")?;
    let header = std::str::from_utf8(&out[..end]).ok().and_then(|h| h.strip_prefix(MAGIC)).context("showtell-sck still gave an unexpected header")?;
    let mut size = header.split_whitespace().map(|n| n.parse::<u32>());
    let (Some(Ok(w)), Some(Ok(h)), None) = (size.next(), size.next(), size.next()) else {
        bail!("showtell-sck still gave an unreadable image size {:?}", header.trim());
    };
    ensure!((1..=MAX_EDGE).contains(&w) && (1..=MAX_EDGE).contains(&h), "showtell-sck still gave an image of {w}x{h}");
    let pixels = &out[end + 1..];
    ensure!(pixels.len() as u64 == u64::from(w) * u64::from(h) * 4, "showtell-sck still gave {} bytes for an image of {w}x{h}", pixels.len());
    Ok((w, h, pixels))
}

/// Packed RGB from BGRA pixels, which is how ScreenCaptureKit hands over an image. The alpha is dropped.
pub fn bgra_to_rgb(bgra: &[u8]) -> Vec<u8> {
    bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn frame(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
        [format!("{MAGIC} {w} {h}\n").into_bytes(), bgra.to_vec()].concat()
    }

    #[test]
    fn a_source_is_named_by_its_kind_and_id() {
        assert_eq!(Target::parse(SourceKind::Display, "69733632").unwrap(), Target::Display(69733632));
        assert_eq!(Target::parse(SourceKind::Window, " 4127 ").unwrap(), Target::Window(4127));
        for (kind, id) in [(SourceKind::Window, ""), (SourceKind::Display, "HDMI-1"), (SourceKind::Display, "-3"), (SourceKind::Window, "4294967296"), (SourceKind::Region, "1"), (SourceKind::File, "1")] {
            assert!(Target::parse(kind, id).is_err(), "{kind:?} {id:?}");
        }
    }

    #[test]
    fn the_helper_is_asked_for_a_still_of_one_display_or_window() {
        assert_eq!(
            args(Target::Display(7), (960, 600), 321),
            ["still", "--display", "7", "--width", "960", "--height", "600", "--exclude-pid", "321"]
        );
        assert_eq!(args(Target::Window(4127), (427, 267), 9)[1..3], ["--window", "4127"]);
    }

    #[test]
    fn an_answer_is_a_header_and_exactly_the_pixels_it_names() {
        let pixels = [1, 2, 3, 255, 4, 5, 6, 255];
        assert_eq!(parse_frame(&frame(2, 1, &pixels)).unwrap(), (2, 1, &pixels[..]));
        let bad = [
            ("no header", b"".to_vec()),
            ("no newline", b"showtell-still 2 1".to_vec()),
            ("other program", [&b"hello 2 1\n"[..], &pixels].concat()),
            ("no size", b"showtell-still\n".to_vec()),
            ("one number", b"showtell-still 2\n".to_vec()),
            ("three numbers", [&b"showtell-still 2 1 1\n"[..], &pixels].concat()),
            ("not numbers", b"showtell-still a b\n".to_vec()),
            ("negative", b"showtell-still -2 1\n".to_vec()),
            ("empty", frame(0, 1, &[])),
            ("too big", frame(8193, 1, &[])),
            ("too few pixels", frame(2, 1, &pixels[..7])),
            ("too many pixels", frame(2, 1, &[pixels.as_slice(), &[0]].concat())),
        ];
        for (name, out) in bad {
            assert!(parse_frame(&out).is_err(), "{name}");
        }
    }

    #[test]
    fn blue_green_red_pixels_become_red_green_blue() {
        assert_eq!(bgra_to_rgb(&[10, 20, 30, 255, 0, 128, 255, 0]), [30, 20, 10, 255, 128, 0]);
        assert!(bgra_to_rgb(&[]).is_empty());
    }

    #[test]
    fn a_missing_permission_says_what_to_turn_on() {
        let said = failure(Some(EXIT_PERMISSION), "showtell-sck: Screen Recording permission is off for showtell.\n");
        assert_eq!(said, sck::SCREEN_PERMISSION);
        assert!(said.contains("Privacy & Security > Screen Recording") && said.contains("restart"));
        // Whatever the helper said, that exit status means the same thing.
        assert_eq!(failure(Some(EXIT_PERMISSION), ""), said);
    }

    #[test]
    fn other_failures_say_the_last_thing_the_helper_said() {
        assert_eq!(failure(Some(2), "noise\nshowtell-sck: window 7 is not available\n"), "window 7 is not available");
        assert_eq!(failure(Some(2), "showtell-sck: first\nshowtell-sck: second\nmalloc noise\n"), "second");
        assert_eq!(failure(Some(1), "no prefix here"), "showtell-sck still exited with status 1");
        assert_eq!(failure(Some(1), "showtell-sck:   \n"), "showtell-sck still exited with status 1");
        assert_eq!(failure(None, ""), "showtell-sck still was stopped before it finished");
    }

    /// A stand-in for `showtell-sck`: a script that records its arguments in `args` beside it and runs `body`.
    struct Helper(std::path::PathBuf);

    impl Helper {
        fn new(name: &str, body: &str) -> Helper {
            let dir = std::env::temp_dir().join(format!("showtell-sck-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let script = dir.join("showtell-sck");
            std::fs::write(&script, format!("#!/bin/sh\necho \"$@\" > \"$(dirname \"$0\")/args\"\n{body}\n")).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            Helper(script)
        }

        /// `grab_with` this helper.
        fn grab(&self, target: Target, area: [i32; 4], max_edge: u32, exclude_pid: u32) -> Result<Still> {
            self.run(|helper| grab_with(helper, target, area, max_edge, exclude_pid))
        }

        /// `grab_sized_with` this helper.
        fn grab_sized(&self, target: Target, size: (u32, u32), exclude_pid: u32) -> Result<Still> {
            self.run(|helper| grab_sized_with(helper, target, size, exclude_pid))
        }

        /// Another test's fork can still hold the script open for writing, which makes running it fail with
        /// "Text file busy" for a moment.
        fn run(&self, take: impl Fn(&Path) -> Result<Still>) -> Result<Still> {
            let mut tries = 0;
            loop {
                match take(&self.0) {
                    Err(err) if tries < 100 && format!("{err:#}").contains("Text file busy") => {
                        tries += 1;
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    done => return done,
                }
            }
        }

        fn asked(&self) -> String {
            std::fs::read_to_string(self.0.with_file_name("args")).unwrap().trim().into()
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn a_still_is_what_the_helper_printed_at_the_size_that_was_asked() {
        // A Retina window of 1440x900 points, asked for at 960 pixels, comes back as 960x600 of two blue-green-red pixels.
        let helper = Helper::new("still", "printf 'showtell-still 2 1\\n\\001\\002\\003\\377\\004\\005\\006\\377'");
        let still = helper.grab(Target::Window(4127), [100, 50, 1440, 900], 960, 77).unwrap();
        assert_eq!(helper.asked(), "still --window 4127 --width 960 --height 600 --exclude-pid 77");
        assert_eq!((still.width, still.height, still.rgb.as_slice()), (2, 1, &[3, 2, 1, 6, 5, 4][..]));
        assert_eq!(still.tag, tag_of(2, &still.rgb));
        assert!(still.taken_ms > 1_600_000_000_000);

        // The same screen gives the same tag, so the panel is not sent it again.
        let again = helper.grab(Target::Window(4127), [100, 50, 1440, 900], 960, 77).unwrap();
        assert_eq!(again.tag, still.tag);
    }

    #[test]
    fn a_still_to_compare_is_asked_for_at_its_exact_size_without_the_pointer() {
        let helper = Helper::new("sized", "printf 'showtell-still 2 1\\n\\001\\002\\003\\377\\004\\005\\006\\377'");
        let still = helper.grab_sized(Target::Window(4127), (1281, 799), 77).unwrap();
        assert_eq!(still.rgb, [3, 2, 1, 6, 5, 4]);
        assert_eq!(helper.asked(), "still --window 4127 --width 1281 --height 799 --exclude-pid 77 --no-cursor");

        let gone = Helper::new("sized-gone", "echo 'showtell-sck: window 9 is not available' >&2; exit 5");
        let err = gone.grab_sized(Target::Window(9), (800, 600), 1).err().unwrap();
        let failed = err.downcast_ref::<HelperFailed>().unwrap();
        assert_eq!((failed.code, failed.message.as_str()), (Some(EXIT_GONE), "window 9 is not available"));
        assert!(gone.grab_sized(Target::Window(9), (0, 600), 1).is_err());
    }

    #[test]
    fn a_portrait_display_keeps_its_shape() {
        let helper = Helper::new("portrait", "exit 1");
        let _ = helper.grab(Target::Display(5), [-1080, 0, 1080, 1920], 960, 1);
        assert_eq!(helper.asked(), "still --display 5 --width 540 --height 960 --exclude-pid 1");
    }

    #[test]
    fn a_helper_that_fails_gives_its_reason() {
        let denied = Helper::new("denied", "echo 'showtell-sck: Screen Recording permission is off' >&2; exit 4");
        let err = denied.grab(Target::Display(1), [0, 0, 1440, 900], 960, 1).err().unwrap();
        assert_eq!(format!("{err:#}"), sck::SCREEN_PERMISSION);

        let gone = Helper::new("gone", "echo 'showtell-sck: window 9 is not available' >&2; exit 2");
        let err = gone.grab(Target::Window(9), [0, 0, 800, 600], 960, 1).err().unwrap();
        assert_eq!(format!("{err:#}"), "window 9 is not available");

        let short = Helper::new("short", "printf 'showtell-still 4 4\\nabc'");
        let err = short.grab(Target::Display(1), [0, 0, 800, 600], 960, 1).err().unwrap();
        assert!(format!("{err:#}").contains("3 bytes for an image of 4x4"), "{err:#}");
    }

    #[test]
    fn a_helper_that_is_not_there_or_an_empty_area_is_refused() {
        let err = grab_with(Path::new("/nonexistent/showtell-sck"), Target::Display(1), [0, 0, 800, 600], 960, 1).err().unwrap();
        assert!(format!("{err:#}").starts_with("cannot run /nonexistent/showtell-sck"), "{err:#}");
        for area in [[0, 0, 0, 600], [0, 0, 800, -1]] {
            let err = grab_with(Path::new("/nonexistent/showtell-sck"), Target::Display(1), area, 960, 1).err().unwrap();
            assert!(err.to_string().contains("is empty"), "{err:#}");
        }
    }
}
