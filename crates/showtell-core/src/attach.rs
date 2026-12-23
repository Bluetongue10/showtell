use std::collections::HashMap;

use crate::align::Alignment;
use crate::import::{Cue, Imported};
use crate::model::{Granularity, Origin, Segment, Speaker, SpeakerSource, TrackId, Transcript, TranscriptTrack, UsedFor};

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn overlap(a: (i64, i64), b: (i64, i64)) -> i64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0)
}

/// Adds the import's speakers, returning a map from cue speaker name to speaker id.
fn add_speakers(t: &mut Transcript, cues: &[Cue]) -> HashMap<String, String> {
    let mut ids = HashMap::new();
    for name in cues.iter().filter_map(|c| c.speaker.as_deref()) {
        if ids.contains_key(name) {
            continue;
        }
        if let Some(s) = t.speakers.iter().find(|s| s.source == SpeakerSource::Import && s.label == name) {
            ids.insert(name.to_owned(), s.id.clone());
            continue;
        }
        let base = match slug(name) {
            s if s.is_empty() => "speaker".to_owned(),
            s => s,
        };
        let mut id = base.clone();
        let mut n = 2;
        while t.speakers.iter().any(|s| s.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        t.speakers.push(Speaker { id: id.clone(), label: name.to_owned(), source: SpeakerSource::Import });
        ids.insert(name.to_owned(), id);
    }
    ids
}

fn ensure_call_speaker(t: &mut Transcript) {
    if !t.speakers.iter().any(|s| s.id == "call") {
        t.speakers.push(Speaker { id: "call".into(), label: "Call".into(), source: SpeakerSource::System });
    }
}

/// Applies an aligned import: names CALL segments when on-device words exist, otherwise the
/// shifted cues become the transcript.
pub fn apply_import(t: &mut Transcript, imp: &Imported, al: &Alignment, import_file: &str) {
    let cues: Vec<Cue> = imp
        .cues
        .iter()
        .map(|c| Cue { start_ms: (c.start_ms + al.offset_ms).max(0), end_ms: (c.end_ms + al.offset_ms).max(0), ..c.clone() })
        .collect();
    let ids = add_speakers(t, &cues);
    let speaker_of = |c: &Cue| c.speaker.as_ref().and_then(|n| ids.get(n)).cloned();
    let used_for = if t.words.is_empty() {
        // The import is the only transcript, so it is the only word on the language.
        t.language = imp.language.clone().unwrap_or_else(|| "und".into());
        t.granularity = Granularity::Cue;
        t.segments = cues
            .iter()
            .map(|c| Segment {
                start_ms: c.start_ms as u64,
                end_ms: c.end_ms.max(c.start_ms) as u64,
                track: TrackId::Import,
                speaker: speaker_of(c).unwrap_or_else(|| "call".into()),
                text: c.text.clone(),
                words: None,
            })
            .collect();
        t.segments.sort_by_key(|s| s.start_ms);
        if t.segments.iter().any(|s| s.speaker == "call") {
            ensure_call_speaker(t);
        }
        UsedFor::Text
    } else {
        for seg in t.segments.iter_mut().filter(|s| s.track == TrackId::System) {
            let span = (seg.start_ms as i64, seg.end_ms as i64);
            let best = cues
                .iter()
                .map(|c| (overlap(span, (c.start_ms, c.end_ms)), c))
                .filter(|(o, _)| *o > 0)
                .max_by_key(|(o, _)| *o);
            let Some(id) = best.and_then(|(_, c)| speaker_of(c)) else { continue };
            seg.speaker = id.clone();
            if let Some([a, b]) = seg.words {
                for w in t.words.iter_mut().take(b as usize + 1).skip(a as usize) {
                    w.speaker = id.clone();
                }
            }
        }
        UsedFor::Speakers
    };
    t.tracks.retain(|tr| tr.id != TrackId::Import);
    t.tracks.push(TranscriptTrack {
        id: TrackId::Import,
        origin: Origin::Import,
        audio: None,
        engine: None,
        model: None,
        file: Some(import_file.to_owned()),
        used_for: Some(used_for),
    });
    let used: std::collections::HashSet<String> =
        t.segments.iter().map(|s| s.speaker.clone()).chain(t.words.iter().map(|w| w.speaker.clone())).collect();
    t.speakers.retain(|s| s.source == SpeakerSource::Mic || used.contains(&s.id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Confidence;

    fn imp() -> Imported {
        Imported {
            format: "vtt-zoom".into(),
            cues: vec![
                Cue { start_ms: 0, end_ms: 2000, speaker: Some("Priya Shah".into()), text: "hello there".into() },
                Cue { start_ms: 2000, end_ms: 4000, speaker: Some("Sam".into()), text: "hi".into() },
            ],
            language: Some("de".into()),
        }
    }
    const AL: Alignment = Alignment { offset_ms: 1000, matched_words: 3, total_words: 3, confidence: Confidence::High };

    #[test]
    fn cues_become_segments_without_words() {
        let mut t = Transcript::empty("en");
        apply_import(&mut t, &imp(), &AL, "imports/x.vtt");
        assert_eq!(t.granularity, Granularity::Cue);
        assert_eq!(t.segments.len(), 2);
        assert_eq!((t.segments[0].start_ms, t.segments[0].speaker.as_str()), (1000, "priya-shah"));
        assert_eq!(t.tracks[0].used_for, Some(UsedFor::Text));
        assert_eq!(t.language, "de", "the file says what language it is in");
        assert_eq!(t.speakers.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Priya Shah", "Sam"]);
    }
}
