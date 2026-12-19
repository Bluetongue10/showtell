//! Finds the moments a recorded screen changed, from small greyscale probes of the video
//! taken at a fixed interval.
//!
//! A change counts when it covers about as much of the screen as a dialog, holds still
//! until the next probe, and is not in a spot that keeps moving. That leaves out a
//! blinking cursor, a spinner, a clock and a video in a corner, and it waits for a fade
//! or a scroll to finish. SPEC.md, "Screenshot cadence", states the rule for readers.
//!
//! Where showtell's own windows are in the video, a [`Cover`] leaves their cells out.

use crate::model::Ms;
use std::collections::VecDeque;
use std::ops::Range;

/// A cell is this many UI pixels wide, so a dialog covers as many cells on a 4K monitor
/// at 100% scale as on a laptop.
const CELL_PX: u32 = 12;
/// A cell changed when its grey level moved by more than this. Video compression alone
/// moves a cell by up to 6.
const CHANGED: u8 = 8;
/// A cell holds still when its grey level moves by no more than this until the next probe.
const STEADY: u8 = 4;
/// Changed cells that make a new screen. At 1920x1080 a small dialog on a page of its own
/// colour changed 236 cells and an open menu 165. A cursor, a clock and a spinner together
/// changed 15. At 100 cells a person moving in a corner webcam starts to count.
const ENOUGH_CELLS: usize = 144;
/// A cell that changed this often within `BUSY_WINDOW_MS` is in motion.
const BUSY_CHANGES: u16 = 5;
const BUSY_WINDOW_MS: Ms = 30_000;
/// After this many probes of a screen that never settles, picture it as it is.
const RESTLESS_PROBES: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
}

impl Grid {
    /// `w` x `h` is the size of the recorded screen or window in UI pixels, which are
    /// points on macOS.
    pub fn for_screen(w: u32, h: u32) -> Grid {
        let (w, h) = (w.max(1), h.max(1));
        let long = w.max(h);
        let cells = (long / CELL_PX).clamp(40, 320);
        let side = |px: u32| ((px as f64 * cells as f64 / long as f64).round() as usize).max(1);
        Grid { cols: side(w), rows: side(h) }
    }

    /// For a video whose UI scale is unknown. A long edge over 1920 px is most often a
    /// HiDPI capture.
    pub fn for_video(w: u32, h: u32) -> Grid {
        let k = (1920.0 / w.max(h).max(1) as f64).min(1.0);
        Grid::for_screen((w as f64 * k) as u32, (h as f64 * k) as u32)
    }

    /// Leaves out the cells that a window at `area` touches, from `from` to `to`. Both `area` and
    /// the recorded `screen` are `[x, y, width, height]` on the same desktop. The cells around the
    /// window are left out too, for its shadow and for the blur of the compressed video.
    pub fn cover(self, area: [i32; 4], screen: [i32; 4], (from, to): (Ms, Ms)) -> Cover {
        let span = |at: i32, len: i32, screen_at: i32, screen_len: i32, cells: usize| {
            let per_px = cells as f64 / screen_len.max(1) as f64;
            let cell = |px: i32| (px - screen_at) as f64 * per_px;
            let first = (cell(at).floor() - 1.0).clamp(0.0, cells as f64) as usize;
            let last = (cell(at + len).ceil() + 1.0).clamp(0.0, cells as f64) as usize;
            first..last
        };
        Cover { from, to, cols: span(area[0], area[2], screen[0], screen[2], self.cols), rows: span(area[1], area[3], screen[1], screen[3], self.rows) }
    }

    pub fn cells(self) -> usize {
        self.cols * self.rows
    }

    /// A small window has few cells, so there a smaller count is a new screen.
    fn enough(self) -> usize {
        ENOUGH_CELLS.min(self.cells() / 40).max(1)
    }

    /// Whether the cells touch a third of the screen when it is cut into 16 x 9 tiles.
    fn is_wide(self, cell: impl Fn(usize) -> bool) -> bool {
        let (across, down) = (self.cols.min(16), self.rows.min(9));
        let mut touched = vec![false; across * down];
        for i in (0..self.cells()).filter(|&i| cell(i)) {
            touched[(i / self.cols * down / self.rows) * across + i % self.cols * across / self.cols] = true;
        }
        touched.iter().filter(|t| **t).count() * 3 >= touched.len()
    }
}

/// A block of cells that does not show the user's screen for a while. What was under it is
/// compared with its last picture once the cover is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    pub from: Ms,
    pub to: Ms,
    pub cols: Range<usize>,
    pub rows: Range<usize>,
}

/// Feed it every probe in order with [`push`](Self::push), then take the changes.
pub struct SceneDetector {
    grid: Grid,
    interval_ms: Ms,
    covers: Vec<Cover>,
    /// The key frames already picked for other reasons, in order: when each is taken, and its cells.
    pictured: Vec<(Ms, Vec<u8>)>,
    /// The last picture. A covered cell keeps what it showed before.
    last_picture: Vec<u8>,
    /// Which cells have shown the user's screen so far.
    seen: Vec<bool>,
    /// Each cell's grey level when it last changed.
    level: Vec<u8>,
    /// Which cells changed at each recent probe, and how often each did in total.
    recent: VecDeque<Vec<bool>>,
    change_count: Vec<u16>,
    restless: u32,
    /// The newest probe, which waits for the next one to show whether it holds.
    waiting: Option<(Ms, Vec<u8>)>,
    changes: Vec<Ms>,
}

impl SceneDetector {
    /// `pictured` holds the key frames already picked for other reasons: when each is taken, and its
    /// picture in cells.
    pub fn new(grid: Grid, interval_ms: Ms, mut pictured: Vec<(Ms, Vec<u8>)>, covers: Vec<Cover>) -> Self {
        assert!(pictured.iter().all(|(_, cells)| cells.len() == grid.cells()), "a picture matches its grid");
        pictured.sort_unstable_by_key(|(t, _)| *t);
        SceneDetector {
            grid,
            interval_ms,
            covers,
            pictured,
            last_picture: vec![],
            seen: vec![false; grid.cells()],
            level: vec![],
            recent: VecDeque::new(),
            change_count: vec![0; grid.cells()],
            restless: 0,
            waiting: None,
            changes: vec![],
        }
    }

    /// `probe` holds `grid.cells()` grey levels, row by row.
    pub fn push(&mut self, probe: &[u8]) {
        assert_eq!(probe.len(), self.grid.cells(), "a probe matches its grid");
        let t = match self.waiting.take() {
            None => {
                self.last_picture = probe.to_vec();
                self.level = probe.to_vec();
                0
            }
            Some((t, now)) => {
                self.judge(t, &now, probe);
                t + self.interval_ms
            }
        };
        self.waiting = Some((t, probe.to_vec()));
    }

    /// The times at which a new screen was first seen settled.
    pub fn finish(self) -> Vec<Ms> {
        self.changes
    }

    /// The cells that are covered at any time from `from` to `to`.
    fn covered(&self, from: Ms, to: Ms) -> Vec<bool> {
        let mut covered = vec![false; self.grid.cells()];
        for c in self.covers.iter().filter(|c| c.from <= to && from <= c.to) {
            for row in c.rows.clone() {
                covered[row * self.grid.cols..][c.cols.clone()].fill(true);
            }
        }
        covered
    }

    fn judge(&mut self, t: Ms, now: &[u8], next: &[u8]) {
        let covered = self.covered(t, t + self.interval_ms);
        for i in (0..now.len()).filter(|&i| !covered[i]) {
            if !std::mem::replace(&mut self.seen[i], true) {
                (self.last_picture[i], self.level[i]) = (now[i], now[i]);
            }
        }
        let holds = |i: usize| now[i].abs_diff(next[i]) <= STEADY;
        let moved: Vec<bool> = (0..now.len()).map(|i| !covered[i] && now[i].abs_diff(self.level[i]) > CHANGED).collect();
        for i in (0..now.len()).filter(|&i| moved[i]) {
            self.level[i] = now[i];
        }
        let moved_count = count(now.len(), |i| moved[i]);
        let page_change = self.grid.is_wide(|i| moved[i]) && count(now.len(), |i| moved[i] && holds(i)) * 5 >= moved_count * 4;
        // Clicking through pages is not motion, however fast it goes.
        self.remember((0..now.len()).map(|i| moved[i] && !(page_change && holds(i))).collect());

        // A key frame taken before the next probe. The screen may have changed since this one, so what
        // counts is what the frame shows.
        let until_next = |p: &&(Ms, Vec<u8>)| (t..=t + self.interval_ms).contains(&p.0);
        if let Some((p, cells)) = self.pictured.iter().rfind(until_next).cloned() {
            self.keep_picture(&cells, &self.covered(p, p));
            self.restless = 0;
            return;
        }
        let differs = |i: usize| !covered[i] && now[i].abs_diff(self.last_picture[i]) > CHANGED;
        let counts = |i: usize| differs(i) && (page_change || self.change_count[i] < BUSY_CHANGES);
        let settled = count(now.len(), |i| counts(i) && holds(i));
        let new_screen = settled >= self.grid.enough() && settled * 2 >= count(now.len(), counts);
        self.restless = if !new_screen && self.grid.is_wide(differs) { self.restless + 1 } else { 0 };
        if new_screen || self.restless == RESTLESS_PROBES {
            self.keep_picture(now, &covered);
            self.restless = 0;
            let after_first = self.pictured.first().is_none_or(|p| p.0 < t);
            let before_last = self.pictured.last().is_none_or(|p| t < p.0);
            if after_first && before_last {
                self.changes.push(t);
            }
        }
    }

    fn keep_picture(&mut self, now: &[u8], covered: &[bool]) {
        for i in (0..now.len()).filter(|&i| !covered[i]) {
            self.last_picture[i] = now[i];
        }
    }

    fn remember(&mut self, moved: Vec<bool>) {
        for (n, m) in self.change_count.iter_mut().zip(&moved) {
            *n += *m as u16;
        }
        self.recent.push_back(moved);
        if self.recent.len() as Ms * self.interval_ms > BUSY_WINDOW_MS {
            for (n, m) in self.change_count.iter_mut().zip(self.recent.pop_front().unwrap_or_default()) {
                *n -= m as u16;
            }
        }
    }
}

fn count(cells: usize, f: impl Fn(usize) -> bool) -> usize {
    (0..cells).filter(|&i| f(i)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLS: usize = 160;
    const HD: Grid = Grid { cols: COLS, rows: 90 };

    /// A page with rows of text, as grey levels. Another `seed` is another page.
    fn page(seed: usize) -> Vec<u8> {
        (0..HD.cells()).map(|i| if i / COLS % 3 == 0 && i % COLS > 20 { 170 + (i * 7 + i / COLS * seed * 13) as u8 % 60 } else { 250 }).collect()
    }

    fn with_rect(mut p: Vec<u8>, [x, y, w, h]: [usize; 4], level: impl Fn(usize) -> u8) -> Vec<u8> {
        for r in y..y + h {
            for c in x..x + w {
                p[r * COLS + c] = level(r * COLS + c);
            }
        }
        p
    }

    /// Grey noise that differs at every probe, like a video playing.
    fn noise(i: usize, probe: usize) -> u8 {
        let x = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (probe as u64 + 1).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        ((x ^ (x >> 31)).wrapping_mul(0x94D0_49BB_1331_11EB) >> 56) as u8
    }

    /// Changes found in one probe every 500 ms, with a start and an end picture.
    fn changes(probes: &[Vec<u8>]) -> Vec<Ms> {
        changes_around(probes, &[500, probes.len() as Ms * 500 - 500])
    }

    fn changes_around(probes: &[Vec<u8>], pictured: &[Ms]) -> Vec<Ms> {
        changes_under(probes, pictured, &[])
    }

    /// The frame at each of `pictured` shows what the probe before it shows.
    fn changes_under(probes: &[Vec<u8>], pictured: &[Ms], covers: &[Cover]) -> Vec<Ms> {
        let shown = |t: Ms| probes[(t as usize / 500).min(probes.len() - 1)].clone();
        changes_beside(probes, pictured.iter().map(|&t| (t, shown(t))).collect(), covers)
    }

    fn changes_beside(probes: &[Vec<u8>], pictured: Vec<(Ms, Vec<u8>)>, covers: &[Cover]) -> Vec<Ms> {
        let mut d = SceneDetector::new(HD, 500, pictured, covers.to_vec());
        probes.iter().for_each(|p| d.push(p));
        d.finish()
    }

    fn held(p: Vec<u8>, probes: usize) -> Vec<Vec<u8>> {
        vec![p; probes]
    }

    #[test]
    fn an_identical_screen_has_no_changes() {
        assert_eq!(changes(&held(page(1), 40)), [] as [Ms; 0]);
    }

    #[test]
    fn a_cursor_a_clock_a_spinner_and_compression_noise_are_not_changes() {
        let probes: Vec<_> = (0..120)
            .map(|n| {
                let mut p: Vec<u8> = page(1).iter().enumerate().map(|(i, v)| v - noise(i, n) % 3).collect();
                p = with_rect(p, [40, 20, 1, 2], |_| if n % 2 == 0 { 250 } else { 120 });
                p = with_rect(p, [145, 1, 7, 2], |i| noise(i, n / 2));
                with_rect(p, [70, 50, 5, 5], |i| noise(i, n))
            })
            .collect();
        assert_eq!(changes(&probes), [] as [Ms; 0]);
    }

    #[test]
    fn a_page_change_a_dialog_and_its_closing_are_changes() {
        let dialog = with_rect(page(2), [60, 35, 35, 13], |i| if i % 3 == 0 { 120 } else { 255 });
        let probes = [held(page(1), 6), held(page(2), 4), held(dialog, 4), held(page(2), 6)].concat();
        assert_eq!(changes(&probes), [3000, 5000, 7000]);
    }

    #[test]
    fn a_video_in_a_corner_stays_out_and_a_page_change_beside_it_does_not() {
        let corner = |p: Vec<u8>, n: usize| with_rect(p, [115, 60, 40, 23], |i| noise(i, n));
        let probes: Vec<_> = (0..120).map(|n| corner(page(if n < 61 { 1 } else { 2 }), n)).collect();
        assert_eq!(changes(&probes), [30_500]);
    }

    #[test]
    fn a_corner_that_changes_every_two_seconds_is_soon_ignored() {
        let probes: Vec<_> = (0..240).map(|n| with_rect(page(1), [115, 60, 40, 23], |i| noise(i, n / 4))).collect();
        let found = changes(&probes);
        assert!(found.iter().all(|&t| t < 15_000), "two minutes of it gave {found:?}");
    }

    #[test]
    fn clicking_through_whole_pages_is_never_taken_for_motion() {
        let probes: Vec<_> = (0..80).map(|n| page(n / 2 + 1)).collect();
        assert_eq!(changes(&probes).len(), 38, "40 pages, the first and the last pictured already");
    }

    #[test]
    fn a_fade_is_pictured_once_when_it_ends() {
        let mix = |k: usize| page(1).iter().map(|v| (*v as usize * (8 - k) / 8 + 30 * k / 8) as u8).collect::<Vec<u8>>();
        let probes = [held(page(1), 5), (1..8).map(mix).collect(), held(mix(8), 8)].concat();
        assert_eq!(changes(&probes), [6000]);
    }

    #[test]
    fn a_screen_that_never_settles_is_pictured_every_twenty_probes() {
        let probes: Vec<_> = (0..90).map(|n| (0..HD.cells()).map(|i| noise(i, n)).collect()).collect();
        assert_eq!(changes(&probes), [10_500, 20_500, 30_500, 40_500]);
    }

    #[test]
    fn a_screen_another_frame_shows_is_not_pictured_again() {
        let probes = [held(page(1), 6), held(page(2), 10), held(page(3), 6)].concat();
        assert_eq!(changes_around(&probes, &[500, 10_500]), [3000, 8000]);
        assert_eq!(changes_around(&probes, &[500, 3200, 10_500]), [8000], "a mark at 3.2 s shows page 2");
        assert_eq!(changes_around(&probes, &[500, 2800, 10_500]), [3000, 8000], "a mark at 2.8 s shows page 1");
    }

    #[test]
    fn a_frame_between_two_probes_counts_for_the_screen_it_shows() {
        let probes = [held(page(1), 6), held(page(2), 10)].concat();
        let with_mark = |t, shows: Vec<u8>| changes_beside(&probes, vec![(500, page(1)), (t, shows), (7_500, page(2))], &[]);
        assert_eq!(with_mark(2_900, page(2)), [] as [Ms; 0], "the screen changed at 2.8 s");
        assert_eq!(with_mark(2_900, page(1)), [3000], "the screen changed at 2.95 s");
        assert_eq!(with_mark(2_900, page(3)), [3000], "page 3 came and went around the mark");
        let half_gone = page(1).iter().zip(page(2)).map(|(a, b)| a / 2 + b / 2).collect();
        assert_eq!(with_mark(2_900, half_gone), [3000], "a fade was under way");
    }

    /// The side panel: 360 px at the right edge of a 1920x1080 screen, from 96 px down.
    const PANEL: [i32; 4] = [1544, 96, 360, 940];
    const SCREEN: [i32; 4] = [0, 0, 1920, 1080];

    /// A live transcript in the panel that gains a line and scrolls every few probes.
    fn with_panel(p: Vec<u8>, n: usize) -> Vec<u8> {
        let lines = n / 5;
        with_rect(p, [129, 8, 29, 78], |i| if (i / COLS + lines * 4) % 4 < 2 { 20 + noise(i % COLS + i / COLS * 1000 + lines * 4000, 1) % 120 } else { 14 })
    }

    #[test]
    fn a_covered_window_is_not_part_of_the_screen() {
        let probes: Vec<_> = (0..240).map(|n| with_panel(page(if n < 80 { 1 } else if n < 160 { 2 } else { 3 }), n)).collect();
        let ends = [500, 119_500];
        let bare = changes_under(&probes, &ends, &[]);
        assert!(bare.len() > 4, "the panel's text alone makes frames: {bare:?}");
        let cover = HD.cover(PANEL, SCREEN, (0, 120_000));
        assert_eq!(changes_under(&probes, &ends, &[cover.clone()]), [40_000, 80_000]);

        // The panel is there from 20 s to 60 s only.
        let shown = |n: usize, p: Vec<u8>| if (40..120).contains(&n) { with_panel(p, n) } else { p };
        let brief = Cover { from: 19_000, to: 61_000, ..cover };
        let probes: Vec<_> = (0..240).map(|n| shown(n, page(1))).collect();
        assert_eq!(changes_under(&probes, &ends, &[brief.clone()]), [] as [Ms; 0], "it comes and goes over a page that stays");
        let probes: Vec<_> = (0..240).map(|n| shown(n, page(if n < 80 { 1 } else { 2 }))).collect();
        assert_eq!(changes_under(&probes, &ends, &[brief]), [40_000, 61_500], "the part of page 2 it hid is new when it goes");
    }

    #[test]
    fn a_page_that_changed_behind_a_full_cover_is_pictured_after_it() {
        let cover = HD.cover(SCREEN, SCREEN, (5_000, 15_000));
        let probes: Vec<_> = (0..60).map(|n| if (12..28).contains(&n) { (0..HD.cells()).map(|i| noise(i, n / 4)).collect() } else { page(if n < 20 { 1 } else { 2 }) }).collect();
        assert_eq!(changes_under(&probes, &[500, 29_500], &[cover]), [15_500]);
    }

    #[test]
    fn a_cover_takes_the_cells_a_window_touches_and_one_more_each_way() {
        let of = |area, screen| { let c = HD.cover(area, screen, (0, 1)); (c.cols, c.rows) };
        assert_eq!(of(PANEL, SCREEN), (127..160, 7..88));
        assert_eq!(of([580, 16, 760, 64], SCREEN), (47..113, 0..8));
        assert_eq!(of([5464, 2256, 360, 940], [3840, 2160, 1920, 1080]), (134..160, 7..88), "a second monitor");
        assert_eq!(of([0, 0, 360, 940], [3840, 0, 1920, 1080]).0, 0..0, "a window on another monitor");
    }

    #[test]
    fn the_grid_follows_the_size_of_the_screen_in_ui_pixels() {
        assert_eq!(Grid::for_screen(1920, 1080), Grid { cols: 160, rows: 90 });
        assert_eq!(Grid::for_screen(3840, 2160), Grid { cols: 320, rows: 180 });
        assert_eq!(Grid::for_screen(1080, 1920), Grid { cols: 90, rows: 160 });
        assert_eq!(Grid::for_screen(200, 100), Grid { cols: 40, rows: 20 });
        assert_eq!(Grid::for_screen(10_000, 10), Grid { cols: 320, rows: 1 });
        assert_eq!(Grid::for_video(3840, 2160), Grid { cols: 160, rows: 90 });
        assert_eq!(Grid::for_video(1280, 720), Grid { cols: 106, rows: 60 });
    }
}
