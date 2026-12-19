use crate::model::{Annotation, Frame, FrameReason, Ms, Word};

pub const GROUP_MS: Ms = 3000;
pub const EDGE_MS: Ms = 500;
/// The last part of a stroke reaches the video after the pointer is released, when the draw surface
/// has painted it and the screen was grabbed again. Up to 110 ms was measured, on a 3840x2160
/// display without graphics acceleration.
pub const SETTLE_MS: Ms = 250;
/// Two frames at 30 fps. The picture for a time is the first frame at or after it, so a picture that
/// must come before the end of the video, or before a drawing goes away, is taken this much earlier.
const TWO_FRAMES_MS: Ms = 67;
pub const WORDS_AROUND_MS: Ms = 4000;

/// Inclusive index range of words overlapping `t ± WORDS_AROUND_MS`.
pub fn words_around(words: &[Word], t: Ms) -> Option<[u32; 2]> {
    let (lo, hi) = (t.saturating_sub(WORDS_AROUND_MS), t + WORDS_AROUND_MS);
    let mut idx = words.iter().enumerate().filter(|(_, w)| w.start_ms <= hi && w.end_ms >= lo).map(|(i, _)| i as u32);
    let first = idx.next()?;
    let last = idx.last().unwrap_or(first);
    Some([first, last])
}

/// When the video shows all of `group` finished, before any of it is cleared and before the next
/// drawing starts. `anns` is everything in the recording.
pub fn picture_time(group: &[&Annotation], anns: &[Annotation], duration_ms: Ms) -> Ms {
    let last = group.iter().map(|a| a.t()).max().unwrap_or(0);
    let settled = group.iter().map(|a| a.t() + if a.stroke().is_some() { SETTLE_MS } else { 0 }).max().unwrap_or(0);
    let cleared = group.iter().filter_map(|a| a.stroke()?.t_cleared).map(|t| t.saturating_sub(TWO_FRAMES_MS));
    let next = anns.iter().filter_map(|a| a.stroke()).map(|s| s.t_start).filter(|&t| t > last);
    let limit = cleared.chain(next).min().unwrap_or(Ms::MAX).max(last);
    settled.min(limit).min(duration_ms.saturating_sub(TWO_FRAMES_MS))
}

struct Pick {
    t: Ms,
    reason: FrameReason,
    annotations: Vec<String>,
}

/// The frames a bundle always has: one for each annotation group and mark, the start and the end.
fn fixed_picks(anns: &[Annotation], duration_ms: Ms) -> Vec<Pick> {
    let mut sorted: Vec<&Annotation> = anns.iter().collect();
    sorted.sort_by_key(|a| a.t());
    let mut groups: Vec<Vec<&Annotation>> = vec![];
    for a in sorted {
        match groups.last_mut() {
            Some(g) if a.t() - g[g.len() - 1].t() <= GROUP_MS
                && g.iter().all(|prior| prior.stroke().is_some_and(|s| s.t_cleared.is_none_or(|t| t > a.t()))) => g.push(a),
            _ => groups.push(vec![a]),
        }
    }
    let mut picks: Vec<Pick> = groups
        .into_iter()
        .map(|g| Pick {
            t: picture_time(&g, anns, duration_ms),
            reason: if matches!(g.last(), Some(Annotation::Mark { .. })) { FrameReason::Mark } else { FrameReason::Annotation },
            annotations: g.iter().map(|a| a.id().to_owned()).collect(),
        })
        .collect();
    let from_start = EDGE_MS.min(duration_ms.saturating_sub(TWO_FRAMES_MS));
    let from_end = duration_ms.saturating_sub(EDGE_MS);
    // Under a second, the two cross.
    for (t, reason) in [(from_start.min(from_end), FrameReason::Start), (from_start.max(from_end), FrameReason::End)] {
        if !picks.iter().any(|p| p.t == t) {
            picks.push(Pick { t, reason, annotations: vec![] });
        }
    }
    picks
}

/// When the frames that [`select_frames`] always keeps are taken.
pub fn fixed_times(anns: &[Annotation], duration_ms: Ms) -> Vec<Ms> {
    fixed_picks(anns, duration_ms).iter().map(|p| p.t).collect()
}

/// Thin `changes` to `seats`. Each round drops the change whose neighbours, `fixed`
/// frames included, are closest together, so what stays is spread over the timeline.
fn spread(changes: &[Ms], fixed: &[Ms], seats: usize) -> Vec<Ms> {
    let mut line: Vec<(Ms, bool)> = changes.iter().map(|&t| (t, true)).chain(fixed.iter().map(|&t| (t, false))).collect();
    line.sort_unstable();
    for _ in seats..changes.len() {
        let gap = |i: usize| line[(i + 1).min(line.len() - 1)].0 - line[i.saturating_sub(1)].0;
        let Some(i) = (0..line.len()).filter(|&i| line[i].1).min_by_key(|&i| gap(i)) else { break };
        line.remove(i);
    }
    line.into_iter().filter(|p| p.1).map(|p| p.0).collect()
}

/// The fixed frames, plus the scene changes that still fit under `max`.
pub fn select_frames(anns: &[Annotation], words: &[Word], duration_ms: Ms, scene_changes: &[Ms], max: usize) -> Vec<Frame> {
    let mut picks = fixed_picks(anns, duration_ms);
    let fixed: Vec<Ms> = picks.iter().map(|p| p.t).collect();
    let changes = spread(scene_changes, &fixed, max.saturating_sub(picks.len()));
    picks.extend(changes.into_iter().map(|t| Pick { t, reason: FrameReason::SceneChange, annotations: vec![] }));
    picks.sort_by_key(|p| p.t);
    picks
        .into_iter()
        .enumerate()
        .map(|(i, Pick { t, reason, annotations })| Frame {
            id: format!("f{:02}", i + 1),
            t,
            reason,
            annotations,
            file: format!("frames/f{:02}.png", i + 1),
            clean_file: None,
            words: words_around(words, t),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Stroke;

    fn bx(id: &str, t_end: Ms) -> Annotation {
        Annotation::Box { stroke: Stroke { id: id.into(), t_start: t_end - 300, t_end, t_cleared: None, color: None, bbox: [0, 0, 10, 10] } }
    }

    #[test]
    fn a_mark_never_moves_a_frame_past_clear_or_an_earlier_mark() {
        let mut drawing = bx("a1", 800);
        if let Annotation::Box { stroke } = &mut drawing { stroke.t_cleared = Some(1000); }
        let mark = |id: &str, t| Annotation::Mark { id: id.into(), t, label: None, at: None };
        let frames = select_frames(&[drawing, mark("m1", 1200), mark("m2", 1300)], &[], 3000, &[], 20);
        assert_eq!(frames.iter().filter(|f| !f.annotations.is_empty()).map(|f| f.t).collect::<Vec<_>>(), [933, 1200, 1300]);
    }

    #[test]
    fn groups_and_numbers() {
        let anns = vec![bx("a2", 6000), bx("a1", 5000), Annotation::Mark { id: "m1".into(), t: 20000, label: None, at: None }];
        let f = select_frames(&anns, &[], 30000, &[], 20);
        let got: Vec<(&str, Ms, FrameReason, Vec<String>)> = f.iter().map(|f| (f.id.as_str(), f.t, f.reason, f.annotations.clone())).collect();
        assert_eq!(
            got,
            vec![
                ("f01", 500, FrameReason::Start, vec![]),
                ("f02", 6250, FrameReason::Annotation, vec!["a1".to_string(), "a2".to_string()]),
                ("f03", 20000, FrameReason::Mark, vec!["m1".to_string()]),
                ("f04", 29500, FrameReason::End, vec![]),
            ]
        );
        assert_eq!(f[1].file, "frames/f02.png");
    }

    #[test]
    fn a_drawing_is_pictured_once_it_is_finished_in_the_video() {
        let mark = |t| Annotation::Mark { id: "m".into(), t, label: None, at: None };
        let stroke = |id: &str, t_start, t_end, t_cleared| Annotation::Box { stroke: Stroke { id: id.into(), t_start, t_end, t_cleared, color: None, bbox: [0, 0, 10, 10] } };
        let t = |anns: &[Annotation]| fixed_times(anns, 60_000)[0];
        assert_eq!(t(&[bx("a1", 5000)]), 5250);
        assert_eq!(t(&[stroke("a1", 4700, 5000, Some(5100))]), 5033, "while it is still there");
        assert_eq!(t(&[stroke("a1", 4700, 5000, Some(5020))]), 5000, "never before it was drawn");
        assert_eq!(t(&[stroke("a1", 4700, 5000, None), stroke("a2", 5120, 9000, None)]), 5120, "before the next one starts");
        assert_eq!(t(&[bx("a1", 5000), mark(5040)]), 5250, "a mark right after it waits for it");
        assert_eq!(t(&[bx("a1", 5000), mark(6000)]), 6000, "a mark itself is pictured at once");
    }

    #[test]
    fn no_frame_is_taken_where_the_video_has_none() {
        let mark = Annotation::Mark { id: "m1".into(), t: 5000, label: None, at: None };
        let t = |anns: &[Annotation], duration| select_frames(anns, &[], duration, &[], 20).iter().map(|f| f.t).max().unwrap();
        assert_eq!(t(&[mark], 5000), 4933);
        assert_eq!(t(&[bx("a1", 5000)], 5000), 4933);
        assert_eq!(t(&[], 400), 333, "a recording shorter than its start frame");
    }

    #[test]
    fn the_start_comes_before_the_end_in_the_shortest_recording() {
        use FrameReason as R;
        let of = |duration| reasons(&select_frames(&[], &[], duration, &[], 20));
        assert_eq!(of(1500), [(500, R::Start), (1000, R::End)]);
        assert_eq!(of(1000), [(500, R::Start)]);
        assert_eq!(of(700), [(200, R::Start), (500, R::End)]);
        assert_eq!(of(300), [(0, R::Start), (233, R::End)]);
        assert_eq!(of(40), [(0, R::Start)]);
    }

    fn reasons(frames: &[Frame]) -> Vec<(Ms, FrameReason)> {
        frames.iter().map(|f| (f.t, f.reason)).collect()
    }

    #[test]
    fn scene_changes_take_the_seats_the_fixed_frames_leave() {
        use FrameReason as R;
        let anns = [bx("a1", 5000), Annotation::Mark { id: "m1".into(), t: 20_000, label: None, at: None }];
        let all = [(500, R::Start), (5250, R::Annotation), (9000, R::SceneChange), (15_000, R::SceneChange), (20_000, R::Mark), (29_500, R::End)];
        assert_eq!(reasons(&select_frames(&anns, &[], 30_000, &[9000, 15_000], 20)), all);
        let one_seat = select_frames(&anns, &[], 30_000, &[9000, 15_000], 5);
        assert_eq!(reasons(&one_seat), [all[0], all[1], all[3], all[4], all[5]]);
        assert_eq!(one_seat[2].file, "frames/f03.png");
        let fixed = [all[0], all[1], all[4], all[5]];
        assert_eq!(reasons(&select_frames(&anns, &[], 30_000, &[9000, 15_000], 4)), fixed);
        assert_eq!(reasons(&select_frames(&anns, &[], 30_000, &[9000, 15_000], 1)), fixed, "the cap never drops a fixed frame");
    }

    #[test]
    fn changes_over_the_cap_are_spread_over_the_timeline() {
        let kept = |changes: &[Ms], max| -> Vec<Ms> {
            select_frames(&[], &[], 600_000, changes, max).iter().filter(|f| f.reason == FrameReason::SceneChange).map(|f| f.t).collect()
        };
        // A change every 2 s for ten minutes.
        let steady: Vec<Ms> = (1..299).map(|i| i * 2000).collect();
        let k = kept(&steady, 20);
        assert_eq!(k.len(), 18);
        let all: Vec<Ms> = [vec![500], k, vec![599_500]].concat();
        let gaps: Vec<Ms> = all.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|g| (16_000..=66_000).contains(g)), "{gaps:?}");
        // A burst in the first minute does not push out the rest.
        let burst: Vec<Ms> = (2..60).map(|i| i * 1000).chain([200_000, 350_000, 500_000]).collect();
        let k = kept(&burst, 10);
        assert_eq!((k.len(), &k[k.len() - 3..]), (8, &[200_000, 350_000, 500_000][..]));
    }
}
