//! Whether the part of the screen that a drawing points at still looks as it did when it was
//! recorded. The recording's picture of the area is set against a fresh still of the same display
//! or window, taken at the video's size, so both are in video pixels.
//!
//! Pictures are compared in blocks of 2x2 pixels, by brightness and by colour. Video compression
//! keeps a quarter of the colour detail and blurs edges, and the video and the still may be scaled
//! by different filters. That moves single pixels at the edges of text a lot, but a block's average
//! little.

use serde::Serialize;
use tiny_skia::{IntRect, IntSize, PixmapPaint, Transform};
pub use tiny_skia::Pixmap;

use crate::crop::crop_union;
use crate::ink::{draw_annotations, visible_at};
use crate::keyframes::{before_time, BEFORE_MS};
use crate::model::{Annotation, BBox, Manifest, Ms, Overlay};

/// A change in a block's brightness or colour, out of 255, that is more than video compression and
/// scaling make. They changed a block by at most 24 on six screens of text and flat colour, recorded
/// at their own size and scaled down by a quarter and by half.
pub const NOISE: f32 = 32.0;
/// The fewest changed pixels that make the area changed: four blocks, less than one letter of text.
pub const MIN_CHANGED: u32 = 16;
/// A spot of change no wider and no taller than this, in video pixels, can be the mouse pointer.
pub const POINTER_PX: u32 = 48;
/// The recording is looked at once more this long before the screen it is compared with, to tell a
/// pointer that was passing from a change.
pub const EARLIER_MS: Ms = 1000;
/// Drawings in the recording may cover part of the area. Under this share left to compare, it is
/// not checked.
const MIN_SEEN: f64 = 0.5;
/// How far around a drawing the video's picture is not trusted: compression smears its edges.
const SMEAR_PX: i64 = 2;
const GAP_PX: u32 = 8;

/// Why an area cannot be checked. The name is what `--json` gives as `reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The mark was set from the keyboard, so it has no place on the screen.
    NoPlace,
    /// The recording is an imported video, or does not say which display or window it captured.
    NoSource,
    WindowClosed,
    WindowMinimised,
    /// Another window lies over the recorded window where the area is.
    WindowCovered,
    DisplayGone,
    /// There is no display to take a still of, or no way to take one on this system.
    NoDisplay,
    NoPermission,
    /// The display or window is not the size it was, so the area cannot be found on it.
    SizeChanged,
    /// The recording has no picture of the area that its drawings leave clear.
    NoPicture,
    /// The still could not be taken for another reason, which the message gives.
    CaptureFailed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CannotCheck {
    pub reason: Reason,
    pub message: String,
}

impl CannotCheck {
    pub fn new(reason: Reason, message: impl Into<String>) -> CannotCheck {
        CannotCheck { reason, message: message.into() }
    }
}

/// What a check of one drawing or mark looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// The area of the request's close-up (`frames/a1.crop.png`), `[x, y, w, h]` in video pixels.
    pub area: BBox,
    /// When the screen was last seen without the request's drawings: just before the first began, or
    /// just before the mark was set.
    pub before_ms: Ms,
    /// The whole screen at `before_ms`, when the bundle keeps it (`frames/a1.before.png`).
    pub before_file: Option<String>,
    /// A second look at the screen, `EARLIER_MS` before the first, when the video goes back that far.
    pub earlier_ms: Option<Ms>,
}

/// What the request that `a` belongs to points at, and when the recording showed it without drawings.
pub fn region(m: &Manifest, a: &Annotation) -> Result<Region, CannotCheck> {
    let frame = m.frames.iter().find(|f| f.annotations.iter().any(|id| id == a.id()));
    let group: Vec<&Annotation> = match frame {
        Some(f) => f.annotations.iter().filter_map(|id| m.annotations.iter().find(|x| x.id() == id)).collect(),
        None => vec![a],
    };
    let Some(area) = frame.and_then(|f| f.crop).or_else(|| crop_union(&group, &m.video)) else {
        return Err(CannotCheck::new(Reason::NoPlace, format!("{} {} was set from the keyboard, so it has no place on the screen to check", a.kind(), a.id())));
    };
    let first = group.iter().map(|a| a.stroke().map_or(a.t(), |s| s.t_start)).min().unwrap_or(a.t());
    let before_ms = before_time(&group).unwrap_or(first.saturating_sub(BEFORE_MS));
    Ok(Region {
        area,
        before_ms,
        before_file: frame.and_then(|f| f.before_file.clone()),
        earlier_ms: before_ms.checked_sub(EARLIER_MS),
    })
}

/// The area as one picture of it shows it.
pub struct Seen {
    pub picture: Pixmap,
    /// One for each pixel: whether a drawing on the video covered it.
    covered: Vec<bool>,
}

/// A picture of the area with nothing covered.
impl From<Pixmap> for Seen {
    fn from(picture: Pixmap) -> Seen {
        let covered = vec![false; picture.pixels().len()];
        Seen { picture, covered }
    }
}

impl Region {
    /// The area cut from `frame`, the whole screen at `t` as the recording shows it. In a video
    /// that shows the drawings, the pixels of those on screen at `t` are not compared.
    pub fn seen(&self, m: &Manifest, frame: &Pixmap, t: Ms) -> Option<Seen> {
        let picture = self.cut(frame)?;
        let [x, y, w, h] = self.area;
        let visible: Vec<&Annotation> = m.annotations.iter().filter(|a| visible_at(a, t)).collect();
        let mut covered = vec![false; picture.pixels().len()];
        if m.video.overlay == Overlay::Burned && !visible.is_empty() {
            let mut layer = Pixmap::new(frame.width(), frame.height())?;
            draw_annotations(&mut layer, &visible).ok()?;
            let inked = |px: i64, py: i64| px >= 0 && py >= 0 && layer.pixel(px as u32, py as u32).is_some_and(|p| p.alpha() > 0);
            for (i, c) in covered.iter_mut().enumerate() {
                let (px, py) = (i64::from(x) + (i as i64 % i64::from(w)), i64::from(y) + (i as i64 / i64::from(w)));
                *c = (-SMEAR_PX..=SMEAR_PX).any(|dy| (-SMEAR_PX..=SMEAR_PX).any(|dx| inked(px + dx, py + dy)));
            }
        }
        debug_assert_eq!(covered.len(), (w * h) as usize);
        Some(Seen { picture, covered })
    }

    /// The area cut from a whole picture of the screen, at the video's size. `None` when the
    /// picture is not that large.
    pub fn cut(&self, whole: &Pixmap) -> Option<Pixmap> {
        let [x, y, w, h] = self.area;
        let rect = IntRect::from_xywh(x, y, u32::try_from(w).ok()?, u32::try_from(h).ok()?)?;
        whole.clone_rect(rect).filter(|p| (p.width(), p.height()) == (rect.width(), rect.height()))
    }
}

/// A picture from packed 8-bit RGB rows, as a still comes.
pub fn from_rgb(width: u32, height: u32, rgb: &[u8]) -> Option<Pixmap> {
    if rgb.len() != width as usize * height as usize * 3 {
        return None;
    }
    let rgba = rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    Pixmap::from_vec(rgba, IntSize::from_wh(width, height)?)
}

/// What became of one pixel of the area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Same,
    Changed,
    /// Changed in a spot the size of a mouse pointer, which the recording's earlier look shows as it
    /// is now: something that was passing, most likely the pointer.
    Passing,
    /// A drawing covered it in the recording, so it is not compared.
    Covered,
}

/// How the area looks now against the recording, pixel by pixel.
pub struct Difference {
    width: u32,
    looks: Vec<Look>,
}

/// Compares the area as the recording showed it with how it looks `now`, a picture of the same size.
/// `earlier`, the recording's second look, lets a spot the size of a pointer that only `before`
/// shows go uncounted.
pub fn compare(before: &Seen, now: &Pixmap, earlier: Option<&Seen>) -> Difference {
    let blocks = Blocks::of(now);
    let (was, is) = (blocks.means(&before.picture), blocks.means(now));
    let hidden = blocks.any(&before.covered);
    let mut looks: Vec<Look> = (0..blocks.len())
        .map(|i| {
            if hidden[i] {
                Look::Covered
            } else if differs(was[i], is[i]) {
                Look::Changed
            } else {
                Look::Same
            }
        })
        .collect();
    if let Some(earlier) = earlier {
        let (then, hidden_then) = (blocks.means(&earlier.picture), blocks.any(&earlier.covered));
        for spot in blocks.spots(&looks) {
            let [left, top, right, bottom] = blocks.edges(&spot);
            let small = (right - left) * 2 <= POINTER_PX && (bottom - top) * 2 <= POINTER_PX;
            if small && spot.iter().all(|&i| !hidden_then[i] && !differs(then[i], is[i])) {
                spot.iter().for_each(|&i| looks[i] = Look::Passing);
            }
        }
    }
    let (w, h) = (now.width(), now.height());
    let looks = (0..w * h).map(|i| looks[blocks.index(i % w, i / w)]).collect();
    Difference { width: w, looks }
}

impl Difference {
    pub fn pixels(&self) -> u32 {
        self.looks.len() as u32
    }

    pub fn count(&self, look: Look) -> u32 {
        self.looks.iter().filter(|&&l| l == look).count() as u32
    }

    /// Whether the area changed by more than video compression and scaling account for.
    pub fn changed(&self) -> bool {
        self.count(Look::Changed) >= MIN_CHANGED
    }

    /// Whether the recording's drawings leave too little of the area to compare.
    pub fn too_covered(&self) -> bool {
        f64::from(self.pixels() - self.count(Look::Covered)) < f64::from(self.pixels()) * MIN_SEEN
    }

    /// `[x, y, w, h]` around the changed pixels, in the area.
    pub fn changes(&self) -> Option<BBox> {
        let at = |i: usize| ((i as u32 % self.width) as i32, (i as u32 / self.width) as i32);
        let mut changed = self.looks.iter().enumerate().filter(|(_, &l)| l == Look::Changed).map(|(i, _)| at(i));
        let (x, y) = changed.next()?;
        let [left, top, right, bottom] = changed.fold([x, y, x, y], |[l, t, r, b], (x, y)| [l.min(x), t.min(y), r.max(x), b.max(y)]);
        Some([left, top, right - left + 1, bottom - top + 1])
    }

    /// `before`, `now` and the changes side by side. The changes are drawn on a faded `now`: changed
    /// pixels in red, a passing pointer in amber, and what drawings covered in the recording in grey.
    pub fn picture(&self, before: &Pixmap, now: &Pixmap) -> Option<Pixmap> {
        let (w, h) = (now.width(), now.height());
        let mut changes = now.clone();
        for (px, look) in changes.pixels_mut().iter_mut().zip(&self.looks) {
            let faded = (200.0 + luma([px.red(), px.green(), px.blue()].map(f32::from)) * 0.2) as u8;
            let [r, g, b] = match look {
                Look::Same => [faded; 3],
                Look::Changed => [230, 20, 60],
                Look::Passing => [240, 160, 0],
                Look::Covered => [120; 3],
            };
            *px = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, 255)?;
        }
        let mut out = Pixmap::new(w * 3 + GAP_PX * 2, h)?;
        out.fill(tiny_skia::Color::from_rgba8(64, 64, 64, 255));
        for (i, panel) in [before, now, &changes].into_iter().enumerate() {
            out.draw_pixmap(((w + GAP_PX) * i as u32) as i32, 0, panel.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        Some(out)
    }
}

type Mean = [f32; 3];

fn luma([r, g, b]: [f32; 3]) -> f32 {
    r * 0.299 + g * 0.587 + b * 0.114
}

/// Brightness and the two colour differences, as video stores a picture.
fn ycc(rgb: [f32; 3]) -> Mean {
    let y = luma(rgb);
    [y, (rgb[2] - y) * 0.564, (rgb[0] - y) * 0.713]
}

fn differs(a: Mean, b: Mean) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > NOISE)
}

/// The 2x2 blocks of a picture, the last row or column of which may be one pixel thin.
struct Blocks {
    width: u32,
    cols: u32,
    rows: u32,
}

impl Blocks {
    fn of(p: &Pixmap) -> Blocks {
        Blocks { width: p.width(), cols: p.width().div_ceil(2), rows: p.height().div_ceil(2) }
    }

    fn len(&self) -> usize {
        (self.cols * self.rows) as usize
    }

    /// The block that holds pixel `x, y`.
    fn index(&self, x: u32, y: u32) -> usize {
        ((y / 2) * self.cols + x / 2) as usize
    }

    fn means(&self, p: &Pixmap) -> Vec<Mean> {
        let mut sums = vec![([0.0; 3], 0.0); self.len()];
        for (i, px) in p.pixels().iter().enumerate() {
            let (x, y) = (i as u32 % self.width, i as u32 / self.width);
            let (sum, n) = &mut sums[self.index(x, y)];
            for (s, v) in sum.iter_mut().zip(ycc([px.red(), px.green(), px.blue()].map(f32::from))) {
                *s += v;
            }
            *n += 1.0;
        }
        sums.into_iter().map(|(sum, n)| sum.map(|s| s / n)).collect()
    }

    /// For each block, whether any of its pixels is set.
    fn any(&self, pixels: &[bool]) -> Vec<bool> {
        let mut out = vec![false; self.len()];
        for (i, _) in pixels.iter().enumerate().filter(|(_, &set)| set) {
            out[self.index(i as u32 % self.width, i as u32 / self.width)] = true;
        }
        out
    }

    /// The changed blocks in groups that touch, corners included.
    fn spots(&self, looks: &[Look]) -> Vec<Vec<usize>> {
        let mut seen = vec![false; looks.len()];
        let mut spots = vec![];
        for start in 0..looks.len() {
            if seen[start] || looks[start] != Look::Changed {
                continue;
            }
            seen[start] = true;
            let (mut spot, mut next) = (vec![], vec![start]);
            while let Some(i) = next.pop() {
                spot.push(i);
                let (col, row) = ((i as u32 % self.cols) as i64, (i as u32 / self.cols) as i64);
                for (dc, dr) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (c, r) = (col + dc, row + dr);
                    if (0..i64::from(self.cols)).contains(&c) && (0..i64::from(self.rows)).contains(&r) {
                        let j = (r * i64::from(self.cols) + c) as usize;
                        if !seen[j] && looks[j] == Look::Changed {
                            seen[j] = true;
                            next.push(j);
                        }
                    }
                }
            }
            spots.push(spot);
        }
        spots
    }

    /// The first column and row of a spot's blocks, and one past the last.
    fn edges(&self, spot: &[usize]) -> [u32; 4] {
        let at = |i: usize| (i as u32 % self.cols, i as u32 / self.cols);
        spot.iter().map(|&i| at(i)).fold([u32::MAX, u32::MAX, 0, 0], |[l, t, r, b], (c, row)| [l.min(c), t.min(row), r.max(c + 1), b.max(row + 1)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Frame;
    use std::path::{Path, PathBuf};

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    /// The area around a button in a 1280x800 video of a 2560x1600 screen. `scripts/make-check-fixtures.sh` made them.
    fn area(name: &str) -> Pixmap {
        Pixmap::load_png(fixtures().join("check").join(format!("{name}.png"))).unwrap()
    }

    fn check(before: &str, now: &str, earlier: Option<&str>) -> Difference {
        compare(&area(before).into(), &area(now), earlier.map(|e| Seen::from(area(e))).as_ref())
    }

    fn walkthrough() -> Manifest {
        serde_json::from_slice(&std::fs::read(fixtures().join("bundles/walkthrough.showtell/manifest.json")).unwrap()).unwrap()
    }

    #[test]
    fn the_same_picture_is_unchanged() {
        let same = check("before", "before", None);
        assert_eq!((same.pixels(), same.count(Look::Changed), same.changed(), same.changes()), (228 * 163, 0, false, None));
    }

    #[test]
    fn compression_and_scaling_are_not_a_change() {
        // The recording went through H.264 and ffmpeg's scaler, the still through the X server's.
        let noisy = check("before", "now", None);
        assert_eq!(noisy.count(Look::Changed), 0);
        assert!(!noisy.changed());
    }

    #[test]
    fn a_new_label_is_a_change_where_the_label_is() {
        let text = check("before", "now-text", Some("before"));
        assert!(text.changed(), "{} changed", text.count(Look::Changed));
        let [x, y, w, h] = text.changes().unwrap();
        // The button is at (69, 67) to (123, 92) in the area.
        assert!(x >= 69 && y >= 67 && x + w <= 124 && y + h <= 93, "{:?}", [x, y, w, h]);
        assert_eq!(text.count(Look::Passing), 0);
    }

    #[test]
    fn one_missing_letter_is_a_change() {
        let letter = check("before", "now-letter", None);
        assert!(letter.changed(), "{} changed", letter.count(Look::Changed));
        let [_, _, w, h] = letter.changes().unwrap();
        assert!(w <= 10 && h <= 16, "only the letter: {w}x{h}");
    }

    #[test]
    fn a_pointer_the_recording_showed_for_a_moment_is_left_out() {
        // The pointer was over the area in the picture compared, and away from it a moment before.
        let pointer = check("pointer", "now", Some("before"));
        assert!(!pointer.changed() && pointer.count(Look::Passing) > 40, "{} changed, {} passing", pointer.count(Look::Changed), pointer.count(Look::Passing));
        // Without the earlier look, it cannot be told from a change.
        let alone = check("pointer", "now", None);
        assert!(alone.changed() && alone.count(Look::Passing) == 0);
        // A letter as small as a pointer is still a change: the earlier look has the old letter.
        let letter = check("pointer", "now-letter", Some("before"));
        assert!(letter.changed(), "{} changed", letter.count(Look::Changed));
        assert!(letter.count(Look::Passing) > 40);
    }

    #[test]
    fn the_picture_is_before_now_and_the_changes_side_by_side() {
        let (before, now) = (area("before"), area("now-text"));
        let diff = compare(&before.clone().into(), &now, None);
        let picture = diff.picture(&before, &now).unwrap();
        assert_eq!((picture.width(), picture.height()), (228 * 3 + GAP_PX * 2, 163));
        let panel = |i: u32| picture.clone_rect(IntRect::from_xywh(((228 + GAP_PX) * i) as i32, 0, 228, 163).unwrap()).unwrap();
        assert!(panel(0).data() == before.data() && panel(1).data() == now.data());
        let red = panel(2).pixels().iter().filter(|p| (p.red(), p.green(), p.blue()) == (230, 20, 60)).count();
        assert_eq!(red as u32, diff.count(Look::Changed));
    }

    #[test]
    fn the_area_is_the_close_up_of_the_request_and_cut_at_full_size() {
        let mut m = walkthrough();
        let a1 = m.annotations[0].clone();
        assert_eq!(region(&m, &a1).unwrap(), Region { area: [1048, 0, 232, 126], before_ms: 4950, before_file: None, earlier_ms: Some(3950) });

        // A request's stored close-up wins, and so does its picture from before.
        let f02: &mut Frame = m.frames.iter_mut().find(|f| f.id == "f02").unwrap();
        (f02.crop, f02.before_file) = (Some([1000, 0, 280, 140]), Some("frames/a1.before.png".into()));
        let r = region(&m, &a1).unwrap();
        assert_eq!((r.area, r.before_file.as_deref()), ([1000, 0, 280, 140], Some("frames/a1.before.png")));

        // a3 and a4 are one request, so each checks the area of both. A mark is checked just before it was set.
        let (a3, a4, m1) = (&m.annotations[2], &m.annotations[3], &m.annotations[4]);
        assert_eq!(region(&m, a3).unwrap(), region(&m, a4).unwrap());
        assert_eq!(region(&m, a3).unwrap().before_ms, 17600 - 250);
        assert_eq!(region(&m, m1).unwrap().before_ms, 9600 - 250);
        let early = Annotation::Mark { id: "m9".into(), t: 900, label: None, at: Some([10, 10]) };
        assert_eq!(region(&m, &early).unwrap().earlier_ms, None, "the video does not go back far enough");

        let keyboard = Annotation::Mark { id: "m9".into(), t: 9000, label: None, at: None };
        let err = region(&m, &keyboard).unwrap_err();
        assert_eq!(err.reason, Reason::NoPlace);
        assert_eq!(err.message, "mark m9 was set from the keyboard, so it has no place on the screen to check");

        let whole = Pixmap::load_png(fixtures().join("bundles/walkthrough.showtell/frames/f01.png")).unwrap();
        let cut = r.cut(&whole).unwrap();
        assert_eq!((cut.width(), cut.height()), (280, 140));
        assert_eq!(cut.pixel(0, 0), whole.pixel(1000, 0));
        assert_eq!(cut.pixel(279, 139), whole.pixel(1279, 139));
        assert!(Region { area: [1100, 0, 280, 140], ..r }.cut(&whole).is_none(), "past the edge of the picture");
    }

    #[test]
    fn drawings_on_the_video_are_not_compared() {
        let m = walkthrough();
        let r = region(&m, &m.annotations[1]).unwrap();
        let whole = Pixmap::load_png(fixtures().join("bundles/walkthrough.showtell/frames/f04.png")).unwrap();
        // At 14.7 s box a1 and arrow a2 are on the screen, and the video shows them.
        let drawn = r.seen(&m, &whole, 14_700).unwrap();
        let diff = compare(&drawn, &r.cut(&whole).unwrap(), None);
        assert!(diff.count(Look::Covered) > 1000, "{}", diff.count(Look::Covered));
        assert!(!diff.too_covered());
        assert_eq!(compare(&r.seen(&m, &whole, 1000).unwrap(), &drawn.picture, None).count(Look::Covered), 0, "nothing was drawn yet");
        // A video that leaves the drawings out has nothing to hide.
        let clean = Manifest { video: crate::model::Video { overlay: Overlay::Excluded, ..m.video.clone() }, ..m.clone() };
        assert_eq!(compare(&r.seen(&clean, &whole, 14_700).unwrap(), &drawn.picture, None).count(Look::Covered), 0);
    }

    #[test]
    fn a_still_of_rgb_rows_is_a_picture() {
        let p = from_rgb(2, 1, &[255, 0, 0, 0, 0, 255]).unwrap();
        assert_eq!((p.pixel(0, 0).unwrap().red(), p.pixel(1, 0).unwrap().blue(), p.pixel(1, 0).unwrap().alpha()), (255, 255, 255));
        assert!(from_rgb(2, 2, &[0; 6]).is_none());
    }
}
