//! Frames made small enough to send to a model.

use std::path::Path;

use anyhow::{bail, Context, Result};
use tiny_skia::{IntSize, Pixmap};

/// Three 8K screens side by side have this many pixels, and take 400 MB to read. A small file can
/// claim any size, and memory for it that is not there ends the process.
const MAX_PIXELS: u64 = 100_000_000;
/// No screen is this long, and scaling down takes memory for every row and every column.
const MAX_SIDE: u64 = 65_535;

pub struct Picture {
    pub png: Vec<u8>,
    pub size: [u32; 2],
    /// The size of the file, which `size` differs from when the picture was scaled down.
    pub full_size: [u32; 2],
}

/// Reads a PNG, scaled down when its longer side is over `max_edge` px.
pub fn png_within(path: &Path, max_edge: u32) -> Result<Picture> {
    let png = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let Some(full_size) = png_size(&png) else { bail!("{} is not a PNG", path.display()) };
    let long = u64::from(full_size[0].max(full_size[1]));
    if long <= u64::from(max_edge) {
        return Ok(Picture { png, size: full_size, full_size });
    }
    let [w, h] = full_size;
    if u64::from(w) * u64::from(h) > MAX_PIXELS || long > MAX_SIDE {
        bail!("{} says that it is {w}x{h} pixels, which is too large to read", path.display());
    }
    let size = full_size.map(|side| ((u64::from(side) * u64::from(max_edge) + long / 2) / long).max(1) as u32);
    let full = Pixmap::decode_png(&png).with_context(|| format!("reading {}", path.display()))?;
    Ok(Picture { png: shrink(&full, size)?.encode_png()?, size, full_size })
}

fn png_size(png: &[u8]) -> Option<[u32; 2]> {
    let sides = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?.get(8..16)?;
    let side = |at: usize| u32::from_be_bytes([sides[at], sides[at + 1], sides[at + 2], sides[at + 3]]);
    Some([side(0), side(4)])
}

/// Every new pixel is the average of the area it covers, which keeps small text readable where
/// sampling a few points would drop strokes.
fn shrink(from: &Pixmap, [width, height]: [u32; 2]) -> Result<Pixmap> {
    let (columns, rows) = (shares(from.width(), width), shares(from.height(), height));
    let row_bytes = from.width() as usize * 4;
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for (top, row_shares) in &rows {
        let mut line = vec![0f32; row_bytes];
        for (y, share) in row_shares.iter().enumerate() {
            let row = &from.data()[(top + y) * row_bytes..][..row_bytes];
            line.iter_mut().zip(row).for_each(|(sum, &v)| *sum += f32::from(v) * share);
        }
        for (left, column_shares) in &columns {
            for channel in 0..4 {
                let sum: f32 = column_shares.iter().enumerate().map(|(x, share)| line[(left + x) * 4 + channel] * share).sum();
                out.push(sum.round() as u8);
            }
        }
    }
    let size = IntSize::from_wh(width, height).context("the picture has no size")?;
    Pixmap::from_vec(out, size).context("the scaled picture has the wrong size")
}

/// For each new pixel along one side, the first old pixel it covers and the share each one has in it.
fn shares(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
    let step = f64::from(from) / f64::from(to);
    (0..to)
        .map(|i| {
            let (start, end) = (f64::from(i) * step, (f64::from(i + 1) * step).min(f64::from(from)));
            let (first, last) = (start as u32, (end.ceil() as u32).min(from));
            let covered = |px: u32| (end.min(f64::from(px + 1)) - start.max(f64::from(px))).max(0.0);
            (first as usize, (first..last).map(|px| (covered(px) / (end - start)) as f32).collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, PixmapPaint, Transform};

    struct File(std::path::PathBuf);

    impl File {
        fn new(name: &str, bytes: &[u8]) -> File {
            let path = std::env::temp_dir().join(format!("showtell-picture-{}-{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            File(path)
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// White on the left half, black on the right.
    fn halves(width: u32, height: u32) -> Vec<u8> {
        let mut p = Pixmap::new(width, height).unwrap();
        p.fill(Color::BLACK);
        let mut left = Pixmap::new(width / 2, height).unwrap();
        left.fill(Color::WHITE);
        p.draw_pixmap(0, 0, left.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        p.encode_png().unwrap()
    }

    #[test]
    fn a_picture_that_fits_is_sent_as_it_is() {
        let png = halves(100, 40);
        let file = File::new("fits", &png);
        let p = png_within(&file.0, 100).unwrap();
        assert_eq!((p.png, p.size, p.full_size), (png, [100, 40], [100, 40]));
    }

    #[test]
    fn a_larger_picture_keeps_its_shape_and_its_colours() {
        let file = File::new("large", &halves(301, 99));
        for max_edge in [300, 100, 37, 1] {
            let p = png_within(&file.0, max_edge).unwrap();
            let seen = Pixmap::decode_png(&p.png).unwrap();
            assert_eq!([seen.width(), seen.height()], p.size);
            assert_eq!(p.size, [max_edge, ((99 * max_edge + 150) / 301).max(1)]);
            if max_edge > 1 {
                let grey = |x: u32| seen.pixel(x, 0).unwrap().red();
                assert_eq!((grey(0), grey(max_edge - 1)), (255, 0));
                assert!(seen.pixels().iter().all(|px| px.alpha() == 255));
            }
        }
    }

    #[test]
    fn a_thin_line_fades_instead_of_vanishing() {
        let mut p = Pixmap::new(90, 3).unwrap();
        p.fill(Color::WHITE);
        (0..3).for_each(|y| p.pixels_mut()[y * 90 + 40] = tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 255).unwrap());
        let file = File::new("line", &p.encode_png().unwrap());
        let seen = Pixmap::decode_png(&png_within(&file.0, 30).unwrap().png).unwrap();
        assert_eq!(seen.pixel(13, 0).unwrap().red(), 170, "a third of the new pixel is black");
    }

    #[test]
    fn a_size_that_no_screen_has_is_refused_before_it_is_read() {
        for (w, h, refused) in [(10_000u32, 10_000u32, false), (10_000, 10_001, true), (65_535, 1, false), (65_536, 1, true), (1, 65_536, true), (u32::MAX, u32::MAX, true)] {
            // Nothing follows the size, so a file that is let through fails at reading.
            let header = [&b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..], &w.to_be_bytes(), &h.to_be_bytes()].concat();
            let file = File::new("size", &header);
            let e = png_within(&file.0, 1920).map(|p| p.size).unwrap_err().to_string();
            assert_eq!(e.contains("too large"), refused, "{w}x{h}: {e}");
        }
    }

    #[test]
    fn a_file_that_is_not_a_png_is_refused() {
        let file = File::new("text", b"not a picture, but long enough to have had a header");
        assert!(png_within(&file.0, 100).is_err());
    }
}
