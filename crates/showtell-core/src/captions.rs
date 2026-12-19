use std::fmt::Write;

use crate::model::{Ms, Segment, Transcript};

pub const LINE_CHARS: usize = 42;
pub const CUE_LINES: usize = 2;

pub fn vtt_time(ms: Ms) -> String {
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub(crate) struct Tok {
    pub text: String,
    pub start: Ms,
    pub end: Ms,
}

/// The segment's words with their times. A segment without word times has them spread evenly.
pub(crate) fn segment_tokens(t: &Transcript, seg: &Segment) -> Vec<Tok> {
    if let Some(words) = t.segment_words(seg) {
        return words.iter().map(|w| Tok { text: w.text.clone(), start: w.start_ms, end: w.end_ms }).collect();
    }
    let parts: Vec<&str> = seg.text.split_whitespace().collect();
    let n = parts.len().max(1) as u64;
    let span = seg.end_ms.saturating_sub(seg.start_ms);
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| Tok {
            text: (*p).to_owned(),
            start: seg.start_ms + span * i as u64 / n,
            end: seg.start_ms + span * (i as u64 + 1) / n,
        })
        .collect()
}

/// Greedy wrap of tokens into lines of at most `LINE_CHARS`; returns token index ranges per line.
fn wrap(toks: &[Tok]) -> Vec<(usize, usize)> {
    let mut lines = vec![];
    let (mut first, mut len) = (0, 0);
    for (i, t) in toks.iter().enumerate() {
        let w = t.text.chars().count();
        if i > first && len + 1 + w > LINE_CHARS {
            lines.push((first, i));
            first = i;
            len = w;
        } else {
            len += if i > first { 1 + w } else { w };
        }
    }
    if first < toks.len() {
        lines.push((first, toks.len()));
    }
    lines
}

struct Cue<'a> {
    start: Ms,
    end: Ms,
    speaker: &'a str,
    lines: Vec<String>,
}

fn cues(t: &Transcript) -> Vec<Cue<'_>> {
    let mut out = vec![];
    for seg in &t.segments {
        let toks = segment_tokens(t, seg);
        if toks.is_empty() {
            continue;
        }
        let lines = wrap(&toks);
        for chunk in lines.chunks(CUE_LINES) {
            let (a, b) = (chunk[0].0, chunk[chunk.len() - 1].1);
            let start = if a == 0 { seg.start_ms.min(toks[0].start) } else { toks[a].start };
            let end = if b == toks.len() { seg.end_ms.max(toks[b - 1].end) } else { toks[b].start };
            out.push(Cue {
                start,
                end: end.max(start + 1),
                speaker: t.speaker_label(&seg.speaker),
                lines: chunk.iter().map(|&(x, y)| toks[x..y].iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ")).collect(),
            });
        }
    }
    out
}

pub fn render_vtt(t: &Transcript) -> String {
    let mut out = String::from("WEBVTT\n");
    for c in cues(t) {
        let _ = writeln!(out, "\n{} --> {}\n<v {}>{}", vtt_time(c.start), vtt_time(c.end), esc(c.speaker), esc(&c.lines.join("\n")));
    }
    out
}

pub fn render_srt(t: &Transcript) -> String {
    let time = |ms| vtt_time(ms).replace('.', ",");
    let mut out = String::new();
    for (i, c) in cues(t).iter().enumerate() {
        let gap = if i > 0 { "\n" } else { "" };
        let _ = writeln!(out, "{gap}{}\n{} --> {}\n{}: {}", i + 1, time(c.start), time(c.end), c.speaker, c.lines.join("\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Granularity, Segment, Speaker, SpeakerSource, TrackId};

    #[test]
    fn long_segment_splits_into_two_line_cues() {
        let mut t = Transcript::empty("en");
        t.granularity = Granularity::Cue;
        t.speakers.push(Speaker { id: "priya".into(), label: "Priya".into(), source: SpeakerSource::Import });
        let text = "The payment step. When the card form loads, the pay button stays grey and nothing happens at all, even after a reload of the page.";
        t.segments.push(Segment { start_ms: 1000, end_ms: 9000, track: TrackId::Import, speaker: "priya".into(), text: text.into(), words: None });
        let vtt = render_vtt(&t);
        assert!(vtt.starts_with("WEBVTT\n"));
        let cues: Vec<&str> = vtt.split("\n\n").skip(1).collect();
        assert_eq!(cues.len(), 2, "{vtt}");
        for c in &cues {
            let lines: Vec<&str> = c.trim_end().lines().skip(1).collect();
            assert!(lines.len() <= 2);
            assert!(lines[0].starts_with("<v Priya>"));
            assert!(lines[0].trim_start_matches("<v Priya>").chars().count() <= 42);
            assert!(lines.iter().skip(1).all(|l| l.chars().count() <= 42));
        }
        assert!(cues[0].starts_with("00:00:01.000 --> "));
        assert!(cues[1].contains("--> 00:00:09.000"));

        let srt = render_srt(&t);
        assert!(srt.starts_with("1\n00:00:01,000 --> "), "{srt}");
        let back = crate::import::parse_transcript(srt.as_bytes(), "x.srt").unwrap();
        assert_eq!(back.cues.len(), 2);
        assert_eq!(back.cues[0].speaker.as_deref(), Some("Priya"));
        assert_eq!(back.cues[1].end_ms, 9000);
    }
}
