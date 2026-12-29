//! Stills for the setup screen's live preview. A still is packed 8-bit RGB, at
//! most the size the panel asked for, with a tag that is the same for two stills
//! that look the same. Linux reads an area of the X display, macOS asks the
//! `showtell-sck` helper for a display or a window. Both end in a `Still`, which
//! `jpeg` encodes only when the tag shows the panel does not have it yet.

use anyhow::{ensure, Context, Result};
use std::hash::Hasher;

pub mod sck;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
pub use x11::{grab_x11, grab_x11_sized};

/// One still of a screen area, as packed 8-bit RGB rows.
pub struct Still {
    pub rgb: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The same for two stills that look the same.
    pub tag: u64,
    /// Wall-clock milliseconds when the grab started.
    pub taken_ms: u64,
}

impl Still {
    /// The tag as the panel sends it back.
    pub fn tag_text(&self) -> String {
        format!("{:016x}", self.tag)
    }

    /// The still as a JPEG file.
    pub fn jpeg(&self) -> Result<Vec<u8>> {
        let (w, h) = (u16::try_from(self.width).context("the still is too wide")?, u16::try_from(self.height).context("the still is too tall")?);
        ensure!(w > 0 && h > 0 && self.rgb.len() == usize::from(w) * usize::from(h) * 3, "the still is {} bytes, not {w}x{h} RGB", self.rgb.len());
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY).encode(&self.rgb, w, h, jpeg_encoder::ColorType::Rgb)?;
        Ok(out)
    }
}

const JPEG_QUALITY: u8 = 80;

/// The tag of a still `width` pixels wide with these pixels.
pub fn tag_of(width: u32, rgb: &[u8]) -> u64 {
    let mut tag = std::collections::hash_map::DefaultHasher::new();
    tag.write_u32(width);
    tag.write(rgb);
    tag.finish()
}

/// Why this display can give no still, now or later.
#[derive(Debug, Clone, Copy)]
pub struct Unsupported(&'static str);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(width: u32, height: u32) -> Still {
        let rgb: Vec<u8> = (0..width * height).flat_map(|i| [(i % width * 255 / width) as u8, (i / width * 255 / height) as u8, 128]).collect();
        Still { tag: tag_of(width, &rgb), rgb, width, height, taken_ms: 0 }
    }

    /// The size from a JPEG's start-of-frame segment, after checking it starts and ends as a JPEG does.
    fn jpeg_size(jpeg: &[u8]) -> (u16, u16) {
        assert_eq!(jpeg[..2], [0xff, 0xd8], "no start marker");
        assert_eq!(jpeg[jpeg.len() - 2..], [0xff, 0xd9], "no end marker");
        let mut at = 2;
        while at + 4 <= jpeg.len() {
            assert_eq!(jpeg[at], 0xff, "no marker at {at}");
            let (marker, len) = (jpeg[at + 1], usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]])));
            if (0xc0..=0xc2).contains(&marker) {
                return (u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]), u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]]));
            }
            at += 2 + len;
        }
        panic!("no frame header");
    }

    #[test]
    fn a_still_encodes_to_a_jpeg_of_its_own_size() {
        for (w, h) in [(64, 48), (427, 267), (3, 5), (1600, 900)] {
            let jpeg = gradient(w, h).jpeg().unwrap();
            assert_eq!(jpeg_size(&jpeg), (w as u16, h as u16));
        }
        // A smooth picture is far smaller as a JPEG than as pixels, which is the point of sending one.
        let still = gradient(1600, 900);
        assert!(still.jpeg().unwrap().len() < still.rgb.len() / 10);
    }

    #[test]
    fn a_still_whose_pixels_do_not_fit_its_size_is_refused() {
        let mut still = gradient(8, 8);
        still.rgb.pop();
        assert!(still.jpeg().is_err());
        assert!(Still { width: 0, height: 0, rgb: vec![], ..gradient(8, 8) }.jpeg().is_err());
        assert!(Still { width: 70_000, height: 1, rgb: vec![0; 210_000], ..gradient(8, 8) }.jpeg().is_err());
    }

    #[test]
    fn stills_that_look_the_same_have_the_same_tag() {
        let a = gradient(64, 48);
        assert_eq!(a.tag, gradient(64, 48).tag);
        assert_eq!(a.tag_text(), format!("{:016x}", a.tag));
        assert_eq!(a.tag_text().len(), 16);
        // One pixel changes it, and so does the same bytes at another width.
        let mut b = gradient(64, 48);
        b.rgb[100] ^= 1;
        assert_ne!(tag_of(64, &b.rgb), a.tag);
        assert_ne!(tag_of(48, &a.rgb), a.tag);
    }
}
