//! The list of models Almend won't run (#1248, Design System "ModelOrigin"): signed JSON
//! that ships with the app and is updated with it, like the Connect catalogue (ADR-0018).
//! This module only reads and matches it; the app checks the signature first and decides
//! which key to trust.
//!
//! An entry names a Hugging Face repo and, optionally, one file's SHA-256. Without a file
//! hash the whole repo is blocked; with one, only that file (so a repo can have a bad file
//! and good ones). A model that matches is never loaded or downloaded; its files stay on
//! disk and can be removed.

use serde::{Deserialize, Serialize};

/// The only format this build reads.
pub const FORMAT: u32 = 1;

/// How old (in days) a list may be before the app says it is out of date.
pub const STALE_AFTER_DAYS: i64 = 30;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// `publisher/repo` on Hugging Face (compared without regard to case).
    pub repo: String,
    /// The SHA-256 of one file (64 hex digits). Omitted: every file of the repo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<String>,
    /// Why, in the person's words: one short sentence.
    pub reason: String,
    /// The day it was added, `YYYY-MM-DD`.
    pub listed: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Denylist {
    pub format: u32,
    /// Higher with every published list.
    pub serial: u64,
    /// The day this list was issued, `YYYY-MM-DD`.
    pub issued: String,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DenylistError {
    /// Not JSON of this shape.
    Format(String),
    /// A field has a value the format doesn't allow; says which.
    Invalid(String),
}

impl std::fmt::Display for DenylistError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Format(e) => write!(f, "the list of blocked models can't be read: {e}"),
            Self::Invalid(e) => write!(f, "the list of blocked models is invalid: {e}"),
        }
    }
}

impl std::error::Error for DenylistError {}

/// Parses a list whose signature was already checked, and checks every field.
pub fn parse(bytes: &[u8]) -> Result<Denylist, DenylistError> {
    let list: Denylist =
        serde_json::from_slice(bytes).map_err(|e| DenylistError::Format(e.to_string()))?;
    if list.format != FORMAT {
        return Err(DenylistError::Invalid(format!(
            "format {} isn't {FORMAT}",
            list.format
        )));
    }
    days(&list.issued).ok_or_else(|| DenylistError::Invalid("`issued` isn't YYYY-MM-DD".into()))?;
    let mut seen = std::collections::HashSet::new();
    for e in &list.entries {
        let repo_ok = e.repo.split('/').count() == 2
            && e.repo.split('/').all(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            });
        if !repo_ok {
            return Err(DenylistError::Invalid(format!(
                "`{}` isn't a publisher/repo",
                e.repo
            )));
        }
        if let Some(h) = &e.file_sha256
            && !(h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(DenylistError::Invalid(format!(
                "{}: `file_sha256` isn't 64 hex digits",
                e.repo
            )));
        }
        if e.reason.trim().is_empty() || e.reason.len() > 200 || e.reason.contains('\n') {
            return Err(DenylistError::Invalid(format!(
                "{}: `reason` must be one short sentence",
                e.repo
            )));
        }
        if days(&e.listed).is_none() {
            return Err(DenylistError::Invalid(format!(
                "{}: `listed` isn't YYYY-MM-DD",
                e.repo
            )));
        }
        let key = (
            e.repo.to_ascii_lowercase(),
            e.file_sha256.as_ref().map(|h| h.to_ascii_lowercase()),
        );
        if !seen.insert(key) {
            return Err(DenylistError::Invalid(format!(
                "{} is listed twice",
                e.repo
            )));
        }
    }
    Ok(list)
}

impl Denylist {
    /// The entry that blocks this model, if any. `file_sha256` is the model file's hash when
    /// the app knows it (empty or `None` when it doesn't: then only whole-repo entries match).
    pub fn blocking(&self, repo: &str, file_sha256: Option<&str>) -> Option<&Entry> {
        let file = file_sha256.map(str::trim).filter(|h| !h.is_empty());
        self.entries.iter().find(|e| {
            e.repo.eq_ignore_ascii_case(repo)
                && match (&e.file_sha256, file) {
                    (None, _) => true,
                    (Some(want), Some(have)) => want.eq_ignore_ascii_case(have),
                    (Some(_), None) => false,
                }
        })
    }

    /// Whole days from the day this list was issued to `today` (`YYYY-MM-DD`).
    pub fn age_days(&self, today: &str) -> Option<i64> {
        Some(days(today)? - days(&self.issued)?)
    }

    /// This build's list is more than [`STALE_AFTER_DAYS`] old on `today`.
    pub fn is_stale(&self, today: &str) -> bool {
        self.age_days(today).is_some_and(|d| d > STALE_AFTER_DAYS)
    }
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date; none for anything else.
fn days(s: &str) -> Option<i64> {
    let mut p = s.split('-');
    let (y, m, d) = (
        p.next()?.parse::<i64>().ok()?,
        p.next()?.parse::<i64>().ok()?,
        p.next()?.parse::<i64>().ok()?,
    );
    if p.next().is_some() || s.len() != 10 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant's days-from-civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// Today's date (UTC) as `YYYY-MM-DD`.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let z = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12cd34ef56ab12";

    fn list(entries: &str) -> Vec<u8> {
        format!(r#"{{"format":1,"serial":3,"issued":"2026-12-20","entries":[{entries}]}}"#)
            .into_bytes()
    }

    #[test]
    fn a_repo_entry_blocks_every_file_and_ignores_case() {
        let l = parse(&list(
            r#"{"repo":"Evil/Model-GGUF","reason":"Known bad.","listed":"2026-12-01"}"#,
        ))
        .unwrap();
        assert!(l.blocking("evil/model-gguf", None).is_some());
        assert!(l.blocking("evil/model-gguf", Some(SHA)).is_some());
        assert!(l.blocking("evil/other", None).is_none());
    }

    #[test]
    fn a_file_entry_blocks_only_that_file_and_never_on_an_unknown_hash() {
        let l = parse(&list(&format!(
            r#"{{"repo":"a/b","file_sha256":"{SHA}","reason":"One bad file.","listed":"2026-12-01"}}"#
        )))
        .unwrap();
        assert!(l.blocking("a/b", Some(&SHA.to_uppercase())).is_some());
        assert!(l.blocking("a/b", Some(&"0".repeat(64))).is_none());
        assert!(l.blocking("a/b", None).is_none());
        assert!(l.blocking("a/b", Some("")).is_none());
    }

    #[test]
    fn it_refuses_what_the_format_doesnt_allow() {
        let bad = |e: &str| parse(&list(e)).unwrap_err().to_string();
        assert!(
            bad(r#"{"repo":"nope","reason":"x","listed":"2026-12-01"}"#).contains("publisher/repo")
        );
        assert!(
            bad(r#"{"repo":"a/b","file_sha256":"zz","reason":"x","listed":"2026-12-01"}"#)
                .contains("64 hex")
        );
        assert!(bad(r#"{"repo":"a/b","reason":"","listed":"2026-12-01"}"#).contains("reason"));
        assert!(bad(r#"{"repo":"a/b","reason":"x","listed":"2026-13-01"}"#).contains("listed"));
        assert!(
            bad(r#"{"repo":"a/b","reason":"x","listed":"2026-12-01","extra":1}"#)
                .contains("can't be read")
        );
        let twice = r#"{"repo":"a/b","reason":"x","listed":"2026-12-01"},{"repo":"A/B","reason":"y","listed":"2026-12-02"}"#;
        assert!(bad(twice).contains("twice"));
        assert!(parse(br#"{"format":2,"serial":1,"issued":"2026-12-20","entries":[]}"#).is_err());
        assert!(parse(br#"{"format":1,"serial":1,"issued":"soon","entries":[]}"#).is_err());
    }

    #[test]
    fn a_list_is_stale_after_thirty_days() {
        let l = parse(&list("")).unwrap();
        assert_eq!(l.age_days("2026-12-20"), Some(0));
        assert_eq!(l.age_days("2027-01-19"), Some(30));
        assert!(!l.is_stale("2027-01-19"));
        assert!(l.is_stale("2027-01-20"));
        assert!(!l.is_stale("not a date"));
    }

    #[test]
    fn today_is_a_date_this_module_reads() {
        let t = today();
        assert!(days(&t).is_some(), "{t}");
        assert!(days(&t).unwrap() > days("2026-12-20").unwrap() - 1);
    }
}
