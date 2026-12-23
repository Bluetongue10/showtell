use anyhow::{bail, Context};

use crate::model::Transcript;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Imported {
    /// `vtt-zoom`, `vtt-teams`, `vtt`, `srt`, `text`, `showtell-json`.
    pub format: String,
    pub cues: Vec<Cue>,
    /// A language the file declares: the `Language:` header of a WebVTT file, or the `language` of a
    /// showtell `transcript.json`. Absent when it declares none.
    pub language: Option<String>,
}

const LAST_TEXT_CUE_MS: i64 = 5000;

pub fn parse_transcript(bytes: &[u8], filename: &str) -> anyhow::Result<Imported> {
    let s = String::from_utf8_lossy(bytes);
    let s = s.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = s.trim_start();
    if trimmed.starts_with("WEBVTT") {
        return parse_vtt(&s);
    }
    if trimmed.starts_with('{') {
        let t: Transcript = serde_json::from_str(trimmed).with_context(|| format!("{filename}: not a showtell transcript.json"))?;
        return Ok(from_transcript(&t));
    }
    if s.lines().any(|l| l.contains("-->")) {
        let imp = parse_srt(&s)?;
        if !imp.cues.is_empty() {
            return Ok(imp);
        }
    }
    let imp = parse_text(&s);
    if !imp.cues.is_empty() {
        return Ok(imp);
    }
    let head: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).take(3).collect();
    bail!(
        "{filename}: unknown transcript format. Expected WebVTT, SRT, timestamped text or showtell transcript.json. First lines:\n{}",
        head.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
    )
}

/// A language code, unless it says the language is not known.
fn declared(code: &str) -> Option<String> {
    let code = code.trim().to_lowercase();
    (!code.is_empty() && code != "und").then_some(code)
}

/// `Language: de` in the header lines before the first cue.
fn vtt_language(s: &str) -> Option<String> {
    let header = s.lines().take_while(|l| !l.contains("-->"));
    header.filter_map(|l| l.split_once(':')).find(|(key, _)| key.trim().eq_ignore_ascii_case("language")).and_then(|(_, code)| declared(code))
}

fn from_transcript(t: &Transcript) -> Imported {
    let cues = t
        .segments
        .iter()
        .map(|s| Cue {
            start_ms: s.start_ms as i64,
            end_ms: s.end_ms as i64,
            speaker: Some(t.speaker_label(&s.speaker).to_owned()),
            text: s.text.clone(),
        })
        .collect();
    Imported { format: "showtell-json".into(), cues, language: declared(&t.language) }
}

/// `HH:MM:SS.mmm`, `MM:SS.mmm`, with `.` or `,`; fraction optional.
fn parse_ts(s: &str) -> Option<i64> {
    let s = s.trim();
    let (hms, frac) = match s.find(['.', ',']) {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    let parts: Vec<i64> = hms.split(':').map(|p| p.parse::<i64>().ok()).collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [h, m, sec] => h * 3600 + m * 60 + sec,
        [m, sec] => m * 60 + sec,
        _ => return None,
    };
    let ms = if frac.is_empty() {
        0
    } else {
        let f: String = frac.chars().take(3).collect();
        if !f.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        f.parse::<i64>().ok()? * 10i64.pow(3 - f.len() as u32)
    };
    Some(secs * 1000 + ms)
}

fn parse_timing(line: &str) -> Option<(i64, i64)> {
    let (a, b) = line.split_once("-->")?;
    let b = b.split_whitespace().next()?;
    Some((parse_ts(a)?, parse_ts(b)?))
}

/// `Name: text` with a short, name-like prefix.
fn leading_name(text: &str) -> Option<(String, String)> {
    let (name, rest) = text.split_once(": ")?;
    let name = name.trim();
    let words = name.split_whitespace().count();
    let first = name.chars().next()?;
    let ok = (1..=4).contains(&words)
        && name.chars().count() <= 40
        && first.is_alphabetic()
        && !name.contains(['.', ',', '?', '!', '"']);
    ok.then(|| (name.to_owned(), rest.trim().to_owned()))
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ")
}

fn voice_tag(s: &str) -> Option<String> {
    let i = s.find("<v")?;
    let rest = &s[i + 2..];
    let rest = rest.strip_prefix('.').map(|r| r.split_once([' ', '\t']).map(|x| x.1).unwrap_or("")).unwrap_or(rest);
    let end = rest.find('>')?;
    let name = rest[..end].trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn timed_blocks(s: &str) -> Vec<(i64, i64, Vec<&str>)> {
    let mut out = vec![];
    for block in s.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some(i) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let Some((a, b)) = parse_timing(lines[i]) else { continue };
        let text: Vec<&str> = lines[i + 1..].iter().copied().filter(|l| !l.trim().is_empty()).collect();
        if !text.is_empty() {
            out.push((a, b, text));
        }
    }
    out
}

fn parse_vtt(s: &str) -> anyhow::Result<Imported> {
    let (mut voices, mut prefixed) = (0, 0);
    let mut cues = vec![];
    for (a, b, lines) in timed_blocks(s) {
        let raw = lines.join(" ");
        let (speaker, text) = if let Some(v) = voice_tag(&raw) {
            voices += 1;
            (Some(v), strip_tags(&raw).trim().to_owned())
        } else {
            let plain = strip_tags(&raw).trim().to_owned();
            match leading_name(&plain) {
                Some((n, t)) => {
                    prefixed += 1;
                    (Some(n), t)
                }
                None => (None, plain),
            }
        };
        cues.push(Cue { start_ms: a, end_ms: b, speaker, text });
    }
    if cues.is_empty() {
        bail!("WebVTT file has no cues");
    }
    let format = if voices > 0 { "vtt-teams" } else if prefixed > 0 { "vtt-zoom" } else { "vtt" };
    Ok(Imported { format: format.into(), cues, language: vtt_language(s) })
}

fn parse_srt(s: &str) -> anyhow::Result<Imported> {
    let cues = timed_blocks(s)
        .into_iter()
        .map(|(a, b, lines)| {
            let plain = strip_tags(&lines.join(" ")).trim().to_owned();
            let (speaker, text) = match leading_name(&plain) {
                Some((n, t)) => (Some(n), t),
                None => (None, plain),
            };
            Cue { start_ms: a, end_ms: b, speaker, text }
        })
        .collect();
    Ok(Imported { format: "srt".into(), cues, language: None })
}

/// `[00:12:03] Name: text`, or a `Name  00:12:03` header followed by text lines.
fn parse_text(s: &str) -> Imported {
    let mut starts: Vec<(i64, Option<String>, String)> = vec![];
    for line in s.lines() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        if let Some(rest) = l.strip_prefix('[') {
            if let Some((ts, body)) = rest.split_once(']') {
                if let Some(t) = parse_ts(ts) {
                    let body = body.trim();
                    let (speaker, text) = match leading_name(body) {
                        Some((n, t)) => (Some(n), t),
                        None => (None, body.to_owned()),
                    };
                    starts.push((t, speaker, text));
                    continue;
                }
            }
        }
        if let Some((name, ts)) = l.rsplit_once(char::is_whitespace) {
            let name = name.trim();
            let header = ts.contains(':') && name.chars().count() <= 40 && name.split_whitespace().count() <= 4;
            if let (Some(t), true) = (parse_ts(ts), header) {
                let speaker = (!name.is_empty()).then(|| name.to_owned());
                starts.push((t, speaker, String::new()));
                continue;
            }
        }
        match starts.last_mut() {
            Some(last) => {
                if !last.2.is_empty() {
                    last.2.push(' ');
                }
                last.2.push_str(l);
            }
            None => return Imported { format: "text".into(), cues: vec![], language: None },
        }
    }
    let n = starts.len();
    let next: Vec<i64> = starts.iter().skip(1).map(|c| c.0).collect();
    let cues = starts
        .into_iter()
        .enumerate()
        .filter(|(_, c)| !c.2.is_empty())
        .map(|(i, (t, speaker, text))| Cue {
            start_ms: t,
            end_ms: if i + 1 < n { next[i].max(t + 1) } else { t + LAST_TEXT_CUE_MS },
            speaker,
            text,
        })
        .collect();
    Imported { format: "text".into(), cues, language: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Imported {
        let path = format!("{}/../../fixtures/transcripts/{name}", env!("CARGO_MANIFEST_DIR"));
        parse_transcript(&std::fs::read(&path).unwrap(), name).unwrap()
    }

    fn speakers(imp: &Imported) -> Vec<String> {
        let mut s: Vec<String> = imp.cues.iter().filter_map(|c| c.speaker.clone()).collect();
        s.sort();
        s.dedup();
        s
    }

    #[test]
    fn zoom_vtt() {
        let imp = fixture("call-2spk.zoom.vtt");
        assert_eq!(imp.format, "vtt-zoom");
        assert_eq!(imp.cues.len(), 12);
        assert_eq!(speakers(&imp), ["Priya", "Sam"]);
        assert_eq!((imp.cues[0].start_ms, imp.cues[0].end_ms), (1000, 6933));
        assert_eq!(imp.cues[0].text, "Thanks for joining. The checkout page is failing for some customers since the release on Monday.");
        assert_eq!(imp.cues[1].speaker.as_deref(), Some("Sam"));
    }

    #[test]
    fn teams_vtt() {
        let imp = fixture("call-2spk.teams.vtt");
        assert_eq!(imp.format, "vtt-teams");
        assert_eq!(imp.cues.len(), 12);
        assert_eq!(speakers(&imp), ["Priya", "Sam"]);
        assert_eq!((imp.cues[0].start_ms, imp.cues[0].end_ms), (1000, 6933));
        assert!(imp.cues[0].text.starts_with("Thanks for joining."));
        assert!(!imp.cues[0].text.contains('<'));
    }

    #[test]
    fn srt() {
        let imp = fixture("call-2spk.srt");
        assert_eq!(imp.format, "srt");
        assert_eq!(imp.cues.len(), 12);
        assert_eq!(speakers(&imp), ["Priya", "Sam"]);
        assert_eq!((imp.cues[0].start_ms, imp.cues[0].end_ms), (1000, 6933));
        assert_eq!(imp.cues[0].speaker.as_deref(), Some("Priya"));
    }

    #[test]
    fn timestamped_text() {
        let imp = fixture("call-2spk.txt");
        assert_eq!(imp.format, "text");
        assert_eq!(imp.cues.len(), 12);
        assert_eq!(speakers(&imp), ["Priya", "Sam"]);
        assert_eq!((imp.cues[0].start_ms, imp.cues[0].end_ms), (1000, 8000));
        let last = imp.cues.last().unwrap();
        assert_eq!(last.end_ms - last.start_ms, 5000);
    }

    #[test]
    fn speaker_header_text() {
        let src = "Priya  00:00:01\nThanks for joining.\nSecond line.\n\nSam  0:08\nI saw the alerts.\n";
        let imp = parse_transcript(src.as_bytes(), "meet.txt").unwrap();
        assert_eq!(imp.format, "text");
        assert_eq!(imp.cues.len(), 2);
        assert_eq!(imp.cues[0], Cue { start_ms: 1000, end_ms: 8000, speaker: Some("Priya".into()), text: "Thanks for joining. Second line.".into() });
        assert_eq!((imp.cues[1].start_ms, imp.cues[1].end_ms), (8000, 13000));
    }

    #[test]
    fn plain_srt_without_speakers() {
        let imp = fixture("demo.srt");
        assert_eq!(imp.format, "srt");
        assert!(imp.cues.iter().all(|c| c.speaker.is_none()));
        assert_eq!((imp.cues[0].start_ms, imp.cues[0].end_ms), (1000, 3522));
    }

    #[test]
    fn unknown_format_quotes_first_lines() {
        let err = parse_transcript(b"hello\nworld\nthird\nfourth\n", "x.doc").unwrap_err().to_string();
        assert!(err.contains("hello") && err.contains("world") && err.contains("third") && !err.contains("fourth"), "{err}");
    }

    #[test]
    fn a_file_that_declares_its_language_gives_it_and_one_that_does_not_gives_none() {
        let vtt = "WEBVTT\nKind: captions\nLanguage: de-DE\n\n00:00:01.000 --> 00:00:03.000\nHallo zusammen\n";
        assert_eq!(parse_transcript(vtt.as_bytes(), "a.vtt").unwrap().language.as_deref(), Some("de-de"));
        let plain = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nLanguage: not a header\n";
        assert_eq!(parse_transcript(plain.as_bytes(), "b.vtt").unwrap().language, None, "a cue's text is not a header");
        assert_eq!(fixture("demo.srt").language, None);
        let mut t = crate::model::Transcript::empty("fr");
        assert_eq!(from_transcript(&t).language.as_deref(), Some("fr"));
        t.language = "und".into();
        assert_eq!(from_transcript(&t).language, None, "undetermined declares nothing");
    }
}
