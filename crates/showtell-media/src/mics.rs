//! The microphones a recording can use, and the one it uses.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long `pactl` may take. It answers in milliseconds; a sound server that hangs must not hold up a start.
const PACTL_LIMIT: Duration = Duration::from_secs(2);

/// A microphone: its id, which is a PulseAudio source name on Linux and a device's unique ID on macOS, and its
/// name. Settings keep the name too, so a microphone that is gone can still be named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mic {
    pub id: String,
    pub name: String,
}

/// The second column of `pactl list short sources`, the source names.
fn source_names(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter_map(|l| l.split('\t').nth(1)).filter(|name| !name.is_empty())
}

/// The microphones in the output of `pactl list short sources`. A monitor is the sound of an output, which
/// system audio records, so it is left out.
pub fn parse_pactl_sources(text: &str) -> Vec<Mic> {
    source_names(text).filter(|name| !name.ends_with(".monitor")).map(|name| Mic { id: name.into(), name: name.into() }).collect()
}

/// What `pactl list short sources` prints, or why it failed. `None` when there is no `pactl` to ask.
fn pactl_sources() -> Option<Result<String, String>> {
    let mut child = Command::new("pactl").args(["list", "short", "sources"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if began.elapsed() < PACTL_LIMIT => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(Err(format!("no answer in {} s", PACTL_LIMIT.as_secs())));
            }
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    child.stdout.take().map(|mut o| o.read_to_string(&mut out));
    child.stderr.take().map(|mut e| e.read_to_string(&mut err));
    if !status.success() {
        return Some(Err(err.lines().next().unwrap_or("").trim().to_owned()));
    }
    Some(Ok(out))
}

/// The microphones PulseAudio offers. Empty when it cannot be asked.
pub fn pulse_mics() -> Vec<Mic> {
    match pactl_sources() {
        Some(Ok(text)) => parse_pactl_sources(&text),
        _ => vec![],
    }
}

/// Whether PulseAudio can record a source, as `pactl` tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PulseSource {
    Here,
    /// Why it cannot.
    Gone(String),
    /// There is no `pactl` to ask.
    Unknown,
}

/// Whether PulseAudio can record the source `id`, which is called `name`.
pub fn pulse_source(id: &str, name: &str) -> PulseSource {
    match pactl_sources() {
        None => PulseSource::Unknown,
        Some(Err(why)) => PulseSource::Gone(format!("no sound server answered (pactl: {why})")),
        Some(Ok(_)) if id == "default" || id.starts_with('@') => PulseSource::Here,
        Some(Ok(text)) if source_names(&text).any(|s| s == id) => PulseSource::Here,
        Some(Ok(_)) => PulseSource::Gone(format!("the microphone \"{name}\" is not connected")),
    }
}

/// The microphone to record: the saved one while it is connected, else `default`. When the saved one is gone,
/// also the sentence that says the default records in its place.
pub fn resolve(saved: Option<&Mic>, connected: &[Mic], default: Mic) -> (Mic, Option<String>) {
    let Some(saved) = saved else { return (default, None) };
    match connected.iter().find(|m| m.id == saved.id) {
        Some(found) => (found.clone(), None),
        None => {
            let why = format!("The microphone \"{}\" is not connected, so the system default records: {}.", saved.name, default.name);
            (default, Some(why))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `pactl list short sources` on the Linux test desktop: PulseAudio 17 with a null sink, `speakers`, and a
    /// null source, `mic`.
    const TEST_DESKTOP: &str = "0\tspeakers.monitor\tmodule-null-sink.c\ts16le 2ch 48000Hz\tIDLE\n1\tmic\tmodule-null-source.c\ts16le 2ch 48000Hz\tIDLE\n";

    #[test]
    fn pactl_sources_are_the_microphones_without_the_monitors() {
        assert_eq!(parse_pactl_sources(TEST_DESKTOP), [Mic { id: "mic".into(), name: "mic".into() }]);
        assert_eq!(parse_pactl_sources(""), []);
        assert_eq!(parse_pactl_sources("garbage without tabs\n"), []);
    }

    #[test]
    fn a_saved_microphone_that_is_gone_gives_way_to_the_default_and_says_so() {
        let mic = |id: &str, name: &str| Mic { id: id.into(), name: name.into() };
        let connected = [mic("alsa_input.usb-Shure_MV7", "Shure MV7"), mic("mic", "mic")];
        let default = mic("mic", "mic");
        assert_eq!(resolve(None, &connected, default.clone()), (default.clone(), None));
        let (chosen, said) = resolve(Some(&mic("alsa_input.usb-Shure_MV7", "Shure MV7 (old name)")), &connected, default.clone());
        assert_eq!((chosen, said), (connected[0].clone(), None), "a connected microphone records, under its name of now");
        let (chosen, said) = resolve(Some(&mic("alsa_input.usb-Yeti", "Yeti")), &connected, default.clone());
        assert_eq!(chosen, default);
        assert_eq!(said.as_deref(), Some("The microphone \"Yeti\" is not connected, so the system default records: mic."));
    }
}
