//! `get_brief`: what was said, drawn and shown in one answer that stays within a budget of tokens.
//!
//! It is the recording's timeline as `showtell show` prints it, with a block for each drawing
//! request, then pictures in the order that tells an agent the most for the fewest tokens: the
//! close-up of each request, the key frames that show a request, the screen from before each
//! request was drawn, then the other key frames. A recording made before requests were kept gets a
//! close-up cut from the video for each drawing in their place. A picture that would pass the
//! budget is left out and named, so that the agent can ask for it.

use anyhow::Result;
use serde_json::json;

use showtell_core::crop::crop_area;
use showtell_core::keyframes::before_time;
use showtell_core::library::{FrameRow, Recording};
use showtell_core::picture::{scaled, size_within, Encoding};
use showtell_core::readme::{requests, Request};
use showtell_core::{Annotation, BBox, Frame, Manifest, Transcript};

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

/// A picture that may go in the brief. `usize` is the request's number in the timeline.
enum Want<'a> {
    /// The close-up the recording kept of what a request points at.
    CloseUp(usize, &'a Request<'a>),
    /// The screen just before a request was drawn.
    Before(usize, &'a Request<'a>),
    /// A close-up cut from the video, for a recording made before requests were kept.
    Crop(&'a Annotation, BBox),
    /// A key frame, and the request it shows, if any.
    Frame(&'a Frame, Option<usize>),
}

impl Want<'_> {
    fn label(&self) -> String {
        match self {
            Want::CloseUp(n, r) => format!("close-up of request {n} ({})", r.frame.crop_file.as_deref().unwrap_or_default()),
            Want::Before(n, r) => format!("before request {n} ({})", r.frame.before_file.as_deref().unwrap_or_default()),
            Want::Crop(a, _) => format!("crop {}", a.id()),
            Want::Frame(f, _) => format!("frame {}", f.id),
        }
    }

    /// What the picture shows, after its row, when the row alone does not say.
    fn caption(&self) -> Option<String> {
        match self {
            Want::CloseUp(n, _) => Some(format!("Request {n}: the close-up of what was drawn or marked.")),
            Want::Before(n, _) => Some(format!("Request {n}: the screen just before it was drawn.")),
            Want::Frame(_, Some(n)) => Some(format!("Request {n}: the whole frame.")),
            Want::Crop(..) | Want::Frame(_, None) => None,
        }
    }

    /// What the picture costs, without making it: a crop is cut from the video, which takes a while.
    fn tokens(&self, rec: &Recording, max_edge: u32) -> Result<usize> {
        Ok(picture_tokens(match (self, self.kept()) {
            (Want::Crop(_, [_, _, w, h]), _) => scaled([*w, *h].map(|side| u32::try_from(side).unwrap_or(0)), max_edge),
            (_, file) => size_within(&rec.dir.join(file.unwrap_or_default()), max_edge)?.0,
        }))
    }

    /// The file of a picture the recording kept, or `None` for one cut from the video.
    fn kept(&self) -> Option<&str> {
        match self {
            Want::CloseUp(_, r) => r.frame.crop_file.as_deref(),
            Want::Before(_, r) => r.frame.before_file.as_deref(),
            Want::Frame(f, _) => Some(&f.file),
            Want::Crop(..) => None,
        }
    }

    fn row(&self, rec: &Recording, t: &Transcript) -> Result<FrameRow> {
        let path = rec.dir.join(self.kept().unwrap_or_default());
        Ok(match self {
            Want::CloseUp(_, r) => FrameRow { path, clean_path: None, crop: r.frame.crop, ..rec.key_frame_row(r.frame, t) },
            Want::Before(_, r) => FrameRow {
                id: None,
                t_ms: before_time(&r.drawn).unwrap_or(r.frame.t),
                path,
                clean_path: None,
                reason: None,
                crop: None,
                annotations: vec![],
                said: vec![],
            },
            Want::Crop(a, _) => crop_at(rec, Some(&rec.moment(a.id())?), t, false)?,
            Want::Frame(f, _) => rec.key_frame_row(f, t),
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

    let asked = requests(&rec.manifest, &t);
    let (mut pictures, mut shown, mut left_out, mut problem) = (vec![], 0, vec![], None);
    for want in wants(&rec.manifest, &asked) {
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

/// The close-up of every request, the key frames that show one, the screen before each, then the
/// other key frames, each group in time order. Without requests, a close-up cut from the video for
/// every drawing, then the key frames that show a drawing, then the others.
fn wants<'a>(m: &'a Manifest, asked: &'a [Request<'a>]) -> Vec<Want<'a>> {
    let mut frames: Vec<&Frame> = m.frames.iter().collect();
    if asked.is_empty() {
        let mut drawn: Vec<&Annotation> = m.annotations.iter().collect();
        drawn.sort_by_key(|a| a.t());
        frames.sort_by_key(|f| (f.annotations.is_empty(), f.t));
        let crops = drawn.into_iter().filter_map(|a| Some(Want::Crop(a, crop_area(a, &m.video)?)));
        return crops.chain(frames.into_iter().map(|f| Want::Frame(f, None))).collect();
    }
    let numbered = || asked.iter().enumerate().map(|(i, r)| (i + 1, r));
    frames.retain(|f| !asked.iter().any(|r| r.frame.id == f.id));
    frames.sort_by_key(|f| f.t);
    let close_ups = numbered().filter(|(_, r)| r.frame.crop_file.is_some()).map(|(n, r)| Want::CloseUp(n, r));
    let shown = numbered().map(|(n, r)| Want::Frame(r.frame, Some(n)));
    let before = numbered().filter(|(_, r)| r.frame.before_file.is_some()).map(|(n, r)| Want::Before(n, r));
    close_ups.chain(shown).chain(before).chain(frames.into_iter().map(|f| Want::Frame(f, None))).collect()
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
    let mut content = picture(&row, o.max_edge, o.encoding)?;
    if let (Some(caption), Some(about)) = (want.caption(), content[0]["text"].as_str()) {
        content[0]["text"] = format!("{about}\n{caption}").into();
    }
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
