//! A provider's HTTP 429, read into closed values (ADR-0003 Amendment A, #854).
//!
//! Only numbers and fixed names come out: no header text reaches the UI or the logs. A
//! value that doesn't parse strictly is left out (`None`), never guessed.
//!
//! - `retry-after`: whole seconds, or an HTTP date (IMF-fixdate, RFC 9110 §5.6.7).
//! - `x-ratelimit-{limit,remaining,reset}-{requests,tokens}` (Groq, OpenAI-style); the reset
//!   is a duration such as `2m59.56s` or `7.66s`.
//! - `x-ratelimit-{limit,remaining}` without a suffix (OpenRouter): which limit isn't said.

use dn_core::{LimitKind, RecoveryAction};
use reqwest::header::HeaderMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// The longest wait reported; anything later is reported as this.
pub const MAX_RESET_SECONDS: u32 = 7 * 24 * 60 * 60;

/// What the headers of a 429 say. `now` is passed in for `retry-after` as a date.
pub(crate) fn rate_limited(headers: &HeaderMap, now: SystemTime) -> RecoveryAction {
    let num = |name: &str| header(headers, name).and_then(strict_u64);
    let exhausted = |suffix: &str| num(&format!("x-ratelimit-remaining-{suffix}")) == Some(0);
    let (kind, suffix) = if exhausted("requests") {
        (LimitKind::Requests, Some("requests"))
    } else if exhausted("tokens") {
        (LimitKind::Tokens, Some("tokens"))
    } else {
        (LimitKind::Unknown, None)
    };
    let (of, remaining) = match suffix {
        Some(s) => (
            num(&format!("x-ratelimit-limit-{s}")),
            num(&format!("x-ratelimit-remaining-{s}")),
        ),
        None => (num("x-ratelimit-limit"), num("x-ratelimit-remaining")),
    };
    // Counts above u32 aren't real limits; they're left out rather than shown wrong.
    let small = |v: Option<u64>| v.and_then(|n| u32::try_from(n).ok());
    let (of, remaining) = (small(of), small(remaining));
    let used = match (of, remaining) {
        (Some(of), Some(rem)) if rem <= of => Some(of - rem),
        _ => None,
    };
    let resets = header(headers, "retry-after")
        .and_then(|v| retry_after(v, now))
        .or_else(|| {
            suffix
                .and_then(|s| header(headers, &format!("x-ratelimit-reset-{s}")))
                .and_then(duration_seconds)
        })
        .map(|s| s.min(u64::from(MAX_RESET_SECONDS)) as u32);
    RecoveryAction::RateLimited {
        kind,
        // No provider's headers name the period; the documented limits on the preset do.
        window: None,
        used: used.filter(|_| of.is_some()),
        of: of.filter(|_| used.is_some()),
        resets_in_seconds: resets,
    }
}

/// `retry-after` in whole seconds, for errors other than a limit (5xx).
pub(crate) fn retry_after_seconds(headers: &HeaderMap, now: SystemTime) -> Option<u32> {
    header(headers, "retry-after")
        .and_then(|v| retry_after(v, now))
        .map(|s| s.min(u64::from(MAX_RESET_SECONDS)) as u32)
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok().map(str::trim)
}

/// ASCII digits only, at most 19 of them: no sign, no spaces, no decimals.
fn strict_u64(v: &str) -> Option<u64> {
    if v.is_empty() || v.len() > 19 || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

fn retry_after(v: &str, now: SystemTime) -> Option<u64> {
    if let Some(s) = strict_u64(v) {
        return Some(s);
    }
    let at = http_date(v)?;
    let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(at.saturating_sub(now))
}

/// `Sun, 06 Nov 1994 08:49:37 GMT` to seconds since 1970; nothing else is accepted.
fn http_date(v: &str) -> Option<u64> {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let b = v.as_bytes();
    if !v.is_ascii()
        || b.len() != 29
        || &v[3..5] != ", "
        || &v[25..] != " GMT"
        || !DAYS.contains(&&v[..3])
    {
        return None;
    }
    let n = |r: std::ops::Range<usize>| strict_u64(&v[r]);
    let (day, year) = (n(5..7)?, n(12..16)?);
    let month = MONTHS.iter().position(|m| *m == &v[8..11])? as u64 + 1;
    if b[7] != b' ' || b[11] != b' ' || b[16] != b' ' || b[19] != b':' || b[22] != b':' {
        return None;
    }
    let (h, m, s) = (n(17..19)?, n(20..22)?, n(23..25)?);
    if !(1..=31).contains(&day) || year < 1970 || h > 23 || m > 59 || s > 60 {
        return None;
    }
    // Days from 1970-01-01 to the date (H. Hinnant's days_from_civil, for years ≥ 1970).
    let (y, mo) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * mo + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

/// `1h2m3.5s`, `2m59.56s`, `7.66s`, `120ms`: rounded up to whole seconds.
fn duration_seconds(v: &str) -> Option<u64> {
    if v.is_empty() || v.len() > 32 {
        return None;
    }
    let mut millis: u64 = 0;
    let mut rest = v;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|&i| i > 0)?;
        let (num, tail) = rest.split_at(end);
        let (unit, per) = if let Some(t) = tail.strip_prefix("ms") {
            (t, 1u64)
        } else if let Some(t) = tail.strip_prefix('h') {
            (t, 3_600_000)
        } else if let Some(t) = tail.strip_prefix('m') {
            (t, 60_000)
        } else {
            (tail.strip_prefix('s')?, 1_000)
        };
        let (whole, frac) = num.split_once('.').unwrap_or((num, ""));
        let whole = strict_u64(whole)?;
        let frac_millis = if frac.is_empty() {
            0
        } else {
            let digits: String = frac.chars().chain("000".chars()).take(3).collect();
            strict_u64(&digits)? * per / 1000
        };
        millis = millis.checked_add(whole.checked_mul(per)?.checked_add(frac_millis)?)?;
        rest = unit;
    }
    Some(millis.div_ceil(1000))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::LimitKind;
    use std::time::Duration;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }
    const NOW: u64 = 784_111_777; // Sun, 06 Nov 1994 08:49:37 GMT

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn groq_requests_limit_with_its_reset() {
        let h = headers(&[
            ("x-ratelimit-limit-requests", "14400"),
            ("x-ratelimit-remaining-requests", "0"),
            ("x-ratelimit-reset-requests", "2m59.56s"),
            ("x-ratelimit-remaining-tokens", "5000"),
        ]);
        assert_eq!(
            rate_limited(&h, at(NOW)),
            RecoveryAction::RateLimited {
                kind: LimitKind::Requests,
                window: None,
                used: Some(14400),
                of: Some(14400),
                resets_in_seconds: Some(180),
            }
        );
    }

    #[test]
    fn tokens_limit_and_retry_after_wins() {
        let h = headers(&[
            ("x-ratelimit-limit-tokens", "6000"),
            ("x-ratelimit-remaining-tokens", "0"),
            ("x-ratelimit-reset-tokens", "7.66s"),
            ("retry-after", "3"),
        ]);
        let RecoveryAction::RateLimited {
            kind,
            resets_in_seconds,
            ..
        } = rate_limited(&h, at(NOW))
        else {
            panic!()
        };
        assert_eq!((kind, resets_in_seconds), (LimitKind::Tokens, Some(3)));
    }

    #[test]
    fn retry_after_as_an_http_date() {
        let h = headers(&[("retry-after", "Sun, 06 Nov 1994 08:50:37 GMT")]);
        assert_eq!(retry_after_seconds(&h, at(NOW)), Some(60));
        // A date in the past means now.
        assert_eq!(retry_after_seconds(&h, at(NOW + 600)), Some(0));
    }

    #[test]
    fn anything_not_strictly_a_number_or_date_is_left_out() {
        for bad in [
            "-5",
            "+5",
            "5.0",
            " 5x",
            "1e3",
            "Sunday, 06-Nov-94 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 UTC",
            "Sun, 32 Nov 1994 08:49:37 GMT",
        ] {
            let h = headers(&[("retry-after", bad)]);
            assert_eq!(retry_after_seconds(&h, at(NOW)), None, "{bad}");
        }
        let h = headers(&[
            ("x-ratelimit-limit", "50"),
            ("x-ratelimit-remaining", "51"),
            ("x-ratelimit-reset-requests", "soon"),
        ]);
        assert_eq!(
            rate_limited(&h, at(NOW)),
            RecoveryAction::RateLimited {
                kind: LimitKind::Unknown,
                window: None,
                used: None,
                of: None,
                resets_in_seconds: None,
            }
        );
    }

    #[test]
    fn a_wait_is_capped_at_seven_days() {
        assert_eq!(http_date("Sun, 06 Nov 1994 08:49:37 GMé"), None);
        let h = headers(&[("retry-after", "99999999")]);
        assert_eq!(retry_after_seconds(&h, at(NOW)), Some(MAX_RESET_SECONDS));
        assert_eq!(duration_seconds("1h2m3.5s"), Some(3724));
        assert_eq!(duration_seconds("120ms"), Some(1));
        assert_eq!(duration_seconds("5x"), None);
    }

    #[test]
    fn openrouter_unsuffixed_limit() {
        let h = headers(&[("x-ratelimit-limit", "50"), ("x-ratelimit-remaining", "0")]);
        let RecoveryAction::RateLimited { kind, used, of, .. } = rate_limited(&h, at(NOW)) else {
            panic!()
        };
        assert_eq!((kind, used, of), (LimitKind::Unknown, Some(50), Some(50)));
    }
}
