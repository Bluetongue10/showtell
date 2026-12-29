//! X11 stills. X11 records a display or a window as an area of the screen, so a
//! still of a source is a still of its area. The X server shrinks the area and
//! hands over only the small result, so a 3840x2160 screen costs no more to read
//! than its preview.

use super::{tag_of, Still, Unsupported};
use anyhow::{ensure, Context, Error, Result};
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::render::{self, ConnectionExt as _, CreatePictureAux, PictOp, Picture, Transform};
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Screen, SubwindowMode};
use x11rb::rust_connection::RustConnection;

/// Grabs one still of `area`, `[x, y, width, height]` in X11 pixels on the X
/// display in `DISPLAY`, at most `max_edge` pixels on its long edge, with the
/// mouse pointer drawn in as recordings have it. The error is `Unsupported` if
/// trying again is no use.
pub fn grab_x11(area: [i32; 4], max_edge: u32) -> Result<Still> {
    let [_, _, w, h] = area;
    ensure!(w > 0 && h > 0, "the area {w}x{h} is empty");
    grab(area, crate::capture::video_size(w as u32, h as u32, max_edge.max(2)), true)
}

/// Grabs one still of `area` shrunk to exactly `size`, without the mouse
/// pointer, which is not part of what is on screen.
pub fn grab_x11_sized(area: [i32; 4], size: (u32, u32)) -> Result<Still> {
    let [_, _, w, h] = area;
    ensure!(w > 0 && h > 0 && size.0 > 0 && size.1 > 0, "the area {w}x{h} or the size {}x{} is empty", size.0, size.1);
    grab(area, size, false)
}

fn grab([x, y, w, h]: [i32; 4], size: (u32, u32), with_pointer: bool) -> Result<Still> {
    let area = [x.max(0), y.max(0), w, h];
    let taken_ms = crate::capture::wall_us() / 1000;

    // The server frees everything made below when this connection closes.
    let (conn, screen) = x11rb::connect(None).context("cannot open the X display")?;
    let screen = &conn.setup().roots[screen];
    let root = conn.get_geometry(screen.root)?.reply()?;
    ensure!(
        area[0] + w <= root.width.into() && area[1] + h <= root.height.into(),
        "the area {w}x{h}+{},{} is outside the {}x{} screen", area[0], area[1], root.width, root.height
    );
    let mut rgb = read_shrunk(&conn, screen, area, size)?;
    // Servers without XFixes cannot say what the pointer looks like.
    if with_pointer {
        if let Ok(pointer) = read_pointer(&conn) {
            draw_pointer(&mut rgb, size, area, &pointer);
        }
    }

    let tag = tag_of(size.0, &rgb);
    Ok(Still { rgb, width: size.0, height: size.1, tag, taken_ms })
}

/// The sizes the server shrinks `from` through to reach `to`. Its bilinear
/// filter blends only the nearest 2x2 pixels, so shrinking by more than half in
/// one pass would skip pixels and break up text.
fn passes(from: (u32, u32), to: (u32, u32)) -> Vec<(u32, u32)> {
    let mut sizes = vec![];
    let (mut w, mut h) = from;
    while w > to.0 * 2 || h > to.1 * 2 {
        (w, h) = (w.div_ceil(2).max(to.0), h.div_ceil(2).max(to.1));
        sizes.push((w, h));
    }
    if sizes.last() != Some(&to) {
        sizes.push(to);
    }
    sizes
}

/// Has the server shrink `area` of the root window to `size` and reads the result as RGB.
fn read_shrunk(conn: &RustConnection, screen: &Screen, [x, y, w, h]: [i32; 4], size: (u32, u32)) -> Result<Vec<u8>> {
    if conn.extension_information(render::X11_EXTENSION_NAME)?.is_none() {
        return Err(Error::msg(Unsupported("Live preview needs the RENDER extension, which this X display does not have.")));
    }
    conn.render_query_version(0, 11)?.reply()?;
    let formats = conn.render_query_pict_formats()?.reply()?;
    let screen_format = formats
        .screens
        .iter()
        .flat_map(|s| &s.depths)
        .flat_map(|d| &d.visuals)
        .find(|v| v.visual == screen.root_visual)
        .ok_or_else(|| Error::msg(Unsupported("Live preview cannot read the pixel format of this X display.")))?
        .format;
    let argb = formats.formats.iter().find(|f| is_argb32(f)).ok_or_else(|| Error::msg(Unsupported("Live preview needs a 32-bit pixel format, which this X display does not have.")))?.id;

    let mut src: Picture = conn.generate_id()?;
    let with_windows = CreatePictureAux::new().subwindowmode(SubwindowMode::INCLUDE_INFERIORS);
    conn.render_create_picture(src, screen.root, screen_format, &with_windows)?;
    let (mut from, mut offset) = ((w as u32, h as u32), (x, y));
    let mut pixmap = screen.root;
    for to in passes(from, size) {
        pixmap = conn.generate_id()?;
        conn.create_pixmap(32, pixmap, screen.root, to.0 as u16, to.1 as u16)?;
        let dst = conn.generate_id()?;
        conn.render_create_picture(dst, pixmap, argb, &CreatePictureAux::new())?;
        conn.render_set_picture_transform(src, shrink(from, to, offset))?;
        conn.render_set_picture_filter(src, b"bilinear", &[])?;
        conn.render_composite(PictOp::SRC, src, x11rb::NONE, dst, 0, 0, 0, 0, 0, 0, to.0 as u16, to.1 as u16)?;
        (src, from, offset) = (dst, to, (0, 0));
    }
    let image = conn.get_image(ImageFormat::Z_PIXMAP, pixmap, 0, 0, size.0 as u16, size.1 as u16, !0)?.reply()?;
    ensure!(image.data.len() == (size.0 * size.1 * 4) as usize, "the X server returned {} bytes of image", image.data.len());
    let [r, g, b] = if conn.setup().image_byte_order == ImageOrder::LSB_FIRST { [2, 1, 0] } else { [1, 2, 3] };
    Ok(image.data.chunks_exact(4).flat_map(|p| [p[r], p[g], p[b]]).collect())
}

fn is_argb32(f: &render::Pictforminfo) -> bool {
    let d = &f.direct;
    f.type_ == render::PictType::DIRECT
        && f.depth == 32
        && (d.alpha_shift, d.red_shift, d.green_shift, d.blue_shift) == (24, 16, 8, 0)
        && [d.alpha_mask, d.red_mask, d.green_mask, d.blue_mask] == [0xff; 4]
}

/// Maps pixels of a `to`-sized picture to the `from`-sized area at `offset` of its source.
fn shrink(from: (u32, u32), to: (u32, u32), offset: (i32, i32)) -> Transform {
    let fixed = |v: f64| (v * 65536.0).round() as i32;
    let ratio = |a: u32, b: u32| fixed(f64::from(a) / f64::from(b));
    Transform {
        matrix11: ratio(from.0, to.0),
        matrix13: offset.0 << 16,
        matrix22: ratio(from.1, to.1),
        matrix23: offset.1 << 16,
        matrix33: 1 << 16,
        ..Default::default()
    }
}

/// The mouse pointer's picture, premultiplied ARGB, and where its top left corner is on the screen.
struct Pointer {
    x: i32,
    y: i32,
    width: usize,
    argb: Vec<u32>,
}

fn read_pointer(conn: &RustConnection) -> Result<Pointer> {
    conn.xfixes_query_version(5, 0)?.reply()?;
    let p = conn.xfixes_get_cursor_image()?.reply()?;
    Ok(Pointer {
        x: i32::from(p.x) - i32::from(p.xhot),
        y: i32::from(p.y) - i32::from(p.yhot),
        width: p.width.into(),
        argb: p.cursor_image,
    })
}

/// Draws the pointer into a still of `area`, shrunk as much as the still is.
fn draw_pointer(rgb: &mut [u8], (sw, sh): (u32, u32), [x, y, w, h]: [i32; 4], pointer: &Pointer) {
    let (fx, fy) = (f64::from(sw) / f64::from(w), f64::from(sh) / f64::from(h));
    // Premultiplied [a, r, g, b] sums of the pointer pixels that fall on each still pixel.
    let mut sums = std::collections::BTreeMap::<usize, [u32; 4]>::new();
    for (i, px) in pointer.argb.iter().enumerate().filter(|(_, px)| **px != 0) {
        let (px_x, px_y) = (pointer.x + (i % pointer.width) as i32 - x, pointer.y + (i / pointer.width) as i32 - y);
        if (0..w).contains(&px_x) && (0..h).contains(&px_y) {
            let at = (f64::from(px_y) * fy) as usize * sw as usize + (f64::from(px_x) * fx) as usize;
            let sum = sums.entry(at).or_default();
            for (s, v) in sum.iter_mut().zip(px.to_be_bytes()) {
                *s += u32::from(v);
            }
        }
    }
    for (at, [a, r, g, b]) in sums {
        let Some(out) = rgb.get_mut(at * 3..at * 3 + 3) else { continue };
        let keep = 1.0 - (f64::from(a) * fx * fy / 255.0).min(1.0);
        for (o, c) in out.iter_mut().zip([r, g, b]) {
            *o = (f64::from(*o) * keep + f64::from(c) * fx * fy).round().min(255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_pass_shrinks_by_more_than_half() {
        assert_eq!(passes((3840, 2160), (960, 540)), [(1920, 1080), (960, 540)]);
        assert_eq!(passes((3840, 2160), (800, 450)), [(1920, 1080), (960, 540), (800, 450)]);
        assert_eq!(passes((1920, 1080), (1600, 900)), [(1600, 900)]);
        assert_eq!(passes((300, 200), (300, 200)), [(300, 200)]);
        for (from, to) in [((3841, 2161), (240, 134)), ((1080, 1920), (134, 240)), ((5000, 3), (64, 2))] {
            let sizes = passes(from, to);
            assert_eq!(sizes.last(), Some(&to));
            let mut last = from;
            for s in sizes {
                assert!(last.0 <= s.0 * 2 && last.1 <= s.1 * 2, "{last:?} to {s:?}");
                last = s;
            }
        }
    }

    #[test]
    fn the_transform_maps_the_still_onto_its_area() {
        let t = shrink((1080, 1920), (540, 960), (1920, 40));
        assert_eq!((t.matrix11, t.matrix22, t.matrix33), (2 << 16, 2 << 16, 1 << 16));
        assert_eq!((t.matrix13, t.matrix23), (1920 << 16, 40 << 16));
    }

    #[test]
    fn the_pointer_is_shrunk_with_the_still_and_clipped_to_its_area() {
        // A 4x2 opaque white pointer over a black 8x8 area at 100,50, shrunk by half.
        let pointer = |x, y| Pointer { x, y, width: 4, argb: vec![0xffff_ffff; 8] };
        let still = |p: &Pointer| {
            let mut rgb = vec![0; 4 * 4 * 3];
            draw_pointer(&mut rgb, (4, 4), [100, 50, 8, 8], p);
            rgb.chunks(3).map(|p| p[0]).collect::<Vec<_>>()
        };
        assert_eq!(still(&pointer(102, 52)), [0, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Half of it hangs over the right edge, and one row over the top.
        assert_eq!(still(&pointer(106, 49)), [0, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(still(&pointer(0, 0)), [0; 16]);
    }

    #[test]
    fn an_empty_area_is_refused() {
        assert!(grab_x11([0, 0, 0, 1080], 960).is_err());
        assert!(grab_x11([0, 0, 1920, -1], 960).is_err());
        assert!(grab_x11_sized([0, 0, 1920, 1080], (0, 540)).is_err());
        assert!(grab_x11_sized([0, 0, -1, 1080], (960, 540)).is_err());
    }
}
