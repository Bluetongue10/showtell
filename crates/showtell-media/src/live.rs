//! Live transcript for the overlay. A draft only: the final pass after stop
//! replaces it, and it is never written into the bundle.

use crate::capture::audio_window;
use crate::ffmpeg::rms_db;
use crate::transcribe::{release_freed_memory, Engine, RawWord, Session};
use anyhow::Result;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Each pass transcribes this much of the latest audio.
pub const WINDOW_MS: u64 = 6000;
/// How often a pass starts.
pub const EVERY: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Default)]
pub struct LiveSource {
    pub mic: Option<PathBuf>,
    pub system: Option<PathBuf>,
    /// Bundle ms at which the current segment's audio starts.
    pub seg_offset_ms: u64,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveLine {
    pub t_ms: u64,
    pub speaker: &'static str,
    pub text: String,
    pub draft: String,
}

fn norm(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

pub struct LiveHandle {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Vec<u64>>>,
}

impl Drop for LiveHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl LiveHandle {
    /// Signals the pass to stop without waiting, so a caller holding a lock the
    /// update callback needs cannot deadlock. `done` gets the measured
    /// speech-to-commit latencies in ms once the thread exits.
    pub fn stop(mut self, done: impl FnOnce(Vec<u64>) + Send + 'static) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            std::thread::spawn(move || done(t.join().unwrap_or_default()));
        }
    }
}

/// What a pass needs from the model. Tests stand in for it.
pub trait Transcribe {
    /// Words in 16 kHz mono `pcm`, timed from `offset_ms`.
    fn words(&mut self, pcm: &[f32], offset_ms: u64) -> Result<Vec<RawWord>>;
}

impl Transcribe for Session {
    fn words(&mut self, pcm: &[f32], offset_ms: u64) -> Result<Vec<RawWord>> {
        self.run(pcm, offset_ms)
    }
}

/// Start the live pass. `engine` runs on the pass's own thread, because the model may still be loading, and the pass
/// holds the model until it stops.
pub fn spawn(engine: impl FnOnce() -> Result<Engine> + Send + 'static, src: Arc<Mutex<LiveSource>>, on_update: impl Fn(Vec<LiveLine>) + Send + 'static) -> LiveHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || {
        let session = engine().and_then(|engine| Ok((engine.session()?, engine)));
        let (session, held) = match session {
            Ok(both) => both,
            Err(e) => {
                eprintln!("showtell: no live transcript: {e:#}");
                return vec![];
            }
        };
        let wait = |d: Duration| {
            let until = Instant::now() + d;
            while Instant::now() < until && !flag.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(50));
            }
            !flag.load(Ordering::SeqCst)
        };
        let latencies = run(session, &src, &flag, on_update, wait);
        drop(held);
        // Processing starts now and would add its buffers to the ones this pass freed.
        release_freed_memory();
        latencies
    });
    LiveHandle { stop, thread: Some(thread) }
}

/// A pass every `EVERY` until `wait` says to stop. Returns the speech-to-commit latencies in ms.
fn run(mut model: impl Transcribe, src: &Mutex<LiveSource>, stop: &AtomicBool, on_update: impl Fn(Vec<LiveLine>), mut wait: impl FnMut(Duration) -> bool) -> Vec<u64> {
    let mut latencies = vec![];
    let mut track = Track::default();
    loop {
        let tick = Instant::now();
        let s = src.lock().unwrap().clone();
        if let Some(heard) = pass(&mut model, &mut track, &s) {
            if stop.load(Ordering::SeqCst) {
                return latencies;
            }
            let current = src.lock().unwrap();
            // Paused or resumed during the pass: its words are from a part that ended.
            if !current.paused && current.mic == s.mic {
                drop(current);
                latencies.extend(heard);
                let mut lines = track.lines();
                on_update(lines.split_off(lines.len().saturating_sub(60)));
            }
        }
        if !wait(EVERY.saturating_sub(tick.elapsed())) {
            return latencies;
        }
    }
}

/// One pass over the last `WINDOW_MS` of a mono mix of both inputs. Each word takes the speaker of the input that was
/// louder over its time span. Returns the latencies of the words it committed, or `None` when there was nothing new
/// to hear or the model failed.
fn pass(model: &mut impl Transcribe, track: &mut Track, s: &LiveSource) -> Option<Vec<u64>> {
    if s.paused {
        return None;
    }
    let mic_path = s.mic.as_ref()?;
    if track.path.as_ref() != Some(mic_path) {
        *track = Track { path: Some(mic_path.clone()), committed: std::mem::take(&mut track.committed), ..Track::default() };
    }
    let (audio_ms, mic) = audio_window(mic_path, WINDOW_MS)?;
    if audio_ms <= track.audio_ms {
        return None;
    }
    let system = s.system.as_ref().and_then(|p| audio_window(p, WINDOW_MS)).map(|(_, pcm)| pcm).unwrap_or_default();
    // Both files end now, so their ends line up. Either may hold less than the window.
    let len = mic.len().max(system.len());
    let at_end = |pcm: &[f32], i: usize| (i + pcm.len()).checked_sub(len).map_or(0.0, |j| pcm[j]);
    let mix: Vec<f32> = (0..len).map(|i| (at_end(&mic, i) + at_end(&system, i)).clamp(-1.0, 1.0)).collect();
    let started = Instant::now();
    let end = s.seg_offset_ms + audio_ms;
    let start = end.saturating_sub(len as u64 / 16);
    let words = if rms_db(&mix) < -60.0 {
        vec![]
    } else {
        match model.words(&mix, start) {
            Ok(words) => words,
            Err(e) => {
                eprintln!("live transcription: {e:#}");
                return None;
            }
        }
    };
    let at = |ms: u64| (ms.saturating_sub(start) as usize * 16).min(len);
    let energy = |pcm: &[f32], w: &RawWord| (at(w.start_ms)..at(w.end_ms)).map(|i| at_end(pcm, i).powi(2)).sum::<f32>();
    let heard = words
        .into_iter()
        .map(|word| {
            let speaker = if energy(&system, &word) > energy(&mic, &word) { "call" } else { "you" };
            Heard { word, speaker }
        })
        .collect();
    track.audio_ms = audio_ms;
    Some(track.update(heard, end + started.elapsed().as_millis() as u64))
}

#[derive(Debug, Clone)]
struct Heard {
    word: RawWord,
    speaker: &'static str,
}

#[derive(Default)]
struct Track {
    path: Option<PathBuf>,
    audio_ms: u64,
    previous: Vec<Heard>,
    committed: Vec<Heard>,
}

impl Track {
    /// A word is committed once two passes in a row heard it at the same time.
    fn update(&mut self, words: Vec<Heard>, now: u64) -> Vec<u64> {
        let mut delays = Vec::new();
        for heard in &words {
            let word = &heard.word;
            if let Some(last) = self.committed.last().map(|h| &h.word) {
                if word.start_ms <= last.start_ms || word.start_ms + 100 < last.end_ms {
                    continue;
                }
                if word.start_ms - last.start_ms < 300 && norm(&last.text) == norm(&word.text) {
                    continue;
                }
            }
            if self.previous.iter().any(|p| p.word.start_ms.abs_diff(word.start_ms) < 300 && norm(&p.word.text) == norm(&word.text)) {
                delays.push(now.saturating_sub(word.end_ms));
                self.committed.push(heard.clone());
            }
        }
        self.previous = words;
        delays
    }

    fn lines(&self) -> Vec<LiveLine> {
        let mut out: Vec<LiveLine> = Vec::new();
        let last = self.committed.last().map(|h| &h.word);
        let draft = self.previous.iter().filter(|h| last.is_none_or(|c| h.word.start_ms > c.start_ms && h.word.start_ms >= c.end_ms));
        let mut end = 0;
        for (Heard { word, speaker }, pending) in self.committed.iter().map(|h| (h, false)).chain(draft.map(|h| (h, true))) {
            let new_line = out.last().is_none_or(|line| {
                line.speaker != *speaker || word.start_ms > end + 1200 || word.start_ms > line.t_ms + 5000 || line.text.ends_with(['.', '?', '!'])
            });
            if new_line {
                out.push(LiveLine { t_ms: word.start_ms, speaker, text: String::new(), draft: String::new() });
            }
            let line = out.last_mut().unwrap();
            let text = if pending { &mut line.draft } else { &mut line.text };
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&word.text);
            end = word.end_ms;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 16 kHz mono s16le, as capture writes the live files: a tone where `loud` is true, silence elsewhere.
    fn raw(seconds: &[bool]) -> Vec<u8> {
        seconds
            .iter()
            .flat_map(|&loud| (0..16_000).map(move |i| if loud { ((i as f32 * 0.07).sin() * 12_000.0) as i16 } else { 0 }))
            .flat_map(|s| s.to_le_bytes())
            .collect()
    }

    struct Files(PathBuf);

    impl Files {
        fn new(name: &str) -> Files {
            let dir = std::env::temp_dir().join(format!("showtell-live-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Files(dir)
        }
        fn source(&self) -> LiveSource {
            LiveSource { mic: Some(self.0.join("mic.raw")), system: Some(self.0.join("system.raw")), seg_offset_ms: 0, paused: false }
        }
        /// Capture writes `mic` and `system` seconds to each file.
        fn add(&self, mic: &[bool], system: &[bool]) {
            for (file, seconds) in [("mic.raw", mic), ("system.raw", system)] {
                std::fs::OpenOptions::new().create(true).append(true).open(self.0.join(file)).unwrap().write_all(&raw(seconds)).unwrap();
            }
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Hears `words` wherever they fall in the audio it is given, and notes what it was given.
    #[derive(Default)]
    struct Fake {
        words: Vec<(u64, u64, &'static str)>,
        heard: Vec<(usize, u64, f32, f32)>,
    }

    impl Transcribe for &mut Fake {
        fn words(&mut self, pcm: &[f32], offset_ms: u64) -> Result<Vec<RawWord>> {
            let level = |from_ms: u64| pcm.get((from_ms * 16) as usize..((from_ms + 1000) * 16) as usize).map_or(-120.0, rms_db);
            self.heard.push((pcm.len(), offset_ms, level(0), level(5000)));
            let end = offset_ms + pcm.len() as u64 / 16;
            Ok(self
                .words
                .iter()
                .filter(|(start, stop, _)| *start >= offset_ms && *stop <= end)
                .map(|&(start_ms, end_ms, text)| RawWord { start_ms, end_ms, text: text.into(), confidence: None })
                .collect())
        }
    }

    #[test]
    fn a_pass_hears_the_last_6_s_of_both_inputs_mixed_and_the_louder_one_speaks() {
        let files = Files::new("mix");
        // 8 s: the mic speaks for the first 4 s, the call for the last 4.
        files.add(&[true, true, true, true, false, false, false, false], &[false, false, false, false, true, true, true, true]);
        let mut fake = Fake { words: vec![(2400, 2900, "hello"), (6100, 6500, "checkout")], ..Fake::default() };
        let mut track = Track::default();
        for _ in 0..2 {
            pass(&mut &mut fake, &mut track, &files.source()).unwrap();
            track.audio_ms = 0;
        }
        // 6 s from 2 s to 8 s, with the mic's tone at its start and the call's at its end.
        let (samples, offset, first_s, last_s) = fake.heard[0];
        assert_eq!((samples, offset), (96_000, 2000));
        assert!(first_s > -20.0 && last_s > -20.0, "both inputs are in the mix ({first_s} dB, {last_s} dB)");
        let lines = track.lines();
        let said: Vec<(&str, &str)> = lines.iter().map(|l| (l.speaker, l.text.as_str())).collect();
        assert_eq!(said, [("you", "hello"), ("call", "checkout")]);
    }

    #[test]
    fn a_pass_starts_every_1_5_s_and_a_word_commits_when_two_agree() {
        let files = Files::new("every");
        files.add(&[true, true], &[false, false]);
        let mut fake = Fake { words: vec![(1200, 1600, "Hello."), (3100, 3500, "again")], ..Fake::default() };
        let src = Mutex::new(files.source());
        let (waits, updates) = (std::cell::RefCell::new(vec![]), std::cell::RefCell::new(vec![]));
        let latencies = run(&mut fake, &src, &AtomicBool::new(false), |lines| updates.borrow_mut().push(lines), |d| {
            waits.borrow_mut().push(d);
            // Waiting lets capture write that much more audio.
            files.add(&[true], &[false]);
            files.add(&[true], &[false]);
            waits.borrow().len() < 3
        });
        let waits = waits.into_inner();
        let spec = Duration::from_millis(1500);
        assert!(waits.iter().all(|d| *d > spec - Duration::from_millis(250) && *d <= spec), "{waits:?}");
        assert_eq!(fake.heard.len(), 3);
        // A pass reads at most 6 s, so the third, at 6 s of audio, reads all of it.
        assert_eq!(fake.heard.iter().map(|h| (h.0 / 16, h.1)).collect::<Vec<_>>(), [(2000, 0), (4000, 0), (6000, 0)]);
        let updates = updates.into_inner();
        let shown = |lines: &Vec<LiveLine>| lines.iter().map(|l| format!("{}|{}", l.text, l.draft)).collect::<Vec<_>>().join(" / ");
        assert_eq!(updates.iter().map(shown).collect::<Vec<_>>(), ["|Hello.", "Hello.| / |again", "Hello.| / again|"]);
        assert_eq!(latencies.len(), 2);
    }

    #[test]
    fn a_walkthrough_without_call_audio_is_all_you() {
        let files = Files::new("mic");
        files.add(&[true, true, true], &[]);
        let mut src = files.source();
        src.system = None;
        let mut fake = Fake { words: vec![(500, 900, "one"), (1500, 1900, "two")], ..Fake::default() };
        let mut track = Track::default();
        pass(&mut &mut fake, &mut track, &src).unwrap();
        track.audio_ms = 0;
        pass(&mut &mut fake, &mut track, &src).unwrap();
        assert_eq!(track.lines().iter().map(|l| (l.speaker, l.text.as_str())).collect::<Vec<_>>(), [("you", "one two")]);
    }
}
