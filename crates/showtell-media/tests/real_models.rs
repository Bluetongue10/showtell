//! Every catalog model, loaded by transcribe.cpp and run on the narration fixture. It needs the model files, so it is
//! ignored by default:
//!
//!   XDG_DATA_HOME=/folder/with/showtell/models cargo test -p showtell-media --test real_models -- --ignored --nocapture
//!
//! A catalog model whose file is not in `$XDG_DATA_HOME/showtell/models` is left out and named. The test fails when
//! none is there, or when a model that is there gives no words.

use showtell_media::models::{Models, CATALOG};
use showtell_media::transcribe::{transcribe_file, Engine};
use std::path::Path;

#[test]
#[ignore = "needs the model files"]
fn every_catalog_model_that_is_on_disk_transcribes_the_narration_with_word_times() {
    let models = Models::at(std::env::temp_dir().join("showtell-real-models-config"), showtell_media::data_dir());
    let wav = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/audio/narration.wav");
    let mut ran = 0;
    for m in &CATALOG {
        if !models.models_dir().join(m.file).is_file() {
            eprintln!("{}: not on disk, left out", m.id);
            continue;
        }
        models.select(m.id).unwrap();
        let engine = Engine::load_from(&models).unwrap_or_else(|e| panic!("{}: {e:#}", m.id));
        assert_eq!(engine.model_id(), m.id);
        let began = std::time::Instant::now();
        let words = transcribe_file(&engine, &wav, |_| {}).unwrap_or_else(|e| panic!("{}: {e:#}", m.id));
        let text: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        eprintln!("{}: {} words in {:.1} s: {}", m.id, words.len(), began.elapsed().as_secs_f32(), text.join(" ").chars().take(120).collect::<String>());
        assert!(words.len() > 40, "{}: {} words", m.id, words.len());
        assert!(words.windows(2).all(|w| w[0].start_ms <= w[1].start_ms), "{}: word times go forward", m.id);
        assert!(words.iter().all(|w| w.start_ms <= w.end_ms && w.end_ms <= 21_200), "{}: word times fit the audio", m.id);
        let lower = text.join(" ").to_lowercase();
        assert!(lower.contains("login") && lower.contains("search field"), "{}: {lower}", m.id);
        ran += 1;
    }
    assert!(ran > 0, "no catalog model is on disk");
}

/// transcribe.cpp 0.6.0 gives Whisper segment times only, and showtell's bundle is word-timed, so a Whisper GGUF a user adds
/// is refused when it loads, with the reason. Point `SHOWTELL_TEST_WHISPER` at a Whisper GGUF to run this.
#[test]
#[ignore = "needs a Whisper GGUF"]
fn a_model_without_word_times_is_refused_when_it_loads() {
    let Some(file) = std::env::var_os("SHOWTELL_TEST_WHISPER") else { panic!("set SHOWTELL_TEST_WHISPER to a Whisper GGUF") };
    let models = Models::at(std::env::temp_dir().join("showtell-real-whisper-config"), showtell_media::data_dir()).with_override(Some(file));
    let err = Engine::load_from(&models).err().expect("loading must fail").to_string();
    eprintln!("{err}");
    assert!(err.contains("gives no word times") && err.contains("Segment"), "{err}");
}

/// A computer with nothing on it downloads the default from its pinned URL, and the SHA-256 in the catalog matches. It
/// uses the network and about 730 MB, so it is ignored by default.
#[test]
#[ignore = "downloads the default model"]
fn a_fresh_computer_downloads_the_default_and_its_checksum_matches() {
    let root = std::env::temp_dir().join(format!("showtell-fresh-{}", std::process::id()));
    let models = Models::at(root.join("config"), root.join("data"));
    let began = std::time::Instant::now();
    let chosen = models.ensure().unwrap();
    eprintln!("{} -> {} in {:.0} s", chosen.id, chosen.path.display(), began.elapsed().as_secs_f32());
    assert_eq!(chosen.id, "parakeet-tdt-0.6b-v2");
    assert_eq!(std::fs::metadata(&chosen.path).unwrap().len(), showtell_media::models::built_in("parakeet-tdt-0.6b-v2").unwrap().size_bytes);
    assert!(!chosen.path.with_extension("part").exists());
    let engine = Engine::load_from(&models).unwrap();
    assert_eq!(engine.model_id(), "parakeet-tdt-0.6b-v2");
    std::fs::remove_dir_all(root).unwrap();
}
