pub mod capture;
pub mod check;
pub mod ffmpeg;
pub mod importer;
pub mod keeper;
pub mod live;
pub mod making;
pub mod mics;
pub mod models;
pub mod pipeline;
pub mod preview;
pub mod process;
pub mod recorder;
pub mod session;
pub mod sources;
pub mod steps;
pub mod transcribe;

use std::path::PathBuf;

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// Per-user app data: the models and settings.
/// macOS: `~/Library/Application Support/showtell`. Linux: `$XDG_DATA_HOME/showtell` for
/// data and `$XDG_CONFIG_HOME/showtell` for settings.
pub fn data_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support/showtell");
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("showtell")
}

pub fn config_dir() -> PathBuf {
    if cfg!(target_os = "macos") {
        return data_dir();
    }
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("showtell")
}
