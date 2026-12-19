//! Parts of a transcript: the words in a time range, and where a phrase was said.

use std::collections::HashMap;

use serde::Serialize;

use crate::captions::{segment_tokens, Tok};
use crate::model::{Ms, Segment, Transcript, Word};

/// A silence this long ends a phrase, so a search does not join two separate remarks.
const PHRASE_GAP_MS: Ms = 3000;
/// Words shown on each side of a search hit.
const CONTEXT_WORDS: usize = 8;

/// One thing said, without its word times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub start_ms: Ms,
    pub end_ms: Ms,
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// When the first matching word starts.
    pub t_ms: Ms,
    pub speaker: String,
    /// The matching words with a few either side.
    pub text: String,
}

impl Transcript {
    /// The words of a segment, when it has word times.
    pub fn segment_words(&self, seg: &Segment) -> Option<&[Word]> {
        let [a, b] = seg.words?;
        self.words.get(a as usize..=b as usize).filter(|w| !w.is_empty())
    }

    /// The part between `from` and `to`, cut at word boundaries. A segment without word times is
    /// kept whole when any of it falls inside. An empty `speakers` keeps every speaker.
    pub fn slice(&self, from: Ms, to: Ms, speakers: &[String]) -> Transcript {
        // `start >= from` keeps an item of no length that sits exactly on `from`.
        let inside = |start: Ms, end: Ms| start < to && (end > from || start >= from);
        let mut out = Transcript {
            schema: self.schema.clone(),
            language: self.language.clone(),
            granularity: self.granularity,
            speakers: self.speakers.clone(),
            tracks: self.tracks.clone(),
            segments: vec![],
            words: vec![],
            extra: self.extra.clone(),
        };
        for seg in self.segments.iter().filter(|s| speakers.is_empty() || speakers.contains(&s.speaker)) {
            let Some(words) = self.segment_words(seg) else {
                if inside(seg.start_ms, seg.end_ms) {
                    out.segments.push(Segment { words: None, ..seg.clone() });
                }
                continue;
            };
            let kept: Vec<&Word> = words.iter().filter(|w| inside(w.start_ms, w.end_ms)).collect();
            let (Some(first), Some(last)) = (kept.first(), kept.last()) else { continue };
            let at = out.words.len() as u32;
            out.segments.push(Segment {
                start_ms: first.start_ms,
                end_ms: last.end_ms,
                text: kept.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
                words: Some([at, at + kept.len() as u32 - 1]),
                ..seg.clone()
            });
            out.words.extend(kept.into_iter().cloned());
        }
        out
    }

    pub fn lines(&self) -> Vec<Line> {
        self.segments
            .iter()
            .map(|s| Line { start_ms: s.start_ms, end_ms: s.end_ms, speaker: s.speaker.clone(), text: s.text.trim().to_owned() })
            .collect()
    }

    /// The id of a speaker named by id or by label, in any case.
    pub fn speaker_id(&self, name: &str) -> Option<String> {
        let found = self.speakers.iter().find(|s| s.id.eq_ignore_ascii_case(name) || s.label.to_lowercase() == name.to_lowercase());
        found.map(|s| s.id.clone())
    }

    /// The ids of speakers. `Err` is the first name that nobody here has.
    pub fn speaker_ids<'a>(&self, names: &'a [String]) -> Result<Vec<String>, &'a str> {
        names.iter().map(|n| self.speaker_id(n).ok_or(n.as_str())).collect()
    }

    /// Every place a speaker says `query`, ignoring case and punctuation. The phrase may cross
    /// segments, must start at the start of a word, and may end inside one. Where a script has no
    /// spaces, every character may start a word.
    pub fn find(&self, query: &str, speakers: &[String]) -> Vec<Match> {
        let needle = words_only(query);
        if needle.is_empty() {
            return vec![];
        }
        let free = needle.starts_with(unspaced);

        let mut runs: Vec<(&str, Vec<Tok>)> = vec![];
        let mut current: HashMap<&str, usize> = HashMap::new();
        for seg in self.segments.iter().filter(|s| speakers.is_empty() || speakers.contains(&s.speaker)) {
            for tok in segment_tokens(self, seg) {
                let joins = current.get(seg.speaker.as_str()).copied().filter(|&i| {
                    runs[i].1.last().is_some_and(|prev| tok.start.saturating_sub(prev.end) <= PHRASE_GAP_MS)
                });
                let i = joins.unwrap_or_else(|| {
                    runs.push((&seg.speaker, vec![]));
                    runs.len() - 1
                });
                current.insert(&seg.speaker, i);
                runs[i].1.push(tok);
            }
        }

        let mut out = vec![];
        for (speaker, toks) in &runs {
            let mut hay = String::new();
            let mut starts = vec![];
            for t in toks {
                let w = words_only(&t.text);
                push_word(&mut hay, &w);
                starts.push(hay.len() - w.len());
            }
            let token_at = |byte: usize| starts.partition_point(|&s| s <= byte) - 1;
            let mut from = 0;
            while let Some(byte) = hay[from..].find(&needle).map(|i| from + i) {
                let starts_word = free || hay[..byte].chars().next_back().is_none_or(|c| c == ' ' || unspaced(c));
                from = byte + if starts_word { needle.len() } else { hay[byte..].chars().next().map_or(1, char::len_utf8) };
                if !starts_word {
                    continue;
                }
                let (first, last) = (token_at(byte), token_at(byte + needle.len() - 1));
                let (a, b) = (first.saturating_sub(CONTEXT_WORDS), (last + CONTEXT_WORDS + 1).min(toks.len()));
                let text = toks[a..b].iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
                out.push(Match {
                    t_ms: toks[first].start,
                    speaker: (*speaker).to_owned(),
                    text: format!("{}{text}{}", if a > 0 { "…" } else { "" }, if b < toks.len() { "…" } else { "" }),
                });
            }
        }
        out.sort_by_key(|m| m.t_ms);
        out
    }
}

/// Lowercase words with single spaces between them, and none beside a script that has no spaces.
/// Apostrophes go, so "dont" finds "don't".
pub fn words_only(s: &str) -> String {
    let s: String = s.chars().filter(|c| !matches!(c, '\'' | '’')).flat_map(char::to_lowercase).collect();
    let mut out = String::new();
    s.split(|c: char| !c.is_alphanumeric()).for_each(|w| push_word(&mut out, w));
    out
}

/// A space beside Japanese, Chinese or Thai is a line break or the writer's taste, so it is left out.
fn push_word(text: &mut String, word: &str) {
    let (before, after) = (text.chars().next_back(), word.chars().next());
    if before.zip(after).is_some_and(|(b, a)| !unspaced(b) && !unspaced(a)) {
        text.push(' ');
    }
    text.push_str(word);
}

/// Whether a character belongs to a script that is written without spaces between words.
fn unspaced(c: char) -> bool {
    matches!(c,
        '\u{0e00}'..='\u{0eff}' // Thai and Lao
        | '\u{1000}'..='\u{109f}' // Burmese
        | '\u{1780}'..='\u{17ff}' // Khmer
        | '\u{3005}'..='\u{3007}' // Signs that stand for a Chinese character
        | '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}' // Kana
        | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}') // Chinese characters
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Granularity, Speaker, SpeakerSource, TrackId};
    use crate::segment::{build_segments, SEGMENT_GAP_MS};

    /// `(start_ms, speaker, text)`, each word 200 ms long.
    fn talk(words: &[(Ms, &str, &str)]) -> Transcript {
        let mut t = Transcript::empty("en");
        for (id, label, source) in [("you", "You", SpeakerSource::Mic), ("priya", "Priya N", SpeakerSource::Import)] {
            t.speakers.push(Speaker { id: id.into(), label: label.into(), source });
        }
        t.words = words
            .iter()
            .map(|&(start_ms, speaker, text)| Word {
                start_ms,
                end_ms: start_ms + 200,
                text: text.into(),
                confidence: None,
                track: if speaker == "you" { TrackId::Mic } else { TrackId::System },
                speaker: speaker.into(),
            })
            .collect();
        t.segments = build_segments(&t.words, SEGMENT_GAP_MS);
        t
    }

    fn texts(t: &Transcript) -> Vec<(Ms, Ms, String)> {
        t.lines().into_iter().map(|l| (l.start_ms, l.end_ms, l.text)).collect()
    }

    #[test]
    fn a_slice_cuts_at_words_and_renumbers_them() {
        let t = talk(&[(0, "you", "The"), (200, "you", "pay"), (400, "you", "button"), (600, "you", "stays"), (2000, "priya", "Gray.")]);
        let s = t.slice(200, 500, &[]);
        assert_eq!(texts(&s), [(200, 600, "pay button".to_owned())], "a word that only touches the range at its end is out, one cut by it is in");
        assert_eq!(s.segments[0].words, Some([0, 1]));
        assert_eq!(s.words.len(), 2);

        let all = t.slice(0, Ms::MAX, &[]);
        assert_eq!(texts(&all), texts(&t));
        assert_eq!(all.segments[1].words, Some([4, 4]));

        assert!(t.slice(700, 1900, &["priya".into()]).segments.is_empty());
        assert_eq!(texts(&t.slice(0, Ms::MAX, &["priya".into()])), [(2000, 2200, "Gray.".to_owned())]);
    }

    #[test]
    fn a_slice_keeps_whole_cues_that_have_no_word_times() {
        let mut t = Transcript::empty("en");
        t.granularity = Granularity::Cue;
        for (start_ms, end_ms, text) in [(0, 1000, "one"), (1000, 4000, "two"), (4000, 4000, "three")] {
            t.segments.push(Segment { start_ms, end_ms, track: TrackId::Import, speaker: "priya".into(), text: text.into(), words: None });
        }
        assert_eq!(texts(&t.slice(1500, 2000, &[])), [(1000, 4000, "two".to_owned())]);
        assert_eq!(texts(&t.slice(4000, 5000, &[])), [(4000, 4000, "three".to_owned())]);
        assert_eq!(t.find("two", &[])[0].t_ms, 1000);
    }

    #[test]
    fn find_ignores_case_and_punctuation_and_crosses_segments() {
        // "button" follows a pause that ends the segment, and Priya talks over it.
        let t = talk(&[(0, "you", "Don't"), (200, "you", "press"), (400, "you", "Login,"), (900, "priya", "Okay"), (1500, "you", "button"), (9000, "you", "twice")]);
        assert!(t.segments.len() >= 4);
        let hit = &t.find("login BUTTON", &[])[0];
        assert_eq!((hit.t_ms, hit.speaker.as_str(), hit.text.as_str()), (400, "you", "Don't press Login, button"));
        assert_eq!(t.find("dont", &[]).len(), 1);
        assert_eq!(t.find("log", &[]).len(), 1, "the start of a word matches");
        assert!(t.find("ogin", &[]).is_empty(), "the middle of a word does not");
        assert!(t.find("button twice", &[]).is_empty(), "7 s of silence separates them");
        assert!(t.find("button", &["priya".into()]).is_empty());
        assert!(t.find("?!", &[]).is_empty());
    }

    #[test]
    fn find_looks_inside_text_written_without_spaces() {
        let mut t = Transcript::empty("ja");
        t.granularity = Granularity::Cue;
        let cues = [
            "支払いボタンが灰色のままです",
            // A caption breaks its lines anywhere, and some writers put a space beside Latin letters.
            "次のAPIを呼ぶと支払\nいが終わり、OKボタン",
            "ปุ่มชำระเงินเป็นสีเทา",
            "点击付款按钮 twice",
        ];
        for (i, text) in cues.into_iter().enumerate() {
            let start_ms = i as u64 * 10_000;
            t.segments.push(Segment { start_ms, end_ms: start_ms + 4000, track: TrackId::Import, speaker: "priya".into(), text: text.into(), words: None });
        }
        let cues_with = |query: &str| t.find(query, &[]).iter().map(|m| m.t_ms / 10_000).collect::<Vec<_>>();
        assert_eq!(cues_with("支払い"), [0, 1]);
        assert_eq!(cues_with("ボタン"), [0, 1]);
        assert_eq!(cues_with("灰色のまま。"), [0]);
        assert_eq!(cues_with("支払い ボタン"), [0]);
        assert_eq!(cues_with("終わりok ボタン"), [1]);
        assert_eq!(cues_with("api"), [1], "a Latin word between such characters starts a word");
        assert_eq!(cues_with("API を"), [1]);
        assert_eq!(cues_with("ชำระเงิน"), [2]);
        assert_eq!(cues_with("按钮"), [3]);
        assert_eq!(cues_with("按钮 twi"), [3]);
        assert!(cues_with("pi").is_empty() && cues_with("wice").is_empty(), "the middle of a Latin word still does not match");
        assert!(cues_with("ボタンです").is_empty());
    }

    #[test]
    fn a_part_of_a_word_does_not_hide_the_word_after_it() {
        let t = talk(&[(0, "you", "banana"), (200, "you", "anana")]);
        assert_eq!(t.find("anana", &[])[0].t_ms, 200);
        let t = talk(&[(0, "you", "ha"), (200, "you", "ha"), (400, "you", "ha"), (600, "you", "ha")]);
        assert_eq!(t.find("ha ha", &[]).iter().map(|m| m.t_ms).collect::<Vec<_>>(), [0, 400]);
    }

    #[test]
    fn find_shows_a_few_words_either_side() {
        let words: Vec<String> = (0..30).map(|i| format!("w{i:02}")).collect();
        let t = talk(&words.iter().enumerate().map(|(i, w)| (i as u64 * 200, "you", w.as_str())).collect::<Vec<_>>());
        let hit = &t.find("w15", &[])[0];
        assert_eq!(hit.t_ms, 3000);
        assert!(hit.text.starts_with("…w07 ") && hit.text.ends_with(" w23…"), "{}", hit.text);
    }

    #[test]
    fn speakers_are_named_by_id_or_label() {
        let t = talk(&[]);
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(t.speaker_ids(&names(&["YOU", "priya n"])), Ok(names(&["you", "priya"])));
        assert_eq!(t.speaker_ids(&names(&["sam"])), Err("sam"));
    }
}
