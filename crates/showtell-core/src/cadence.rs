//! Screenshot cadence: how often processing looks at the recording for a changed
//! screen when it picks key frames.

use crate::model::{CadenceName, Ms};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::str::FromStr;

/// A screen is pictured once it holds for two probes in a row, so one that stays up for
/// twice the interval is always caught and one shorter than the interval never is.
///
/// Written as a string everywhere, in settings as on the command line: `lite`,
/// `balanced`, `heavy`, or a number of seconds such as `1.5`. In JSON the seconds can be a
/// plain number too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "String")]
pub enum Cadence {
    /// Skips screens the user only passes through.
    Lite,
    #[default]
    Balanced,
    /// Also catches screens that flash by in half a second.
    Heavy,
    Custom(CustomInterval),
}

/// A custom probe interval, always within [`CustomInterval::MIN_MS`] and [`CustomInterval::MAX_MS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomInterval(u32);

impl CustomInterval {
    /// Faster probes see the steps of a one second fade as separate screens.
    pub const MIN_MS: u32 = 200;
    /// Slower probes miss every screen the user stays on for less than 10 s.
    pub const MAX_MS: u32 = 10_000;

    pub fn from_ms(ms: u32) -> Option<Self> {
        (Self::MIN_MS..=Self::MAX_MS).contains(&ms).then_some(CustomInterval(ms))
    }
}

impl Cadence {
    pub fn interval_ms(self) -> Ms {
        match self {
            Cadence::Lite => 2000,
            Cadence::Balanced => 500,
            Cadence::Heavy => 250,
            Cadence::Custom(CustomInterval(ms)) => ms.into(),
        }
    }

    /// How many key frames a bundle aims for. 20 is what an agent reads in one turn.
    /// Asking for a faster probe than Balanced is asking for more pictures than that.
    pub fn max_frames(self) -> usize {
        if self.interval_ms() < Cadence::Balanced.interval_ms() {
            40
        } else {
            20
        }
    }

    pub fn name(self) -> CadenceName {
        match self {
            Cadence::Lite => CadenceName::Lite,
            Cadence::Balanced => CadenceName::Balanced,
            Cadence::Heavy => CadenceName::Heavy,
            Cadence::Custom(_) => CadenceName::Custom,
        }
    }
}

impl fmt::Display for Cadence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cadence::Lite => f.write_str("lite"),
            Cadence::Balanced => f.write_str("balanced"),
            Cadence::Heavy => f.write_str("heavy"),
            Cadence::Custom(_) => f.write_str(&seconds(self.interval_ms())),
        }
    }
}

/// `1500` as `1.5`.
pub fn seconds(ms: Ms) -> String {
    (ms as f64 / 1000.0).to_string()
}

impl FromStr for Cadence {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let s = s.trim().to_ascii_lowercase();
        match s.as_str() {
            "lite" => return Ok(Cadence::Lite),
            "balanced" => return Ok(Cadence::Balanced),
            "heavy" => return Ok(Cadence::Heavy),
            _ => {}
        }
        s.strip_suffix('s')
            .unwrap_or(&s)
            .parse::<f64>()
            .ok()
            .and_then(|secs| CustomInterval::from_ms((secs * 1000.0).round() as u32))
            .map(Cadence::Custom)
            .ok_or_else(|| {
                let (min, max) = (seconds(CustomInterval::MIN_MS.into()), seconds(CustomInterval::MAX_MS.into()));
                format!("unknown cadence {s:?}; use lite, balanced, heavy or {min} to {max} seconds")
            })
    }
}

impl TryFrom<Value> for Cadence {
    type Error = String;
    fn try_from(v: Value) -> Result<Self, String> {
        v.as_str().map_or_else(|| v.to_string(), str::to_owned).parse()
    }
}

impl From<Cadence> for String {
    fn from(c: Cadence) -> String {
        c.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_and_seconds() {
        assert_eq!("lite".parse(), Ok(Cadence::Lite));
        assert_eq!(" Balanced ".parse(), Ok(Cadence::Balanced));
        assert_eq!("HEAVY".parse(), Ok(Cadence::Heavy));
        for (text, ms) in [("1.5", 1500), ("1.5s", 1500), ("0.2", 200), ("10", 10_000), ("0.5", 500)] {
            let c: Cadence = text.parse().unwrap();
            assert_eq!((c.interval_ms(), c.name()), (ms, CadenceName::Custom), "{text}");
        }
        for bad in ["", "s", "fast", "0", "-1", "0.1", "10.1", "nan", "inf", "1e9"] {
            let err = bad.parse::<Cadence>().expect_err(bad);
            assert!(err.contains("lite, balanced, heavy or 0.2 to 10 seconds"), "{err}");
        }
    }

    #[test]
    fn the_text_form_round_trips_and_is_the_json_form() {
        for (text, c) in [("lite", Cadence::Lite), ("balanced", Cadence::default()), ("heavy", Cadence::Heavy), ("1.25", "1.25".parse().unwrap())] {
            assert_eq!(c.to_string(), text);
            assert_eq!(text.parse(), Ok(c));
            assert_eq!(serde_json::to_string(&c).unwrap(), format!("{text:?}"));
            assert_eq!(serde_json::from_str::<Cadence>(&format!("{text:?}")).unwrap(), c);
        }
        assert_eq!(serde_json::from_str::<Cadence>("1.5").unwrap(), "1.5".parse().unwrap(), "a number in hand-written settings");
        assert_eq!(serde_json::from_str::<Cadence>("2").unwrap(), "2".parse().unwrap());
        for bad in ["\"60\"", "60", "0.1", "null", "[]"] {
            assert!(serde_json::from_str::<Cadence>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_faster_probe_than_balanced_raises_the_cap() {
        let cap = |s: &str| s.parse::<Cadence>().unwrap().max_frames();
        assert_eq!(["lite", "balanced", "heavy", "0.5", "0.4", "10"].map(cap), [20, 20, 40, 20, 40, 20]);
    }
}
