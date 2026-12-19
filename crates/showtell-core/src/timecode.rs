//! Times as people and agents type them, and the one form the CLI prints.

use crate::model::Ms;

/// `m:ss` or `h:mm:ss` with up to three decimals. Loses nothing, so `parse_time(format_time(t)) == t`.
pub fn format_time(ms: Ms) -> String {
    let (s, frac) = (ms / 1000, ms % 1000);
    let mut out = crate::readme::clock(s * 1000);
    if frac > 0 {
        out.push_str(format!(".{frac:03}").trim_end_matches('0'));
    }
    out
}

/// A position or length in a recording: `m:ss`, `h:mm:ss`, whole milliseconds, or a number with a
/// unit (`5s`). The clock forms take up to three decimals.
pub fn parse_time(s: &str) -> Result<Ms, String> {
    let bad = || format!("{s:?} is not a time; use m:ss, h:mm:ss, milliseconds, or a unit such as 5s");
    if !s.contains(':') {
        return whole(s).or_else(|| parse_span(s).ok()).ok_or_else(bad);
    }
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec) = match parts[..] {
        [m, sec] => ("0", m, sec),
        [h, m, sec] => (h, m, sec),
        _ => return Err(bad()),
    };
    let (h, m) = (whole(h).ok_or_else(bad)?, whole(m).ok_or_else(bad)?);
    let sec_ms = decimal_ms(sec).ok_or_else(bad)?;
    if sec_ms >= 60_000 || (parts.len() == 3 && m >= 60) {
        return Err(bad());
    }
    Ok((h * 3600 + m * 60) * 1000 + sec_ms)
}

/// A length of time that must name its unit: `500ms`, `1.5s`, `10m`, `12h`, `7d`, `2w`.
pub fn parse_span(s: &str) -> Result<Ms, String> {
    let at = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (number, unit) = s.split_at(at);
    let per = match unit {
        "ms" => return whole(number).ok_or_else(|| bad_span(s)),
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => return Err(bad_span(s)),
    };
    decimal_ms(number).map(|n| n * per).ok_or_else(|| bad_span(s))
}

fn bad_span(s: &str) -> String {
    format!("{s:?} is not a length of time; use a number and a unit, such as 30s, 10m, 12h or 7d")
}

fn whole(s: &str) -> Option<u64> {
    // `parse` alone would also take a leading `+`.
    s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u32>().ok().map(u64::from))?
}

/// `12` or `12.5` as thousandths.
fn decimal_ms(s: &str) -> Option<u64> {
    let (int, frac) = s.split_once('.').unwrap_or((s, "0"));
    if frac.len() > 3 {
        return None;
    }
    Some(whole(int)? * 1000 + whole(frac)? * 10u64.pow(3 - frac.len() as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_parse_in_every_documented_form() {
        for (s, ms) in [
            ("0:09", 9_000),
            ("0:09.6", 9_600),
            ("0:05.987", 5_987),
            ("75:30", 4_530_000),
            ("1:02:03", 3_723_000),
            ("1:02:03.25", 3_723_250),
            ("9600", 9_600),
            ("0", 0),
            ("5s", 5_000),
            ("1.5s", 1_500),
            ("500ms", 500),
            ("2m", 120_000),
        ] {
            assert_eq!(parse_time(s), Ok(ms), "{s}");
        }
    }

    #[test]
    fn times_that_are_not_times_are_refused() {
        for s in ["", ":", "0:60", "1:60:00", "1:2:3:4", "-5", "+5", "0:0.1234", "9.6", "abc", "5x", "0:", ":30", "s", "0:-1", "99999999999"] {
            assert!(parse_time(s).is_err(), "{s:?} parsed as {:?}", parse_time(s));
        }
    }

    #[test]
    fn a_span_needs_a_unit() {
        assert_eq!(parse_span("7d"), Ok(604_800_000));
        assert_eq!(parse_span("12h"), Ok(43_200_000));
        assert!(parse_span("60").is_err());
        assert!(parse_span("1:00").is_err());
    }

    #[test]
    fn printed_times_read_back_exactly() {
        for (ms, s) in [(0, "0:00"), (720, "0:00.72"), (5_900, "0:05.9"), (9_005, "0:09.005"), (60_000, "1:00"), (3_723_250, "1:02:03.25")] {
            assert_eq!(format_time(ms), s);
            assert_eq!(parse_time(s), Ok(ms));
        }
    }
}
