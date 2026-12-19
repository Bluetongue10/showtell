use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::attach::slug;
use crate::captions::render_vtt;
use crate::library::Recording;
use crate::model::{Manifest, Transcript};
use crate::readme::render_readme;
use crate::validate::contained;

const MAX_SLUG: usize = 48;

/// Holds the recording's id in a folder that has no `manifest.json` yet.
const OWNER_FILE: &str = ".recording-id";

fn dir_stem(local_stamp: &str, title: &str) -> String {
    let mut s = slug(title);
    if s.len() > MAX_SLUG {
        s.truncate(MAX_SLUG);
        while s.ends_with('-') {
            s.pop();
        }
    }
    if s.is_empty() {
        s = "recording".into();
    }
    format!("{local_stamp}_{s}")
}

/// The id of the recording that a bundle folder belongs to.
fn owner(dir: &Path) -> Option<String> {
    match std::fs::read(dir.join("manifest.json")) {
        Ok(manifest) => serde_json::from_slice::<serde_json::Value>(&manifest).ok()?["id"].as_str().map(str::to_owned),
        Err(_) => std::fs::read_to_string(dir.join(OWNER_FILE)).ok(),
    }
}

/// The folder in `library` for the bundle of recording `id`, made if it is not there yet. It is
/// named after the minute and the title, with `-2`, `-3` and so on when another recording has that
/// name. The folder a recording already has is found again, so processing it once more replaces its
/// own bundle and never another one.
pub fn claim_dir(library: &Path, local_stamp: &str, title: &str, id: &str) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(library).with_context(|| format!("creating {}", library.display()))?;
    let stem = dir_stem(local_stamp, title);
    let numbered = |dir: &Path| {
        let rest = dir.file_name()?.to_str()?.strip_prefix(&stem)?.strip_suffix(".showtell")?;
        if rest.is_empty() { Some(1) } else { rest.strip_prefix('-')?.parse::<u32>().ok() }
    };
    let entries = std::fs::read_dir(library).with_context(|| format!("reading {}", library.display()))?;
    if let Some(mine) = entries.flatten().map(|e| e.path()).find(|d| numbered(d).is_some() && owner(d).as_deref() == Some(id)) {
        // It may be a copy that came back from someone else.
        contained(&mine.canonicalize()?)?;
        return Ok(mine);
    }
    for n in 1.. {
        let dir = library.join(if n == 1 { format!("{stem}.showtell") } else { format!("{stem}-{n}.showtell") });
        // Making the folder fails when it exists, so two recordings never get the same one.
        match std::fs::create_dir(&dir) {
            Ok(()) => {
                if let Err(e) = std::fs::write(dir.join(OWNER_FILE), id) {
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(e).with_context(|| format!("writing in {}", dir.display()));
                }
                return Ok(dir);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).with_context(|| format!("creating {}", dir.display())),
        }
    }
    unreachable!("some number is free")
}

/// Takes the pictures an earlier run left out of a bundle folder, before new ones are rendered. The
/// manifest goes first and comes back last, so a run that is cut short never leaves one that names
/// pictures of other moments. Until then the folder still tells which recording it belongs to. A link
/// is removed itself, never what it leads to.
pub fn discard_pictures(dir: &Path, id: &str) -> anyhow::Result<()> {
    std::fs::write(dir.join(OWNER_FILE), id).with_context(|| format!("writing in {}", dir.display()))?;
    let gone = |path: &Path, removed: std::io::Result<()>| match removed {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e).with_context(|| format!("removing {}", path.display())),
        _ => Ok(()),
    };
    for file in ["manifest.json", "README.md", "contact-sheet.png"].map(|name| dir.join(name)) {
        gone(&file, std::fs::remove_file(&file))?;
    }
    for folder in ["frames", ".sheet", ".cache"].map(|name| dir.join(name)) {
        gone(&folder, std::fs::remove_dir_all(&folder))?;
    }
    Ok(())
}

fn write_json<T: serde::Serialize>(path: &Path, v: &T) -> anyhow::Result<()> {
    let mut s = serde_json::to_string_pretty(v)?;
    s.push('\n');
    std::fs::write(path, s).with_context(|| format!("writing {}", path.display()))
}

/// Writes transcript, README, captions, then `manifest.json` last by atomic rename.
pub fn write_bundle_files(dir: &Path, m: &Manifest, t: &Transcript) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    write_json(&dir.join(&m.transcript.file), t)?;
    std::fs::write(dir.join(&m.readme), render_readme(m, t, dir))?;
    std::fs::write(dir.join("captions.vtt"), render_vtt(t))?;
    let tmp = dir.join(".manifest.json.tmp");
    write_json(&tmp, m)?;
    std::fs::rename(&tmp, dir.join("manifest.json")).context("renaming manifest.json into place")?;
    // The manifest has the id from here on.
    let _ = std::fs::remove_file(dir.join(OWNER_FILE));
    Ok(())
}

/// Reads a bundle to change it and write it back. A bundle with a path or a link that leads out of it
/// is refused, because `write_bundle_files` would write there.
pub fn read_bundle(dir: &Path) -> anyhow::Result<(Manifest, Transcript)> {
    let rec = Recording::load(dir)?;
    let t = rec.transcript()?;
    Ok((rec.manifest, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_name() {
        assert_eq!(dir_stem("2026-12-16_2231", "Checkout sync"), "2026-12-16_2231_checkout-sync");
        assert_eq!(dir_stem("2026-12-16_2231", "  !! "), "2026-12-16_2231_recording");
    }

    #[test]
    fn every_recording_gets_a_folder_of_its_own_and_finds_it_again() {
        let lib = std::env::temp_dir().join(format!("showtell-claim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let claim = |title: &str, id: &str| {
            let dir = claim_dir(&lib, "2026-12-16_2231", title, id).unwrap();
            dir.file_name().unwrap().to_str().unwrap().to_owned()
        };
        let finish = |name: &str, id: &str| {
            std::fs::write(lib.join(name).join("manifest.json"), serde_json::json!({ "id": id }).to_string()).unwrap();
            std::fs::remove_file(lib.join(name).join(OWNER_FILE)).unwrap();
        };
        assert_eq!(claim("Sync", "A"), "2026-12-16_2231_sync.showtell");
        assert_eq!(claim("Sync", "A"), "2026-12-16_2231_sync.showtell", "a retry after a failed step");
        assert_eq!(claim("Sync", "B"), "2026-12-16_2231_sync-2.showtell", "while the first is being processed");
        finish("2026-12-16_2231_sync.showtell", "A");
        finish("2026-12-16_2231_sync-2.showtell", "B");
        assert_eq!(claim("Sync", "C"), "2026-12-16_2231_sync-3.showtell");
        assert_eq!(claim("Sync", "A"), "2026-12-16_2231_sync.showtell");
        assert_eq!(claim("Sync", "B"), "2026-12-16_2231_sync-2.showtell");
        assert_eq!(claim("Sync 2", "D"), "2026-12-16_2231_sync-2-2.showtell", "a title that looks like a numbered name");

        std::fs::remove_dir_all(lib.join("2026-12-16_2231_sync.showtell")).unwrap();
        assert_eq!(claim("Sync", "B"), "2026-12-16_2231_sync-2.showtell", "the free name before it does not make a second bundle");

        std::fs::create_dir(lib.join("2026-12-16_2231_old.showtell")).unwrap();
        assert_eq!(claim("Old", "E"), "2026-12-16_2231_old-2.showtell", "a folder that names no recording is not touched");
        std::fs::remove_dir_all(&lib).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn processing_again_does_not_write_through_a_link() {
        let lib = std::env::temp_dir().join(format!("showtell-claim-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let dir = claim_dir(&lib, "2026-12-16_2231", "Sync", "A").unwrap();
        std::os::unix::fs::symlink(lib.join("mine.mp4"), dir.join("video.nosubs.mp4")).unwrap();
        let e = claim_dir(&lib, "2026-12-16_2231", "Sync", "A").unwrap_err().to_string();
        assert!(e.contains("video.nosubs.mp4: this link leads out of the recording"), "{e}");
        std::fs::remove_dir_all(&lib).unwrap();
    }

    #[test]
    fn recordings_processed_at_the_same_time_never_share_a_folder() {
        let lib = std::env::temp_dir().join(format!("showtell-claims-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let dirs: std::collections::HashSet<PathBuf> = std::thread::scope(|s| {
            let all: Vec<_> = (0..16).map(|i| s.spawn({ let lib = &lib; move || claim_dir(lib, "2026-12-16_2231", "Sync", &format!("{i}")).unwrap() })).collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(dirs.len(), 16);
        std::fs::remove_dir_all(&lib).unwrap();
    }
}
