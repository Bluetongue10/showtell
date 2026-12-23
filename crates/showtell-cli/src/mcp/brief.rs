//! `get_brief`: what was said, drawn and shown in one answer that stays within a budget of tokens.
//!
//! It is the recording's timeline as `showtell show` prints it, then pictures in the order that
//! tells an agent the most for the fewest tokens: a close-up of each drawing, then the key frames
//! that show a drawing, then the other key frames. A picture that would pass the budget is left
//! out and named, so that the agent can ask for it.

use anyhow::Result;
use serde_json::json;

use showtell_core::crop::crop_area;
use showtell_core::library::{FrameRow, Recording};
use showtell_core::picture::{scaled, size_within, Encoding};
use showtell_core::{Annotation, BBox, Frame, Transcript};

use super::tools::{picture, text, Content};
use crate::exact_frame::crop_at;
use crate::query::{show_whole, usage};

pub const BUDGET: usize = 8000;
/// Less than this leaves no room for the timeline.
pub const LEAST: usize = 1000;
/// What the answer about the answer takes: its numbers, the left-out names and one problem.
const RESERVED: usize = 330;
/// Names of the pictures that were left out, as many as are listed.
const NAMED: usize = 10;
/// The longest reason that a picture could not be made.
const WHY_BYTES: usize = 300;
const CUT: &str = "\n[Cut to fit budget_tokens. get_transcript has all that was said and get_annotations every drawing.]\n";

pub struct Options {
    pub budget: usize,
    pub max_edge: u32,
    pub encoding: Encoding,
}

/// A picture that may go in the brief.
enum Want<'a> {
    Crop(&'a Annotation, BBox),
    Frame(&'a Frame),
}

impl Want<'_> {
    fn label(&self) -> String {
        match self {
            Want::Crop(a, _) => format!("crop {}", a.id()),
            Want::Frame(f) => format!("frame {}", f.id),
        }
    }

    /// What the picture costs, without making it: a crop is cut from the video, which takes a while.
    fn tokens(&self, rec: &Recording, max_edge: u32) -> Result<usize> {
        Ok(picture_tokens(match self {
            Want::Crop(_, [_, _, w, h]) => scaled([*w, *h].map(|side| u32::try_from(side).unwrap_or(0)), max_edge),
            Want::Frame(f) => size_within(&rec.dir.join(&f.file), max_edge)?.0,
        }))
    }

    fn row(&self, rec: &Recording, t: &Transcript) -> Result<FrameRow> {
        Ok(match self {
            Want::Crop(a, _) => crop_at(rec, Some(&rec.moment(a.id())?), t, false)?,
            Want::Frame(f) => rec.key_frame_row(f, t),
        })
    }
}

pub fn brief(rec: &Recording, o: &Options) -> Result<Content> {
    if o.budget < LEAST {
        return Err(usage(&format!("budget_tokens must be at least {LEAST}")));
    }
    let t = rec.transcript()?;
    let timeline = fit(&show_whole(rec, false)?, o.budget - RESERVED);
    let mut used = text_tokens(&timeline);

    let (mut pictures, mut shown, mut left_out, mut problem) = (vec![], 0, vec![], None);
    for want in wants(rec) {
        let left = (o.budget - RESERVED).saturating_sub(used);
        match make(rec, &t, &want, o, left) {
            Ok(Some((content, cost))) => {
                used += cost;
                shown += 1;
                pictures.extend(content);
            }
            Ok(None) => left_out.push(want.label()),
            Err(e) => {
                left_out.push(format!("{} (failed)", want.label()));
                problem.get_or_insert_with(|| format!("{}: {e:#}", want.label()));
            }
        }
    }

    let more = left_out.len().saturating_sub(NAMED);
    left_out.truncate(NAMED);
    let mut meta = json!({
        "id": rec.manifest.id,
        "budget_tokens": o.budget,
        "estimated_tokens": 0,
        "pictures": shown,
        "left_out": left_out,
        "more_left_out": more,
        "problem": problem.map(|why| cut_bytes(&why, WHY_BYTES)),
    });
    meta["estimated_tokens"] = (used + text_tokens(&meta.to_string())).into();
    let mut out = vec![text(meta.to_string()), text(timeline)];
    out.extend(pictures);
    Ok(out)
}

/// A close-up of every drawing, then the key frames that show a drawing, then the others, each
/// group in time order.
fn wants(rec: &Recording) -> Vec<Want<'_>> {
    let m = &rec.manifest;
    let mut drawn: Vec<&Annotation> = m.annotations.iter().collect();
    drawn.sort_by_key(|a| a.t());
    let mut frames: Vec<&Frame> = m.frames.iter().collect();
    frames.sort_by_key(|f| (f.annotations.is_empty(), f.t));
    let crops = drawn.into_iter().filter_map(|a| Some(Want::Crop(a, crop_area(a, &m.video)?)));
    crops.chain(frames.into_iter().map(Want::Frame)).collect()
}

/// The picture with its row, and its cost in tokens, or `None` if it does not fit in `left`.
fn make(rec: &Recording, t: &Transcript, want: &Want, o: &Options, left: usize) -> Result<Option<(Content, usize)>> {
    if want.tokens(rec, o.max_edge)? > left {
        return Ok(None);
    }
    let mut row = want.row(rec, t)?;
    // The timeline has the words.
    row.said.clear();
    let (size, _) = size_within(&row.path, o.max_edge)?;
    let content = picture(&row, o.max_edge, o.encoding)?;
    let cost = content.iter().filter_map(|c| c["text"].as_str()).map(text_tokens).sum::<usize>() + picture_tokens(size);
    Ok((cost <= left).then_some((content, cost)))
}

/// About four bytes to a token, which is the estimate for text.
fn text_tokens(s: &str) -> usize {
    s.len().div_ceil(4)
}

/// What a picture of this size costs a model: its area over 750.
fn picture_tokens([w, h]: [u32; 2]) -> usize {
    (u64::from(w) * u64::from(h)).div_ceil(750) as usize
}

/// The whole lines at the start of `s` that fit in `tokens`, and a note when some were left out.
fn fit(s: &str, tokens: usize) -> String {
    if text_tokens(s) <= tokens {
        return s.to_owned();
    }
    let room = (tokens * 4).saturating_sub(CUT.len());
    let mut kept = 0;
    for line in s.split_inclusive('\n') {
        if kept + line.len() > room {
            break;
        }
        kept += line.len();
    }
    format!("{}{CUT}", &s[..kept])
}

fn cut_bytes(s: &str, bytes: usize) -> String {
    match s.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&end| end <= bytes).last() {
        Some(end) if end < s.len() => format!("{}…", &s[..end]),
        _ => s.to_owned(),
    }
}
