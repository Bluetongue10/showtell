use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use crate::models::{Models, Scope};
use transcribe_cpp::{Model, ModelOptions, RunOptions};

pub const ENGINE: &str = "transcribe.cpp 0.6.0";

#[derive(Debug, Clone)]
pub struct RawWord {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub confidence: Option<f32>,
}

/// A loaded model. `model_id` is the one `transcript.json` records.
#[derive(Clone)]
pub struct Engine {
    model: Arc<Model>,
    id: String,
    /// What `transcript.json` says when the model detects no language: `en` for an English-only model,
    /// `und` (undetermined) for one that speaks several.
    fallback_language: &'static str,
}

impl Engine {
    /// The model the user chose, downloaded first when it is not on disk yet.
    pub fn load() -> Result<Self> {
        Self::load_from(&Models::system())
    }

    pub fn load_from(models: &Models) -> Result<Self> {
        let chosen = models.ensure()?;
        let p = &chosen.path;
        // Metal can be missing on virtual Macs; the CPU always works.
        let model = Model::load(p)
            .or_else(|_| Model::load_with(p, &ModelOptions { backend: transcribe_cpp::Backend::Cpu, ..Default::default() }))
            .with_context(|| format!("load {}", p.display()))?;
        // showtell's bundle is word-timed. Whisper in transcribe.cpp 0.6.0 stops at segments, so it is refused here, in words,
        // instead of making a transcript without words.
        let kind = model.capabilities()?.max_timestamp_kind;
        anyhow::ensure!(
            !matches!(kind, transcribe_cpp::TimestampKind::None | transcribe_cpp::TimestampKind::Segment),
            "{} gives no word times (only {kind:?}), and showtell needs them. Parakeet models give word times",
            chosen.id
        );
        let english = models.list().iter().any(|e| e.id == chosen.id && e.scope == Scope::English);
        Ok(Engine { model: Arc::new(model), id: chosen.id, fallback_language: if english { "en" } else { UNDETERMINED } })
    }

    pub fn model_id(&self) -> &str {
        &self.id
    }

    pub fn session(&self) -> Result<Session> {
        Ok(Session { inner: self.model.session()?, ts: self.model.capabilities()?.max_timestamp_kind, spoken: HashMap::new() })
    }

    /// The language to record for audio in which the model detected none.
    pub fn fallback_language(&self) -> &'static str {
        self.fallback_language
    }
}

impl crate::keeper::Shared for Engine {
    fn id(&self) -> &str {
        &self.id
    }

    fn handles(&self) -> usize {
        Arc::strong_count(&self.model)
    }
}

/// Give the memory of finished sessions back to the system. A session's work buffers are tens to hundreds of MB, and
/// glibc keeps freed ones for reuse, so they would stay resident after the session and add to the next one's.
pub fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only returns free memory to the system and leaves every live allocation as it is.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// The language code of a transcript whose language is not known, as BCP 47 has it.
pub const UNDETERMINED: &str = "und";

pub struct Session {
    inner: transcribe_cpp::Session,
    ts: transcribe_cpp::TimestampKind,
    /// Words heard in each language the model reported, over every run of this session.
    spoken: HashMap<String, usize>,
}

const CHUNK_MS: u64 = 60_000;

impl Session {
    /// The language most of the words so far were detected in, such as `de`. `None` when the model
    /// reported none.
    pub fn language(&self) -> Option<String> {
        self.spoken.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0))).map(|(code, _)| code.clone())
    }

    /// Word-timed transcription of 16 kHz mono audio. Long audio is cut into
    /// chunks at the quietest 100 ms near each 60 s boundary.
    pub fn transcribe(&mut self, pcm: &[f32], mut progress: impl FnMut(f32)) -> Result<Vec<RawWord>> {
        let mut out = vec![];
        let mut start = 0usize;
        while start < pcm.len() {
            let end = chunk_end(pcm, start);
            out.extend(self.run(&pcm[start..end], start as u64 / 16)?);
            progress(end as f32 / pcm.len() as f32);
            start = end;
        }
        let total_ms = pcm.len() as u64 / 16;
        for w in &mut out {
            w.end_ms = w.end_ms.min(total_ms);
            w.start_ms = w.start_ms.min(w.end_ms);
        }
        Ok(out)
    }

    pub fn run(&mut self, pcm: &[f32], offset_ms: u64) -> Result<Vec<RawWord>> {
        if pcm.len() < 16_000 / 4 {
            return Ok(vec![]);
        }
        let res = self.inner.run(pcm, &RunOptions { timestamps: self.ts, ..Default::default() })?;
        anyhow::ensure!(!(res.words.is_empty() && !res.text.trim().is_empty()), "the model returned text without word times, and showtell needs them");
        if let Some(code) = res.language.as_deref().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()) {
            *self.spoken.entry(code).or_default() += res.words.len().max(1);
        }
        Ok(res
            .words
            .iter()
            .map(|w| {
                let toks = res.tokens.iter().skip(w.first_token.max(0) as usize).take(w.n_tokens.max(0) as usize);
                let ps: Vec<f32> = toks.map(|t| t.p).collect();
                RawWord {
                    start_ms: offset_ms + w.t0_ms.max(0) as u64,
                    end_ms: offset_ms + w.t1_ms.max(0) as u64,
                    text: w.text.trim().to_string(),
                    confidence: (!ps.is_empty()).then(|| ps.iter().sum::<f32>() / ps.len() as f32),
                }
            })
            .filter(|w| !w.text.is_empty())
            .collect())
    }
}

fn chunk_end(pcm: &[f32], start: usize) -> usize {
    let chunk = (CHUNK_MS * 16) as usize;
    if pcm.len() - start <= chunk + chunk / 4 {
        return pcm.len();
    }
    let win = 1600;
    let lo = start + chunk - 10 * 16_000;
    let hi = start + chunk;
    (lo..hi)
        .step_by(win)
        .min_by(|&a, &b| {
            let e = |i: usize| pcm[i..(i + win).min(pcm.len())].iter().map(|s| s * s).sum::<f32>();
            e(a).total_cmp(&e(b))
        })
        .map(|i| i + win / 2)
        .unwrap_or(hi)
}

pub fn transcribe_file(engine: &Engine, wav: &Path, progress: impl FnMut(f32)) -> Result<Vec<RawWord>> {
    let pcm = crate::ffmpeg::read_wav16k(wav)?;
    engine.session()?.transcribe(&pcm, progress)
}
