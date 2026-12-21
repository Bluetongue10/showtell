//! Which speech model transcribes, where its file lives, and how a user adds their own.
//!
//! The catalog is a table in this file. The user's choice and their own models are in `models.json` in the
//! settings folder, which the CLI and the app both read fresh each time, so neither has to tell the other.
//! A model file is a GGUF that transcribe.cpp loads and that gives word times; nothing else is accepted.

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The model that is used until the user picks another. English only, so nobody has to download 25 languages.
pub const DEFAULT_ID: &str = "parakeet-tdt-0.6b-v2";

/// What a model can transcribe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    English,
    Multilingual,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::English => "English only",
            Scope::Multilingual => "Multilingual",
        }
    }
}

/// A model that ships in the catalog. `url` names a Hugging Face commit, so the bytes cannot change under it,
/// and `sha256` is checked after the download.
pub struct BuiltIn {
    pub id: &'static str,
    pub name: &'static str,
    pub scope: Scope,
    /// What it covers, in words.
    pub languages: &'static str,
    pub size_bytes: u64,
    pub license: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

pub const CATALOG: [BuiltIn; 3] = [
    BuiltIn {
        id: DEFAULT_ID,
        name: "Parakeet TDT 0.6B v2",
        scope: Scope::English,
        languages: "English",
        size_bytes: 729_574_912,
        license: "CC-BY-4.0",
        file: "parakeet-tdt-0.6b-v2-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf/resolve/58239cf6d0ecb0af921e7936c1e5e0a8dba91dbb/parakeet-tdt-0.6b-v2-Q8_0.gguf",
        sha256: "f0d0e99cebb6d3b83f1f7069b82b5d3c2e39a54545b0da039cb4bafd9c4e5caa",
    },
    BuiltIn {
        id: "parakeet-tdt-0.6b-v3",
        name: "Parakeet TDT 0.6B v3",
        scope: Scope::Multilingual,
        languages: "25 European languages",
        size_bytes: 739_508_576,
        license: "CC-BY-4.0",
        file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53/parakeet-tdt-0.6b-v3-Q8_0.gguf",
        sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
    },
    BuiltIn {
        id: "parakeet-tdt_ctc-110m",
        name: "Parakeet TDT-CTC 110M",
        scope: Scope::English,
        languages: "English",
        size_bytes: 135_373_280,
        license: "CC-BY-4.0",
        file: "parakeet-tdt_ctc-110m-Q8_0.gguf",
        url: "https://huggingface.co/handy-computer/parakeet-tdt_ctc-110m-gguf/resolve/1c3f0d5378fdd358905cc410a93ed9e64f52d170/parakeet-tdt_ctc-110m-Q8_0.gguf",
        sha256: "7dd44c74a331d788a4e5f8b16913b3feb29ced22cf5613aad0e0f6cd30516296",
    },
];

pub fn built_in(id: &str) -> Option<&'static BuiltIn> {
    CATALOG.iter().find(|m| m.id == id)
}

/// Where a model a user added comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    /// A file on this computer. showtell reads it where it is and never moves or deletes it.
    Path { path: PathBuf },
    /// A file that showtell downloads, once, into its own models folder.
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },
}

/// A model the user added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Custom {
    pub id: String,
    pub label: String,
    pub scope: Scope,
    /// Free text, such as "German only".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub source: Source,
}

/// `models.json`: the choice and the user's own models.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub selected: Option<String>,
    #[serde(default)]
    pub custom: Vec<Custom>,
}

/// Whether the model's file can be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The file is here.
    Ready,
    /// It is not here yet and is downloaded the first time it is used.
    Download,
    /// A file the user pointed to is gone.
    Missing,
}

/// One row of the model list, as the CLI and the app show it.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub scope: Scope,
    pub builtin: bool,
    pub default: bool,
    pub selected: bool,
    /// What it covers, or the user's note.
    pub languages: String,
    pub license: Option<String>,
    pub size_bytes: Option<u64>,
    /// The URL it downloads from, or the path of the file.
    pub origin: String,
    /// Where the file is, or will be after the download.
    pub path: PathBuf,
    pub status: Status,
}

/// A model ready to load: its id as `transcript.json` records it, its file, and how to get the file if it is absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub id: String,
    pub path: PathBuf,
    pub fetch: Option<Fetch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetch {
    pub url: String,
    pub sha256: Option<String>,
}

/// What the user types to add a model.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewModel {
    /// Taken from the label when absent.
    #[serde(default)]
    pub id: Option<String>,
    pub label: String,
    /// An `https://` URL or the path of a file.
    pub source: String,
    pub scope: Option<Scope>,
    #[serde(default)]
    pub note: Option<String>,
    /// Checked after a download. Only for URLs.
    #[serde(default)]
    pub sha256: Option<String>,
}

/// The models of one user: the settings folder holding `models.json` and the data folder holding the files.
pub struct Models {
    config: PathBuf,
    data: PathBuf,
    path_override: Option<PathBuf>,
}

impl Models {
    /// This user's folders, with `SHOWTELL_MODEL` as an explicit file that wins over every choice.
    pub fn system() -> Self {
        let path_override = std::env::var_os("SHOWTELL_MODEL").filter(|p| !p.is_empty()).map(PathBuf::from);
        Models { config: crate::config_dir(), data: crate::data_dir(), path_override }
    }

    /// Folders of your own, and no override.
    pub fn at(config: impl Into<PathBuf>, data: impl Into<PathBuf>) -> Self {
        Models { config: config.into(), data: data.into(), path_override: None }
    }

    pub fn with_override(mut self, path: Option<OsString>) -> Self {
        self.path_override = path.map(PathBuf::from);
        self
    }

    pub fn override_path(&self) -> Option<&Path> {
        self.path_override.as_deref()
    }

    pub fn store_path(&self) -> PathBuf {
        self.config.join("models.json")
    }

    pub fn models_dir(&self) -> PathBuf {
        self.data.join("models")
    }

    /// Where downloads of the user's own models go. Only files in here are ever deleted.
    pub fn custom_dir(&self) -> PathBuf {
        self.models_dir().join("custom")
    }

    /// A missing or unreadable file means the defaults, so a damaged one never stops a recording.
    pub fn load(&self) -> Store {
        match std::fs::read(self.store_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                eprintln!("showtell: warning: models.json cannot be read, so the default model applies: {e}");
                Store::default()
            }),
            Err(_) => Store::default(),
        }
    }

    fn save(&self, store: &Store) -> Result<()> {
        let path = self.store_path();
        std::fs::create_dir_all(&self.config)?;
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(store)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// The id that transcribes now: the saved one when it still exists, else the default.
    pub fn selected_id(&self) -> String {
        let store = self.load();
        match store.selected {
            Some(id) if built_in(&id).is_some() || store.custom.iter().any(|c| c.id == id) => id,
            _ => DEFAULT_ID.into(),
        }
    }

    /// The catalog, then the user's models in the order they were added.
    pub fn list(&self) -> Vec<Entry> {
        let store = self.load();
        let selected = self.selected_id();
        let builtin = CATALOG.iter().map(|m| {
            let path = self.models_dir().join(m.file);
            Entry {
                id: m.id.into(),
                name: m.name.into(),
                scope: m.scope,
                builtin: true,
                default: m.id == DEFAULT_ID,
                selected: m.id == selected,
                languages: m.languages.into(),
                license: Some(m.license.into()),
                size_bytes: Some(m.size_bytes),
                origin: m.url.into(),
                status: if path.is_file() { Status::Ready } else { Status::Download },
                path,
            }
        });
        let custom = store.custom.iter().map(|c| {
            let (path, origin) = match &c.source {
                Source::Path { path } => (path.clone(), path.display().to_string()),
                Source::Url { url, .. } => (self.custom_file(&c.id), url.clone()),
            };
            let status = match (path.is_file(), &c.source) {
                (true, _) => Status::Ready,
                (false, Source::Url { .. }) => Status::Download,
                (false, Source::Path { .. }) => Status::Missing,
            };
            Entry {
                id: c.id.clone(),
                name: c.label.clone(),
                scope: c.scope,
                builtin: false,
                default: false,
                selected: c.id == selected,
                languages: c.note.clone().unwrap_or_else(|| if c.scope == Scope::English { "English".into() } else { "Several languages".into() }),
                license: None,
                size_bytes: std::fs::metadata(&path).ok().map(|m| m.len()),
                origin,
                path,
                status,
            }
        });
        builtin.chain(custom).collect()
    }

    fn custom_file(&self, id: &str) -> PathBuf {
        self.custom_dir().join(format!("{id}.gguf"))
    }

    /// What `SHOWTELL_MODEL` or the saved choice means.
    pub fn resolve(&self) -> Result<Resolved> {
        if let Some(path) = &self.path_override {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let id = CATALOG
                .iter()
                .find(|m| m.file == name)
                .map(|m| m.id.to_string())
                .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "custom".into());
            return Ok(Resolved { id, path: path.clone(), fetch: None });
        }
        let id = self.selected_id();
        let entry = self.list().into_iter().find(|e| e.id == id).context("the selected model is not in the list")?;
        let fetch = match built_in(&id) {
            Some(m) => Some(Fetch { url: m.url.into(), sha256: Some(m.sha256.into()) }),
            None => match self.load().custom.iter().find(|c| c.id == id).map(|c| &c.source) {
                Some(Source::Url { url, sha256 }) => Some(Fetch { url: url.clone(), sha256: sha256.clone() }),
                _ => None,
            },
        };
        Ok(Resolved { id, path: entry.path, fetch })
    }

    /// `resolve`, then the download when the file is not there. Nothing else ever goes over the network.
    pub fn ensure(&self) -> Result<Resolved> {
        let r = self.resolve()?;
        if r.path.is_file() {
            return Ok(r);
        }
        match &r.fetch {
            Some(f) => download(f, &r.path)?,
            None if self.path_override.is_some() => bail!("SHOWTELL_MODEL points to {}, which is not a file", r.path.display()),
            None => bail!("the model file {} is gone. Choose another model, or remove this one with `showtell models remove {}`", r.path.display(), r.id),
        }
        Ok(r)
    }

    /// Make `id` the model that transcribes from now on.
    pub fn select(&self, id: &str) -> Result<Entry> {
        let entry = self.list().into_iter().find(|e| e.id == id).with_context(|| format!("no model with the id {id}. `showtell models list` shows them"))?;
        ensure!(entry.status != Status::Missing, "{} is gone, so it cannot be used. Remove it or put the file back", entry.path.display());
        let mut store = self.load();
        store.selected = Some(id.into());
        self.save(&store)?;
        Ok(Entry { selected: true, ..entry })
    }

    /// Add a model of the user's own. It is not selected.
    pub fn add(&self, new: NewModel) -> Result<Entry> {
        let mut store = self.load();
        let label = new.label.trim().to_string();
        ensure!(!label.is_empty(), "give the model a label");
        ensure!(label.chars().count() <= 60 && !label.chars().any(char::is_control), "the label is at most 60 characters, on one line");
        let note = new.note.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
        if let Some(n) = &note {
            ensure!(n.chars().count() <= 120 && !n.chars().any(char::is_control), "the note is at most 120 characters, on one line");
        }
        let taken = |id: &str| built_in(id).is_some() || store.custom.iter().any(|c| c.id == id);
        let id = match new.id.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
            Some(id) => {
                check_id(id)?;
                ensure!(!taken(id), "a model with the id {id} exists already");
                id.to_string()
            }
            None => {
                let base = slug(&label);
                ensure!(!base.is_empty(), "the label has no letters or digits to make an id of. Give one with --id");
                (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| !taken(id)).expect("endless")
            }
        };
        let sha256 = new.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase());
        let source = self.parse_source(new.source.trim(), sha256)?;
        let scope = new.scope.context("say whether the model is English only or multilingual")?;
        let custom = Custom { id: id.clone(), label, scope, note, source };
        store.custom.push(custom);
        self.save(&store)?;
        self.list().into_iter().find(|e| e.id == id).context("the model was saved but is not listed")
    }

    fn parse_source(&self, text: &str, sha256: Option<String>) -> Result<Source> {
        ensure!(!text.is_empty(), "give the model's file or download URL");
        if let Some(sum) = &sha256 {
            ensure!(sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()), "a SHA-256 is 64 hexadecimal digits");
        }
        if text.starts_with("http://") {
            bail!("downloads must use https://, but {text} does not");
        }
        if let Some(rest) = text.strip_prefix("https://") {
            ensure!(!rest.is_empty() && !rest.starts_with('/') && !rest.contains(char::is_whitespace), "{text} is not a URL that can be downloaded");
            return Ok(Source::Url { url: text.into(), sha256 });
        }
        ensure!(sha256.is_none(), "a SHA-256 only applies to a download. showtell reads a file on this computer as it is");
        let path = match text.strip_prefix("~/") {
            Some(rest) => crate::home().join(rest),
            None => PathBuf::from(text),
        };
        ensure!(path.is_absolute(), "{text} is not an absolute path. Start it with / or ~/, or give an https:// URL");
        let meta = std::fs::metadata(&path).with_context(|| format!("{} does not exist", path.display()))?;
        ensure!(meta.is_file(), "{} is not a file", path.display());
        check_magic(&path)?;
        Ok(Source::Path { path })
    }

    /// Take a model of the user's own out of the list. A file that showtell downloaded for it goes too. A file the user
    /// pointed to is never touched, and neither is any file outside showtell's models folder.
    pub fn remove(&self, id: &str) -> Result<Entry> {
        ensure!(built_in(id).is_none(), "{id} comes with showtell and cannot be removed. Choose another model instead");
        let mut store = self.load();
        let at = store.custom.iter().position(|c| c.id == id).with_context(|| format!("no model of yours has the id {id}. `showtell models list` shows them"))?;
        let entry = self.list().into_iter().find(|e| e.id == id).context("not listed")?;
        let custom = store.custom.remove(at);
        if store.selected.as_deref() == Some(id) {
            store.selected = None;
        }
        self.save(&store)?;
        if matches!(custom.source, Source::Url { .. }) {
            let inside = entry.path.parent() == Some(self.custom_dir().as_path());
            let plain = std::fs::symlink_metadata(&entry.path).is_ok_and(|m| m.file_type().is_file());
            if inside && plain {
                let _ = std::fs::remove_file(&entry.path);
            }
        }
        Ok(entry)
    }
}

/// `a-z`, `0-9`, `.`, `_` and `-`, starting with a letter or digit, at most 64 long. The id is a file name too.
fn check_id(id: &str) -> Result<()> {
    let ok = id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    ensure!(ok, "an id is up to 64 characters of a-z, 0-9, . _ and -, starting with a letter or digit: {id:?}");
    ensure!(!id.contains(".."), "an id cannot contain two dots in a row");
    Ok(())
}

fn slug(label: &str) -> String {
    let mut out = String::new();
    for c in label.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if matches!(c, '.' | '_') && !out.is_empty() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(64);
    out.trim_end_matches(['-', '.', '_']).replace("..", ".").to_string()
}

/// A GGUF starts with `GGUF`. This stops a web page or a text file saved under a model's name.
fn check_magic(path: &Path) -> Result<()> {
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .with_context(|| format!("{} cannot be read", path.display()))?;
    ensure!(&head == b"GGUF", "{} is not a GGUF file, the format transcribe.cpp loads", path.display());
    Ok(())
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hash)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Download with curl into `dest.part`, check what came, and move it into place, so a download that stops leaves nothing
/// that looks like a model.
fn download(fetch: &Fetch, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest.parent().context("the model has no folder")?)?;
    let part = dest.with_extension("part");
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "-o", &part.to_string_lossy(), &fetch.url])
        .status()
        .context("curl")?;
    let checked = (|| {
        ensure!(status.success(), "model download failed: {}", fetch.url);
        check_magic(&part)?;
        if let Some(want) = &fetch.sha256 {
            let got = sha256_of(&part)?;
            ensure!(&got == want, "the download of {} is not the file that was expected (SHA-256 {got}, wanted {want})", fetch.url);
        }
        Ok(())
    })();
    if let Err(e) = checked {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Dirs(PathBuf);
    impl Dirs {
        fn new() -> Dirs {
            static N: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().join(format!("showtell-models-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&root).unwrap();
            Dirs(root)
        }
        fn models(&self) -> Models {
            Models::at(self.0.join("config"), self.0.join("data"))
        }
        /// A file that passes for a model.
        fn gguf(&self, name: &str) -> PathBuf {
            let p = self.0.join("mine").join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"GGUF\x03\0\0\0 not really weights").unwrap();
            p
        }
    }
    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn new(label: &str, source: &str, scope: Scope) -> NewModel {
        NewModel { label: label.into(), source: source.into(), scope: Some(scope), ..Default::default() }
    }

    #[test]
    fn the_catalog_defaults_to_an_english_only_model_under_an_open_licence() {
        let d = Dirs::new();
        let m = d.models();
        assert_eq!(m.selected_id(), DEFAULT_ID);
        let list = m.list();
        let chosen: Vec<_> = list.iter().filter(|e| e.selected).collect();
        assert_eq!(chosen.len(), 1);
        assert_eq!((chosen[0].id.as_str(), chosen[0].scope, chosen[0].default), ("parakeet-tdt-0.6b-v2", Scope::English, true));
        assert_eq!(built_in(DEFAULT_ID).unwrap().license, "CC-BY-4.0");
        assert!(list.iter().any(|e| e.id == "parakeet-tdt-0.6b-v3" && e.scope == Scope::Multilingual));
        assert!(list.iter().all(|e| e.status == Status::Download), "nothing is on disk yet");
    }

    #[test]
    fn every_catalog_entry_is_well_formed() {
        let mut ids: Vec<_> = CATALOG.iter().map(|m| m.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), CATALOG.len(), "ids are unique");
        for m in &CATALOG {
            check_id(m.id).unwrap();
            assert!(m.url.starts_with("https://huggingface.co/handy-computer/") && m.url.ends_with(m.file), "{}", m.id);
            assert!(m.url.contains("/resolve/") && !m.url.contains("/resolve/main/"), "{} is pinned to a commit", m.id);
            assert_eq!(m.sha256.len(), 64);
            assert!(m.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(m.size_bytes > 50_000_000 && m.size_bytes < 2_000_000_000, "{} fits a computer with 8 GB of memory", m.id);
            assert!(m.license == "CC-BY-4.0", "{}", m.id);
        }
    }

    #[test]
    fn a_file_is_ready_only_once_it_is_in_the_models_folder() {
        let d = Dirs::new();
        let m = d.models();
        let default = m.list().into_iter().find(|e| e.default).unwrap();
        assert_eq!(default.path, m.models_dir().join("parakeet-tdt-0.6b-v2-Q8_0.gguf"));
        std::fs::create_dir_all(m.models_dir()).unwrap();
        std::fs::write(&default.path, b"GGUF").unwrap();
        assert_eq!(m.list().into_iter().find(|e| e.default).unwrap().status, Status::Ready);
        assert_eq!(m.ensure().unwrap().id, DEFAULT_ID, "a file that is there is not downloaded again");
    }

    #[test]
    fn the_choice_is_saved_and_a_choice_that_is_gone_means_the_default() {
        let d = Dirs::new();
        let m = d.models();
        let e = m.select("parakeet-tdt-0.6b-v3").unwrap();
        assert!(e.selected && e.scope == Scope::Multilingual);
        // Another process reading the same folders sees it.
        assert_eq!(d.models().selected_id(), "parakeet-tdt-0.6b-v3");
        assert_eq!(d.models().resolve().unwrap().id, "parakeet-tdt-0.6b-v3");
        std::fs::write(m.store_path(), r#"{"selected":"deleted-long-ago"}"#).unwrap();
        assert_eq!(m.selected_id(), DEFAULT_ID);
        assert!(m.select("nope").unwrap_err().to_string().contains("no model with the id nope"));
        assert_eq!(m.selected_id(), DEFAULT_ID, "a failed choice changes nothing");
    }

    #[test]
    fn a_models_file_that_cannot_be_read_costs_only_the_choice() {
        let d = Dirs::new();
        let m = d.models();
        std::fs::create_dir_all(&m.config).unwrap();
        for junk in ["", "{", "[]", r#"{"selected":7}"#] {
            std::fs::write(m.store_path(), junk).unwrap();
            assert_eq!(m.selected_id(), DEFAULT_ID, "{junk:?}");
            assert_eq!(m.list().len(), CATALOG.len());
        }
    }

    #[test]
    fn a_local_file_is_added_selected_and_removed_without_touching_the_file() {
        let d = Dirs::new();
        let m = d.models();
        let file = d.gguf("my-voice.gguf");
        let e = m
            .add(NewModel { note: Some("  my own fine-tune ".into()), ..new("My voice", file.to_str().unwrap(), Scope::English) })
            .unwrap();
        assert_eq!((e.id.as_str(), e.name.as_str(), e.scope, e.builtin, e.status), ("my-voice", "My voice", Scope::English, false, Status::Ready));
        assert_eq!(e.languages, "my own fine-tune");
        assert_eq!(m.selected_id(), DEFAULT_ID, "adding does not choose");

        m.select("my-voice").unwrap();
        let r = m.resolve().unwrap();
        assert_eq!((r.id.as_str(), &r.path, r.fetch.is_none()), ("my-voice", &file, true));

        let gone = m.remove("my-voice").unwrap();
        assert_eq!(gone.id, "my-voice");
        assert!(file.is_file(), "the user's file stays");
        assert_eq!(m.selected_id(), DEFAULT_ID, "removing the chosen model goes back to the default");
        assert_eq!(m.list().len(), CATALOG.len());
        assert!(m.load().custom.is_empty());
    }

    #[test]
    fn a_download_is_listed_as_one_to_fetch_and_removing_it_deletes_only_its_own_file() {
        let d = Dirs::new();
        let m = d.models();
        let e = m
            .add(NewModel {
                id: Some("german-v1".into()),
                sha256: Some("AB".repeat(32)),
                note: Some("German only".into()),
                ..new("German", "https://example.com/models/german.gguf", Scope::Multilingual)
            })
            .unwrap();
        assert_eq!(e.status, Status::Download);
        assert_eq!(e.path, m.custom_dir().join("german-v1.gguf"));
        m.select("german-v1").unwrap();
        let r = m.resolve().unwrap();
        assert_eq!(r.fetch, Some(Fetch { url: "https://example.com/models/german.gguf".into(), sha256: Some("ab".repeat(32)) }));

        // The file arrives, and a neighbour that is not showtell's sits beside it.
        std::fs::create_dir_all(m.custom_dir()).unwrap();
        std::fs::write(&e.path, b"GGUF").unwrap();
        let neighbour = m.custom_dir().join("other.gguf");
        std::fs::write(&neighbour, b"GGUF").unwrap();
        assert_eq!(m.list().into_iter().find(|x| x.id == "german-v1").unwrap().status, Status::Ready);
        m.remove("german-v1").unwrap();
        assert!(!e.path.exists() && neighbour.exists());
    }

    #[test]
    fn removing_never_deletes_a_file_outside_the_models_folder() {
        let d = Dirs::new();
        let m = d.models();
        let outside = d.gguf("precious.gguf");
        // A models.json that was edited by hand to make a download land on someone's file.
        let evil = Store {
            selected: None,
            custom: vec![Custom { id: "evil".into(), label: "Evil".into(), scope: Scope::English, note: None, source: Source::Url { url: "https://example.com/x.gguf".into(), sha256: None } }],
        };
        m.save(&evil).unwrap();
        let link = m.custom_dir().join("evil.gguf");
        std::fs::create_dir_all(m.custom_dir()).unwrap();
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        m.remove("evil").unwrap();
        assert!(outside.is_file(), "a link in the models folder is not followed");
    }

    #[test]
    fn built_in_models_cannot_be_removed_and_unknown_ids_say_so() {
        let d = Dirs::new();
        let m = d.models();
        assert!(m.remove(DEFAULT_ID).unwrap_err().to_string().contains("comes with showtell"));
        assert!(m.remove("ghost").unwrap_err().to_string().contains("no model of yours"));
    }

    #[test]
    fn adding_checks_everything_before_it_saves_anything() {
        let d = Dirs::new();
        let m = d.models();
        let good = d.gguf("a.gguf");
        let good = good.to_str().unwrap();
        let text = d.0.join("mine/notes.txt");
        std::fs::write(&text, "hello").unwrap();
        let dir = d.0.join("mine");
        let cases: Vec<(NewModel, &str)> = vec![
            (new("  ", good, Scope::English), "give the model a label"),
            (new("x".repeat(61).as_str(), good, Scope::English), "at most 60"),
            (new("Line\nbreak", good, Scope::English), "at most 60"),
            (new("!!!", good, Scope::English), "no letters or digits"),
            (NewModel { id: Some("Upper".into()), ..new("A", good, Scope::English) }, "an id is up to 64"),
            (NewModel { id: Some("../x".into()), ..new("A", good, Scope::English) }, "an id is up to 64"),
            (NewModel { id: Some(DEFAULT_ID.into()), ..new("A", good, Scope::English) }, "exists already"),
            (NewModel { note: Some("n".repeat(121)), ..new("A", good, Scope::English) }, "note is at most 120"),
            (new("A", "", Scope::English), "file or download URL"),
            (new("A", "http://example.com/m.gguf", Scope::English), "must use https://"),
            (new("A", "https://", Scope::English), "not a URL"),
            (new("A", "https://exa mple.com/m.gguf", Scope::English), "not a URL"),
            (new("A", "relative/m.gguf", Scope::English), "not an absolute path"),
            (new("A", "/no/such/file.gguf", Scope::English), "does not exist"),
            (new("A", dir.to_str().unwrap(), Scope::English), "is not a file"),
            (new("A", text.to_str().unwrap(), Scope::English), "is not a GGUF file"),
            (NewModel { sha256: Some("abc".into()), ..new("A", "https://example.com/m.gguf", Scope::English) }, "64 hexadecimal"),
            (NewModel { sha256: Some("ab".repeat(32)), ..new("A", good, Scope::English) }, "only applies to a download"),
            (NewModel { scope: None, ..new("A", good, Scope::English) }, "English only or multilingual"),
        ];
        for (n, want) in cases {
            let label = format!("{n:?}");
            let err = m.add(n).unwrap_err().to_string();
            assert!(err.contains(want), "{label}: {err}");
        }
        assert!(m.load().custom.is_empty());
        assert!(!m.store_path().exists(), "nothing was saved");
    }

    #[test]
    fn ids_come_from_labels_and_never_repeat() {
        let d = Dirs::new();
        let m = d.models();
        let file = d.gguf("a.gguf");
        let file = file.to_str().unwrap();
        let ids: Vec<_> = ["Café Voice!", "Café Voice!", "  Parakeet TDT 0.6B v2 ", "Parakeet-TDT_CTC-110M"]
            .map(|l| m.add(new(l, file, Scope::Multilingual)).unwrap().id)
            .into();
        assert_eq!(ids, ["caf-voice", "caf-voice-2", "parakeet-tdt-0.6b-v2-2", "parakeet-tdt_ctc-110m-2"]);
        // The same id twice is refused when it was asked for.
        let e = m.add(NewModel { id: Some("caf-voice".into()), ..new("Again", file, Scope::English) }).unwrap_err();
        assert!(e.to_string().contains("exists already"));
    }

    #[test]
    fn a_url_with_a_query_is_kept_whole_and_lands_in_the_models_folder_as_a_gguf() {
        let d = Dirs::new();
        let m = d.models();
        let url = "https://huggingface.co/x/y/resolve/main/model.gguf?download=true";
        assert_eq!(m.parse_source(url, None).unwrap(), Source::Url { url: url.into(), sha256: None });
        assert_eq!(m.custom_file("w"), m.custom_dir().join("w.gguf"));
        // A web page saved as a model, or a Whisper .bin that gives no word times, is not a GGUF.
        let bin = d.0.join("ggml-base.en.bin");
        std::fs::write(&bin, 0x6767_6d6c_u32.to_le_bytes()).unwrap();
        assert!(m.add(new("Base", bin.to_str().unwrap(), Scope::English)).unwrap_err().to_string().contains("is not a GGUF file"));
    }

    #[test]
    fn a_missing_local_file_cannot_be_chosen_and_says_so() {
        let d = Dirs::new();
        let m = d.models();
        let file = d.gguf("gone.gguf");
        m.add(new("Gone", file.to_str().unwrap(), Scope::English)).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(m.list().last().unwrap().status, Status::Missing);
        assert!(m.select("gone").unwrap_err().to_string().contains("is gone"));
    }

    #[test]
    fn showtell_model_is_an_explicit_file_that_wins_and_is_recorded_honestly() {
        let d = Dirs::new();
        let file = d.gguf("anything.gguf");
        let m = d.models().with_override(Some(file.clone().into()));
        m.select("parakeet-tdt_ctc-110m").unwrap();
        let r = m.ensure().unwrap();
        assert_eq!((r.id.as_str(), &r.path, r.fetch.is_none()), ("anything", &file, true));
        // A file with a catalog name is that catalog model.
        let named = d.gguf("parakeet-tdt-0.6b-v3-Q8_0.gguf");
        assert_eq!(d.models().with_override(Some(named.into())).resolve().unwrap().id, "parakeet-tdt-0.6b-v3");
        // The list still shows the saved choice, and a missing file is an error, not a download.
        assert!(m.list().iter().any(|e| e.id == "parakeet-tdt_ctc-110m" && e.selected));
        let missing = d.models().with_override(Some(d.0.join("nope.gguf").into()));
        assert!(missing.ensure().unwrap_err().to_string().contains("SHOWTELL_MODEL points to"));
        assert_eq!(m.override_path(), Some(file.as_path()));
    }

    #[test]
    fn a_download_that_is_not_the_expected_file_leaves_nothing_behind() {
        let d = Dirs::new();
        let served = d.gguf("served.gguf");
        let dest = d.0.join("data/models/out.gguf");
        let url = format!("file://{}", served.display());
        let wrong = Fetch { url: url.clone(), sha256: Some("00".repeat(32)) };
        let err = download(&wrong, &dest).unwrap_err().to_string();
        assert!(err.contains("is not the file that was expected"), "{err}");
        assert!(!dest.exists() && !dest.with_extension("part").exists());

        let sum = sha256_of(&served).unwrap();
        download(&Fetch { url, sha256: Some(sum) }, &dest).unwrap();
        assert!(dest.is_file() && !dest.with_extension("part").exists());

        let html = d.0.join("mine/page.html");
        std::fs::write(&html, "<html>sign in</html>").unwrap();
        let err = download(&Fetch { url: format!("file://{}", html.display()), sha256: None }, &d.0.join("data/models/html.gguf")).unwrap_err();
        assert!(err.to_string().contains("is not a GGUF file"), "{err}");
        assert!(!d.0.join("data/models/html.part").exists());
    }

    #[test]
    fn the_store_round_trips_in_a_readable_shape() {
        let store = Store {
            selected: Some("a".into()),
            custom: vec![
                Custom { id: "a".into(), label: "A".into(), scope: Scope::English, note: None, source: Source::Path { path: "/m/a.gguf".into() } },
                Custom { id: "b".into(), label: "B".into(), scope: Scope::Multilingual, note: Some("fr".into()), source: Source::Url { url: "https://h/b.gguf".into(), sha256: None } },
            ],
        };
        let json = serde_json::to_string(&store).unwrap();
        assert_eq!(
            json,
            r#"{"selected":"a","custom":[{"id":"a","label":"A","scope":"english","source":{"kind":"path","path":"/m/a.gguf"}},{"id":"b","label":"B","scope":"multilingual","note":"fr","source":{"kind":"url","url":"https://h/b.gguf"}}]}"#
        );
        assert_eq!(serde_json::from_str::<Store>(&json).unwrap(), store);
    }
}
