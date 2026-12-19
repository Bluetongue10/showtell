//! What this process is working on: the bundle folders that are not finished yet, and the ffmpegs at
//! work. A process that has to leave in the middle gives both up, so no ffmpeg goes on without it and
//! no folder stays that the library does not list.

use crate::process::{say, spawn_tied};
use anyhow::{bail, Result};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Making {
    folders: Vec<PathBuf>,
    ffmpegs: Vec<u32>,
    given_up: bool,
}

static MAKING: Mutex<Making> = Mutex::new(Making { folders: vec![], ffmpegs: vec![], given_up: false });

fn making() -> MutexGuard<'static, Making> {
    MAKING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A bundle folder that is being filled, for as long as this lives.
pub struct Unfinished(PathBuf);

impl Unfinished {
    pub fn new(dir: &Path) -> Result<Self> {
        let mut m = making();
        if m.given_up {
            remove_unfinished(dir);
            bail!("showtell is closing");
        }
        m.folders.push(dir.to_path_buf());
        Ok(Unfinished(dir.to_path_buf()))
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        making().folders.retain(|d| *d != self.0);
    }
}

/// An ffmpeg or ffprobe at work, for as long as this lives.
pub struct AtWork(u32);

impl Drop for AtWork {
    fn drop(&mut self) {
        making().ffmpegs.retain(|&pid| pid != self.0);
    }
}

/// Start an ffmpeg or ffprobe that does not outlive this process.
pub fn start(cmd: Command) -> io::Result<(Child, AtWork)> {
    // Held meanwhile, so `give_up` sees every one that starts.
    let mut m = making();
    if m.given_up {
        return Err(io::Error::other("showtell is closing"));
    }
    let child = spawn_tied(cmd)?;
    m.ffmpegs.push(child.id());
    let at_work = AtWork(child.id());
    Ok((child, at_work))
}

/// [`start`], and wait for what it writes.
pub fn output(mut cmd: Command) -> io::Result<Output> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let (child, _at_work) = start(cmd)?;
    child.wait_with_output()
}

/// End every ffmpeg at work and remove the folders that are not finished. Nothing can be made after
/// this, so only call it to leave.
pub fn give_up() {
    let folders = {
        let mut m = making();
        m.given_up = true;
        for &pid in &m.ffmpegs {
            // SAFETY: kill only sends a signal, and whoever waits for this child has not heard of its end yet.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
        m.folders.clone()
    };
    // One that still runs could write into its folder while that is being removed.
    let until = Instant::now() + Duration::from_secs(2);
    while !making().ffmpegs.is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    folders.iter().for_each(|dir| remove_unfinished(dir));
}

/// A folder with a manifest is a bundle.
fn remove_unfinished(dir: &Path) {
    // The thread that fills the folder may be adding a file right now, and then a try fails.
    for _ in 0..20 {
        if !dir.exists() || dir.join("manifest.json").exists() || std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    say(&format!("showtell: the unfinished {} could not be removed", dir.display()));
}
