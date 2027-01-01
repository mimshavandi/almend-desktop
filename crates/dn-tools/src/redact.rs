//! Removes secrets from what is about to be kept (the arguments of the activity list, #959).
//!
//! Three things are removed, whatever tool the arguments were for:
//! - anything shaped like a known key or token: a selection of Gitleaks' rules (36 of the
//!   222 in the config; MIT, see `NOTICE`), kept in `gitleaks_rules.tsv`, which was copied by
//!   id from `config/gitleaks.toml` at commit `09242ce9c8a60d9b051fc2d166f9e849b88c7ac0`
//!   (2025-11-20, between v8.29.1 and v8.30.0). The file is loaded, never retyped here.
//!   Changes: where
//!   a rule ends in a delimiter (a quote, a space, `;`) and captures the token in a group, only
//!   the token is replaced; and the `pypi-upload-token` repeat `{50,1000}` is `{50,}` (the
//!   bounded count is too big for the engine's size limit);
//! - patterns of ours for what a token rule can't know: a password in a URL
//!   (`scheme://user:PASSWORD@host`), the value of an `Authorization` header or a `Bearer`
//!   token, and `name=value` / `name: value` for names such as `api_key`, `token`, `secret`
//!   and `password` (query strings, `.env` lines, JSON written inside a string);
//! - every string under an argument whose name says it is a secret (`password`, `token`,
//!   `api_key`, `authorization`, `cookie` and the like); a token used as a name is replaced
//!   too.
//!
//! It fails closed: a pattern that can't be compiled or that stops at its backtracking limit
//! makes [`redact`] return `None`, and the caller keeps nothing.

use fancy_regex::{Regex, RegexBuilder};
use serde_json::Value;
use std::sync::OnceLock;

const REDACTED: &str = "[redacted]";
const BACKTRACK_LIMIT: usize = 1_000_000;

/// Gitleaks' rules: `id<TAB>regex` lines (see the module).
const GITLEAKS_RULES: &str = include_str!("gitleaks_rules.tsv");

/// `(id, pattern)`: ours, for what a token rule can't know.
const OUR_RULES: &[(&str, &str)] = &[
    (
        "url-password",
        r#"[a-zA-Z][a-zA-Z0-9+.-]*://[^\s/:@]+:([^\s/@]+)@"#,
    ),
    (
        "authorization-value",
        r#"(?i)\bauthorization(?:\\?["'])?\s*[:=]\s*(?:\\?["'])?(?:bearer|basic|token)\s+([A-Za-z0-9._~+/=-]{8,})"#,
    ),
    (
        "bearer-token",
        r#"(?i)\bbearer\s+([A-Za-z0-9._~+/=-]{16,})"#,
    ),
    (
        "aws-secret-near-key-id",
        r#"\b(?:A3T[A-Z0-9]|AKIA|ASIA|ABIA|ACCA)[A-Z2-7]{16}\b[\s\S]{0,120}?\b([A-Za-z0-9/+=]{40})\b"#,
    ),
    (
        "named-secret-value",
        r#"(?i)[\w.-]*(?:api[_-]?key|access[_-]?token|client[_-]?secret|secret|password|passwd|token)(?:\\?["'])?\s*[:=]\s*(?:"([^"]+)"|'([^']+)'|\\"([^"\\]+)\\"|([^\s"'\\&;,}]{4,}))"#,
    ),
];

/// Words that make an argument's name a secret's.
const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "authorization",
    "credential",
    "private_key",
    "private-key",
    "privatekey",
    "passphrase",
    "cookie",
    "bearer",
    "sessionid",
    "session_id",
    "access_key",
    "accesskey",
];

/// Names that are a secret's only as a whole (as a part they'd catch `author`, `monkey`).
const SECRET_NAMES_EXACT: &[&str] = &[
    "pass", "auth", "key", "sid", "session", "otp", "pin", "pincode", "pin_code", "pin-code",
];

/// Names whose value is a secret even as a number (a PIN, a one-time code).
const NUMERIC_SECRET_EXACT: &[&str] = &["pass", "pin", "otp", "pincode", "pin_code", "pin-code"];
const NUMERIC_SECRET_PARTS: &[&str] = &["password", "passwd"];
/// A name that says how long or how many, not what: its number is no secret.
const NOT_A_SECRET_NUMBER: &[&str] = &["length", "len", "count", "size", "max", "min"];

/// The patterns, in order: Gitleaks' (with the one change), then ours.
fn patterns() -> impl Iterator<Item = (&'static str, String)> {
    let gitleaks = GITLEAKS_RULES
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(id, re)| {
            // The bounded count is too big for the engine's size limit.
            let re = if id == "pypi-upload-token" {
                re.replace("{50,1000}", "{50,}")
            } else {
                re.to_owned()
            };
            (id, re)
        });
    gitleaks.chain(OUR_RULES.iter().map(|(id, re)| (*id, (*re).to_owned())))
}

fn rules() -> Option<&'static [Regex]> {
    static RULES_COMPILED: OnceLock<Option<Vec<Regex>>> = OnceLock::new();
    RULES_COMPILED
        .get_or_init(|| {
            patterns()
                .map(|(_, p)| {
                    RegexBuilder::new(&p)
                        .backtrack_limit(BACKTRACK_LIMIT)
                        .build()
                        .ok()
                })
                .collect()
        })
        .as_deref()
}

fn is_numeric_secret_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !NOT_A_SECRET_NUMBER.iter().any(|w| n.contains(w))
        && (NUMERIC_SECRET_EXACT.contains(&n.as_str())
            || NUMERIC_SECRET_PARTS.iter().any(|w| n.contains(w)))
}

fn is_secret_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|w| n.contains(w)) || SECRET_NAMES_EXACT.contains(&n.as_str())
}

/// `text` with every known token shape replaced. `None` if a pattern gave up.
fn redact_text(text: &str, rules: &[Regex]) -> Option<String> {
    let mut out = text.to_owned();
    for re in rules {
        let mut spans = Vec::new();
        for caps in re.captures_iter(&out) {
            let caps = caps.ok()?;
            // The token is in the first group that took part (a rule with several lists one
            // per spelling), else the whole match.
            let m = (1..caps.len())
                .find_map(|i| caps.get(i))
                .or_else(|| caps.get(0))?;
            spans.push((m.start(), m.end()));
        }
        for (a, b) in spans.into_iter().rev() {
            out.replace_range(a..b, REDACTED);
        }
    }
    Some(out)
}

/// Every string under `v` becomes `[redacted]`; numbers too when `numbers` (flags stay).
fn blank(v: &mut Value, numbers: bool) {
    match v {
        Value::String(s) => *s = REDACTED.to_owned(),
        Value::Number(_) if numbers => *v = Value::String(REDACTED.to_owned()),
        Value::Array(a) => a.iter_mut().for_each(|x| blank(x, numbers)),
        Value::Object(m) => m.values_mut().for_each(|x| blank(x, numbers)),
        _ => {}
    }
}

/// How much text is scanned in all. The stored copy is cut at 4000 characters, so what is
/// scanned past this never shows; it is cut here so a huge argument can't stall the write.
const SCAN_BUDGET: usize = 64 * 1024;

/// `text` cut to what is left of the budget (and the budget reduced), `[cut]` when none is.
fn within_budget(text: &str, budget: &mut usize) -> String {
    if *budget == 0 {
        return "[cut]".to_owned();
    }
    let mut end = text.len().min(*budget);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    *budget -= end;
    if end < text.len() {
        *budget = 0;
        format!("{}[cut]", &text[..end])
    } else {
        text.to_owned()
    }
}

/// Which names count as secrets while a value is walked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Names {
    /// Token shapes only: a field's name is not looked at.
    Tokens,
    /// A call's arguments: a key that is clearly a secret's (`password`, `api_key`…) whose
    /// value is a non-empty string, besides the token shapes.
    Keys,
    /// Every name that says it holds a secret (what is stored in the ledger).
    All,
}

/// Keys whose string value is always a secret in a call's arguments. Not `token`, `key`,
/// `session`, `auth`, `pin` or `sid`: those are ordinary fields in ordinary calls.
const CLEAR_SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "api_key",
    "apikey",
    "api-key",
    "client_secret",
    "client-secret",
    "clientsecret",
    "access_token",
    "access-token",
    "accesstoken",
    "refresh_token",
    "refresh-token",
    "refreshtoken",
    "authorization",
    "private_key",
    "private-key",
    "privatekey",
];

/// A key is one of the names, or ends in one after a separator (`db_password`, `x-api-key`,
/// `aws.secret`). Letter case doesn't matter, so `clientSecret` and `accessToken` count.
fn is_clear_secret_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    CLEAR_SECRET_KEYS.iter().any(|n| {
        k == *n
            || k.strip_suffix(n)
                .is_some_and(|rest| rest.ends_with(['_', '-', '.']))
    })
}

/// A value that holds something: text that isn't empty, a number, or a list or object that
/// isn't empty. Not `null`, `false`, `true` or `""`.
fn holds_value(v: &Value) -> bool {
    match v {
        Value::String(s) => !s.is_empty(),
        Value::Number(_) => true,
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        _ => false,
    }
}

fn walk(v: &mut Value, rules: &[Regex], budget: &mut usize, names: Names) -> Option<()> {
    match v {
        Value::String(s) => *s = redact_text(&within_budget(s, budget), rules)?,
        Value::Array(a) => {
            for x in a {
                walk(x, rules, budget, names)?;
            }
        }
        Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (k, mut x) in std::mem::take(m) {
                // A name that says it holds a secret blanks everything under it; a token
                // used as a name is replaced too.
                if names == Names::All && is_secret_name(&k) {
                    blank(&mut x, is_numeric_secret_name(&k));
                } else if names == Names::Keys && is_clear_secret_key(&k) && holds_value(&x) {
                    blank(&mut x, true);
                } else {
                    walk(&mut x, rules, budget, names)?;
                }
                out.insert(redact_text(&within_budget(&k, budget), rules)?, x);
            }
            *m = out;
        }
        _ => {}
    }
    Some(())
}

/// `v` with secrets removed (see the module), or `None` when that couldn't be done: keep
/// nothing then.
pub fn redact(mut v: Value) -> Option<Value> {
    walk(&mut v, rules()?, &mut SCAN_BUDGET.clone(), Names::All)?;
    Some(v)
}

/// `v` with only known token shapes replaced; names are not looked at, so a field called
/// `next_page_token` keeps its value. For output that is stored to be replayed.
pub fn redact_tokens(mut v: Value) -> Option<Value> {
    walk(&mut v, rules()?, &mut SCAN_BUDGET.clone(), Names::Tokens)?;
    Some(v)
}

/// The most a value is scanned by [`holds_secret`] for token shapes; a larger one counts as
/// holding a secret (it can't be checked, so the person is asked).
const SHAPE_SCAN_LIMIT: usize = 16 * 1024 * 1024;

/// Whether `v` holds a key, a token or a password.
///
/// With `names`: what [`redact`] would remove, a secret by its name too (`password: …`), for
/// what a tool is about to receive. Without: only a known token shape, a password in a URL
/// or an authorization value, for what came back or what is read from a file. Ordinary text
/// such as `token: string` or `max_tokens: 1000` is no hit there. A value that can't be
/// scanned (too large, or a pattern that can't run) counts as holding one: fail closed.
pub fn holds_secret(v: &Value, names: bool) -> bool {
    holds_secret_within(
        v,
        if names { Names::All } else { Names::Tokens },
        SHAPE_SCAN_LIMIT,
    )
}

/// Whether a call's arguments hold a secret: a token shape, or a clearly secret key
/// (`password`, `api_key`, `client_secret`, `authorization`…) with a value. Free text such
/// as `token: string` in a written file is no hit.
pub fn holds_secret_in_arguments(v: &Value) -> bool {
    holds_secret_within(v, Names::Keys, SHAPE_SCAN_LIMIT)
}

fn holds_secret_within(v: &Value, names: Names, limit: usize) -> bool {
    let Some(all) = rules() else { return true };
    // The `name=value` rule is the last of ours: left out unless every name counts.
    let used = if names == Names::All {
        all
    } else {
        match all.split_last() {
            Some((_, shapes)) => shapes,
            None => return true,
        }
    };
    let mut copy = v.clone();
    let mut budget = limit;
    walk(&mut copy, used, &mut budget, names).is_none_or(|()| &copy != v)
}

/// `v` with only the token shapes replaced (the rest of it as it is), for showing a person
/// what a call holds without showing the secret. Scanned as far as [`holds_secret_in_arguments`]
/// is, so what asked is what is masked and nothing on the card is cut. A value that can't be scanned is hidden
/// whole.
pub fn mask_secrets(v: &Value) -> Value {
    let mut out = v.clone();
    let masked = rules()
        .and_then(|all| all.split_last().map(|(_, shapes)| shapes.to_vec()))
        .and_then(|shapes| {
            walk(
                &mut out,
                &shapes,
                &mut SHAPE_SCAN_LIMIT.clone(),
                Names::Keys,
            )
        });
    match masked {
        Some(()) => out,
        None => Value::String("[hidden: couldn't be checked]".into()),
    }
}

// ---- text a Node already cut

/// Which characters may follow a token's prefix.
#[derive(Clone, Copy)]
enum After {
    /// Letters and digits.
    Alnum,
    /// Letters, digits, `_` and `-` (Gitleaks' `\w` and `-`).
    Word,
    /// Letters, digits, `_`, `-` and `.`.
    Dotted,
    Hex,
    /// `A-Z` and `2-7` (AWS).
    Base32,
    /// Letters only.
    Letters,
}

impl After {
    fn allows(self, c: char) -> bool {
        match self {
            After::Alnum => c.is_ascii_alphanumeric(),
            After::Word => c.is_ascii_alphanumeric() || c == '_' || c == '-',
            After::Dotted => c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'),
            After::Hex => c.is_ascii_hexdigit(),
            After::Base32 => c.is_ascii_uppercase() || ('2'..='7').contains(&c),
            After::Letters => c.is_ascii_alphabetic(),
        }
    }
}

/// How a cut word starts when it is a token: `(rule id, prefix, any case, characters that may
/// follow, how many must follow)`. The count keeps an ordinary word that happens to start with
/// the prefix (`SKILLS`, `eyJunk`, `sk-learn-models`) out of it.
type CutPrefix = (&'static str, &'static str, bool, After, usize);

const CUT_PREFIXES: &[CutPrefix] = &[
    ("aws-access-token", "AKIA", false, After::Base32, 12),
    ("aws-access-token", "ASIA", false, After::Base32, 12),
    ("aws-access-token", "ABIA", false, After::Base32, 12),
    ("aws-access-token", "ACCA", false, After::Base32, 12),
    ("aws-access-token", "A3T", false, After::Base32, 12),
    ("github-pat", "ghp_", false, After::Alnum, 8),
    (
        "github-fine-grained-pat",
        "github_pat_",
        false,
        After::Word,
        8,
    ),
    ("github-oauth", "gho_", false, After::Alnum, 8),
    ("github-app-token", "ghu_", false, After::Alnum, 8),
    ("github-app-token", "ghs_", false, After::Alnum, 8),
    ("github-refresh-token", "ghr_", false, After::Alnum, 8),
    ("gitlab-pat", "glpat-", false, After::Word, 8),
    ("slack-bot-token", "xoxb-", false, After::Word, 8),
    ("slack-user-token", "xoxp-", false, After::Word, 8),
    ("slack-user-token", "xoxe-", false, After::Word, 8),
    ("slack-app-token", "xapp-", true, After::Word, 8),
    ("stripe-access-token", "sk_test_", false, After::Alnum, 8),
    ("stripe-access-token", "sk_live_", false, After::Alnum, 8),
    ("stripe-access-token", "sk_prod_", false, After::Alnum, 8),
    ("stripe-access-token", "rk_test_", false, After::Alnum, 8),
    ("stripe-access-token", "rk_live_", false, After::Alnum, 8),
    ("stripe-access-token", "rk_prod_", false, After::Alnum, 8),
    ("openai-api-key", "sk-proj-", false, After::Word, 10),
    ("openai-api-key", "sk-svcacct-", false, After::Word, 10),
    ("openai-api-key", "sk-admin-", false, After::Word, 10),
    ("openai-api-key", "sk-", false, After::Alnum, 8),
    ("anthropic-api-key", "sk-ant-api03-", false, After::Word, 10),
    (
        "anthropic-admin-api-key",
        "sk-ant-admin01-",
        false,
        After::Word,
        10,
    ),
    ("gcp-api-key", "AIza", false, After::Word, 10),
    ("jwt", "eyJ", false, After::Dotted, 12),
    ("npm-access-token", "npm_", true, After::Alnum, 8),
    ("sendgrid-api-token", "SG.", false, After::Dotted, 10),
    ("twilio-api-key", "SK", false, After::Hex, 12),
    ("huggingface-access-token", "hf_", false, After::Letters, 8),
    ("digitalocean-pat", "dop_v1_", false, After::Hex, 8),
    ("shopify-access-token", "shpat_", false, After::Hex, 8),
    ("pypi-upload-token", "pypi-AgEI", false, After::Word, 0),
    ("linear-api-key", "lin_api_", false, After::Alnum, 8),
    ("notion-api-token", "ntn_", false, After::Alnum, 8),
    ("slack-legacy-bot-token", "xoxb-", false, After::Word, 8),
    ("slack-legacy-token", "xoxo-", false, After::Word, 8),
    ("slack-legacy-token", "xoxs-", false, After::Word, 8),
    (
        "slack-legacy-workspace-token",
        "xoxa-",
        false,
        After::Word,
        8,
    ),
    (
        "slack-legacy-workspace-token",
        "xoxr-",
        false,
        After::Word,
        8,
    ),
    (
        "slack-config-access-token",
        "xoxe.xox",
        true,
        After::Word,
        4,
    ),
    ("slack-config-refresh-token", "xoxe-", true, After::Word, 8),
];

/// The only rules with no entry above: each is matched by its own check in [`mask_cut`] (a
/// private-key block, a Slack webhook URL, a Terraform or Telegram token), or has no fixed
/// start that a cut word could show (a `curl` header, a password in a URL, an `Authorization`
/// value, a named secret: what they match is hidden by the quoted-value check or isn't text a
/// Node cuts mid-word). A rule that is neither listed here nor above fails the test.
#[cfg(test)]
const NO_PREFIX: &[&str] = &[
    "private-key",
    "aws-secret-near-key-id",
    "slack-webhook-url",
    "hashicorp-tf-api-token",
    "telegram-bot-api-token",
    "curl-auth-header",
    "curl-auth-user",
    "url-password",
    "authorization-value",
    "bearer-token",
    "named-secret-value",
];

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Whether `word` (the last run of token characters) starts like a known token.
fn starts_like_a_token(word: &str) -> bool {
    CUT_PREFIXES
        .iter()
        .any(|(_, prefix, any_case, after, min)| {
            let Some(head) = word.get(..prefix.len()) else {
                return false;
            };
            let same = if *any_case {
                head.eq_ignore_ascii_case(prefix)
            } else {
                head == *prefix
            };
            if !same {
                return false;
            }
            let rest = &word[prefix.len()..];
            rest.chars().count() >= *min && rest.chars().all(|c| after.allows(c))
        })
}

/// Where the last word starts: after the last character that no token has.
fn last_word_start(body: &str) -> usize {
    body.char_indices()
        .rev()
        .find(|(_, c)| !is_word_char(*c))
        .map_or(0, |(i, c)| i + c.len_utf8())
}

/// Where a token cut in its last word starts, for the tokens the prefix table can't name:
/// a Telegram bot token (`123456789:AAH…`), a Terraform one (`<14 characters>.atlasv1.…`) and
/// a Slack webhook URL.
fn special_token_start(body: &str, word_start: usize) -> Option<usize> {
    let word = &body[word_start..];
    if word.to_ascii_lowercase().contains(".atlasv1.") && word.len() >= 20 {
        return Some(word_start);
    }
    // `<5 to 16 digits>:A<more>`
    let before = &body[..word_start];
    if before.ends_with(':') && word.starts_with('A') && word.len() >= 11 {
        let digits = before[..before.len() - 1]
            .bytes()
            .rev()
            .take_while(u8::is_ascii_digit)
            .count();
        if (5..=16).contains(&digits) {
            return Some(word_start - 1 - digits);
        }
    }
    let chunk = body
        .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | '(' | '{'))
        .map_or(0, |i| {
            i + body[i..].chars().next().map_or(1, char::len_utf8)
        });
    body[chunk..]
        .to_ascii_lowercase()
        .contains("hooks.slack.com/")
        .then_some(chunk)
}

/// `text`, which ends in `marker` where something cut it, with what a cut may have left of a
/// secret hidden: a private-key block after its header, a quoted value under a secret name
/// that the cut left open, and a last word that starts like a known token. The marker stays,
/// and text that isn't cut is returned as it is. Every hidden part is replaced by `[removed]`.
pub fn mask_cut(text: &str, marker: &str) -> String {
    let Some(body) = text.strip_suffix(marker) else {
        return text.to_owned();
    };
    let removed = "[removed]";
    // A private-key block: its header names it, and whatever follows is the key.
    let upper = body.to_ascii_uppercase();
    if let Some((begin, rel)) = upper
        .find("-----BEGIN")
        .and_then(|b| upper[b..].find("PRIVATE KEY").map(|r| (b, r)))
    {
        let after = begin + rel + "PRIVATE KEY".len();
        let end = upper[after..]
            .find("-----")
            .map_or(body.len(), |e| after + e + 5);
        return format!("{}{removed}{marker}", &body[..end]);
    }
    // A quoted value the cut left open, under a name that says it is a secret.
    if let Some((_, value_start)) = open_quoted_value(body).filter(|(key, _)| is_secret_name(key)) {
        return format!("{}{removed}{marker}", &body[..value_start]);
    }
    // The last word.
    let start = last_word_start(body);
    if let Some(from) = special_token_start(body, start) {
        return format!("{}{removed}{marker}", &body[..from]);
    }
    if starts_like_a_token(&body[start..]) {
        return format!("{}{removed}{marker}", &body[..start]);
    }
    text.to_owned()
}

/// The key and where the value starts, when `body` ends inside a quoted value
/// (`"key": "value so far`), with the quotes plain or escaped (`\"key\":\"value`) and spaces
/// allowed around the colon.
fn open_quoted_value(body: &str) -> Option<(&str, usize)> {
    let b = body.as_bytes();
    for colon in body.match_indices(':').map(|(i, _)| i).rev() {
        let mut i = colon + 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let escaped = body[i..].starts_with("\\\"");
        let quote = if escaped {
            "\\\""
        } else if body[i..].starts_with('"') {
            "\""
        } else {
            continue;
        };
        let value_start = i + quote.len();
        let value = &body[value_start..];
        let closed = if escaped {
            // The closing `\"` is one that isn't itself escaped (`\\\"` is a quote one level down).
            value
                .match_indices("\\\"")
                .any(|(i, _)| !value[..i].ends_with('\\'))
        } else {
            let mut esc = false;
            value.chars().any(|c| {
                let hit = c == '"' && !esc;
                esc = c == '\\' && !esc;
                hit
            })
        };
        if closed {
            continue;
        }
        let head = body[..colon].trim_end();
        let Some(head) = head.strip_suffix(quote) else {
            continue;
        };
        let Some(open) = head.rfind(quote) else {
            continue;
        };
        return Some((&head[open + quote.len()..], value_start));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_rule_compiles() {
        assert!(rules().is_some());
        assert_eq!(rules().map(<[Regex]>::len), Some(patterns().count()));
        // The selection: 36 of Gitleaks' rules, each once.
        let ids: std::collections::BTreeSet<_> = GITLEAKS_RULES
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('\t').map(|(i, _)| i))
            .collect();
        assert_eq!(ids.len(), 36);
    }

    // Built from parts, so this file holds no string a scanner would flag.
    fn fake(prefix: &str, body: &str) -> String {
        format!("{prefix}{body}")
    }

    #[test]
    fn known_token_shapes_are_replaced_wherever_they_sit() {
        let gh = fake("ghp_", &"a1B2".repeat(9));
        let aws = fake("AKIA", "ABCDEFGHIJKLMNOP");
        let stripe = fake("sk_live_", "abcdefghij0123456789");
        let v = json!({
            "note": format!("use {gh} then {aws}"),
            "nested": [{"deep": format!("\"{stripe}\" is the key")}],
            "n": 3,
        });
        let out = redact(v).unwrap().to_string();
        for s in [&gh, &aws, &stripe] {
            assert!(!out.contains(s.as_str()), "{out}");
        }
        assert!(out.contains("use [redacted] then [redacted]"), "{out}");
        // Only the token goes, not the quote after it.
        assert!(out.contains("is the key"), "{out}");
    }

    #[test]
    fn curl_slack_and_telegram_samples_are_replaced() {
        // Made here from parts, so the source holds no token-shaped string.
        let d = |n: usize| "7".repeat(n);
        let a = |n: usize| "aB3dE5gH".chars().cycle().take(n).collect::<String>();
        // (the Gitleaks rule that must match, the text, the secret that must go)
        let samples = [
            (
                "curl-auth-header",
                format!("curl -H 'Authorization: Bearer {}' https://x", a(24)),
                a(24),
            ),
            (
                "curl-auth-header",
                format!("curl -H \"Authorization: Basic {}\" https://x", a(20)),
                a(20),
            ),
            (
                "curl-auth-user",
                format!("curl -u 'bob:{}' https://x", a(16)),
                a(16),
            ),
            (
                "slack-legacy-bot-token",
                format!("{}-{}-{}", "xoxb", d(10), a(20)),
                a(20),
            ),
            (
                "slack-legacy-token",
                format!("{}-{}-{}-{}-{}", "xoxs", d(9), d(9), d(9), "abcdef12"),
                "abcdef12".to_owned(),
            ),
            (
                "slack-legacy-workspace-token",
                format!("{}-{}", "xoxa", a(20)),
                a(20),
            ),
            (
                "slack-config-access-token",
                format!("{}.xoxb-1-{}", "xoxe", "A1".repeat(82)),
                "A1".repeat(82),
            ),
            (
                "slack-config-refresh-token",
                format!("{}-1-{}", "xoxe", "B2".repeat(73)),
                "B2".repeat(73),
            ),
            (
                "telegram-bot-api-token",
                format!("{} = '{}:A{}'", "telegram_token", d(9), a(34)),
                a(34),
            ),
        ];
        let all: Vec<(&str, String)> = patterns().collect();
        for (id, text, secret) in samples {
            let (_, re) = all
                .iter()
                .find(|(i, _)| *i == id)
                .expect("a rule by that id");
            let re = RegexBuilder::new(re).build().unwrap();
            assert!(re.is_match(&text).unwrap(), "{id} does not match {text}");
            let out = redact(json!({"t": text.clone()})).unwrap().to_string();
            assert!(!out.contains(&secret), "{text} -> {out}");
        }
    }

    #[test]
    fn hostile_input_is_cut_and_does_not_stall() {
        // Long runs the curl rules and the generic ones backtrack over.
        let big = format!("curl {}", "-H 'Authorization: x ' ".repeat(20_000));
        let start = std::time::Instant::now();
        let out = redact(json!({"a": big, "b": "x".repeat(10_000_000)})).unwrap();
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "{:?}",
            start.elapsed()
        );
        assert!(out.to_string().contains("[cut]"));
    }

    #[test]
    fn a_private_key_block_is_replaced_whole() {
        let key = format!(
            "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----",
            "MIIEowIBAAKCAQEA".repeat(8)
        );
        let out = redact(json!({"text": format!("here: {key} done")})).unwrap();
        assert_eq!(out, json!({"text": "here: [redacted] done"}));
    }

    #[test]
    fn a_string_under_a_secret_name_is_replaced_but_a_number_is_not() {
        let out = redact(json!({
            "password": "hunter2",
            "Authorization": "Bearer abc",
            "max_tokens": 5,
            "title": "plain",
        }))
        .unwrap();
        assert_eq!(
            out,
            json!({
                "password": "[redacted]",
                "Authorization": "[redacted]",
                "max_tokens": 5,
                "title": "plain",
            })
        );
    }

    #[test]
    fn a_secret_name_blanks_what_is_under_it_and_tokens_as_names_are_replaced() {
        let gh = fake("ghp_", &"a1B2".repeat(9));
        let out = redact(json!({
            "credentials": {"user": "a", "pass": "hunter2", "n": 2},
            "passwords": ["a", "b"],
            "cookie": "sid=1",
            "headers": [{"authorization": "Bearer x"}],
            "author": "Ann",
            gh.clone(): true,
        }))
        .unwrap();
        let text = out.to_string();
        for leak in ["hunter2", "sid=1", "Bearer x", gh.as_str()] {
            assert!(!text.contains(leak), "{text}");
        }
        assert_eq!(out["credentials"]["n"], json!(2));
        assert_eq!(out["author"], json!("Ann"));
    }

    #[test]
    fn a_password_in_a_url_a_header_or_a_name_value_pair_is_replaced() {
        // Every value is made here, so this file holds no string a scanner would flag.
        let v = |tag: &str| format!("{}{}", tag, "qZ7x".repeat(3));
        let (pw, bearer, basic, env, db, query, inner, otp, phrase, curl) = (
            v("pw"),
            v("br"),
            v("bs"),
            v("en"),
            v("db"),
            v("qs"),
            v("in"),
            v("ot"),
            format!("{} {} {}", v("a"), v("b"), v("c")),
            v("cu"),
        );
        let out = redact(json!({
            "url": format!("{}://app:{pw}@db.example/x?sslmode=require", "postgres"),
            "header": format!("{}: {} {bearer}", "Authorization", "Bearer"),
            "basic": format!("{}: {} {basic}", "Authorization", "Basic"),
            "env": format!("{}={env}\n{}={db}", "API_KEY", "DB_PASSWORD"),
            "query": format!("https://x/y?{}={query}&page=2", "token"),
            "json_in_string": format!("{{\"{}\":\"{inner}\"}}", "client_secret"),
            "curl": format!("{} -H '{}: {curl}' https://x", "curl", "X-Api-Key"),
            "pin": 1234,
            "otp": otp,
            "max_tokens": 5,
            "password_length": 12,
            "passphrase": phrase,
            "cwd": {"pwd": "/home/me/work"},
        }))
        .unwrap();
        let text = out.to_string();
        let leaks = [pw, bearer, basic, env, db, query, inner, otp, curl];
        for leak in &leaks {
            assert!(!text.contains(&**leak), "{leak} in {text}");
        }
        assert!(!text.contains("1234"), "{text}");
        // The rest stays: the host, the page, the lengths and a shell's working directory.
        assert!(
            text.contains("db.example") && text.contains("page=2"),
            "{text}"
        );
        assert_eq!(out["max_tokens"], json!(5));
        assert_eq!(out["password_length"], json!(12));
        assert_eq!(out["cwd"]["pwd"], json!("/home/me/work"));
    }

    #[test]
    fn a_quoted_value_with_spaces_goes_whole_and_a_closing_brace_stays() {
        let (a, b) = ("qZ7x".repeat(2), "rT5y".repeat(2));
        let out = redact(json!({
            "text": format!("{{\"{}\": \"{a} {b}\", \"ok\": 1}} and {}='{a} {b}'", "password", "secret"),
        }))
        .unwrap()
        .to_string();
        assert!(!out.contains(&a) && !out.contains(&b), "{out}");
        // (The text is JSON inside JSON, so its quotes show escaped.)
        assert!(out.contains(r#"\"ok\": 1}"#), "{out}");
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        let v = json!({"text": "Meet at 10, bring the sk-notes and ghp docs", "n": [1, 2]});
        assert_eq!(redact(v.clone()), Some(v));
    }

    #[test]
    fn every_rule_has_a_cut_prefix_or_is_on_the_short_list_of_those_that_need_none() {
        use std::collections::BTreeSet;
        let ids: BTreeSet<&str> = patterns().map(|(id, _)| id).collect();
        let with: BTreeSet<&str> = CUT_PREFIXES.iter().map(|(id, ..)| *id).collect();
        let none: BTreeSet<&str> = NO_PREFIX.iter().copied().collect();
        let both: BTreeSet<&str> = with.union(&none).copied().collect();
        let missing: Vec<_> = ids.difference(&both).collect();
        assert!(missing.is_empty(), "rules with neither: {missing:?}");
        let twice: Vec<_> = with.intersection(&none).collect();
        assert!(twice.is_empty(), "on the list and has prefixes: {twice:?}");
        let unknown: Vec<_> = both.difference(&ids).collect();
        assert!(unknown.is_empty(), "names no rule: {unknown:?}");
    }

    /// A prefix and enough characters of what may follow it is hidden when cut; in capitals too
    /// where the rule ignores case.
    #[test]
    fn a_word_that_starts_like_any_listed_token_is_hidden_when_cut() {
        for (id, prefix, any_case, after, min) in CUT_PREFIXES {
            let fill: String = ('a'..='z')
                .chain('A'..='Z')
                .chain('0'..='9')
                .filter(|c| after.allows(*c))
                .cycle()
                .take((*min).max(14))
                .collect();
            let fill = if matches!(after, After::Base32) {
                fill.to_ascii_uppercase()
            } else {
                fill
            };
            for p in [prefix.to_string()]
                .into_iter()
                .chain(any_case.then(|| prefix.to_ascii_uppercase()))
            {
                let word = format!("{p}{fill}");
                let masked = mask_cut(&format!("use {word}… (cut)"), "… (cut)");
                assert_eq!(masked, "use [removed]… (cut)", "{id} {p}");
                // After a slash or a bracket too.
                for lead in ["path/", "[", "(", "=", ":"] {
                    let masked = mask_cut(&format!("{lead}{word}… (cut)"), "… (cut)");
                    assert!(!masked.contains(&word), "{id} after {lead}: {masked}");
                }
            }
        }
    }

    /// Ordinary words that start like a prefix are left as written.
    #[test]
    fn ordinary_words_that_start_like_a_token_are_kept() {
        for w in [
            "SKILLS",
            "SKETCHES",
            "ASIAPACIFIC",
            "eyJunk",
            "sk-learn-models",
            "hf_dataset_name",
            "pypi-packages",
            "ghp_docs",
            "npm_scripts",
            "AKIAbstract",
        ] {
            let text = format!("see the {w}… (cut)");
            assert_eq!(mask_cut(&text, "… (cut)"), text, "{w}");
        }
    }

    #[test]
    fn a_cut_private_key_loses_everything_after_its_header_and_a_cut_value_under_a_secret_name_is_hidden()
     {
        let m = "… (cut)";
        // Built here so the file holds no key header (the secrets scan).
        let header = concat!("-----BEGIN RSA ", "PRIVATE KEY-----");
        let key = format!("{{\"k\":\"{header}\\nMIIEowIBAAKCAQEA{}{m}", "x".repeat(60));
        let out = mask_cut(&key, m);
        assert!(out.contains("PRIVATE KEY-----"), "{out}");
        assert!(!out.contains("MIIEow"), "{out}");
        assert!(out.ends_with("[removed]… (cut)"));
        let pw = r#"{"user":"ann","password":"hunter2 and the rest… (cut)"#;
        let out = mask_cut(pw, m);
        assert!(!out.contains("hunter2"), "{out}");
        assert!(out.contains(r#""user":"ann""#));
        // Spaces around the colon, and a key written inside a string (escaped quotes).
        for open in [
            r#"{"password" : "hunter2 more… (cut)"#,
            r#"{"password": "hunter2 more… (cut)"#,
            r#"{\"password\":\"hunter2 more… (cut)"#,
            r#"{\"password\" : \"hunter2 more… (cut)"#,
        ] {
            let out = mask_cut(open, m);
            assert!(!out.contains("hunter2"), "{open} -> {out}");
            assert!(out.ends_with("[removed]… (cut)"), "{out}");
        }
        // A colon that isn't after a key must not end the search.
        let nested = r#"{"body":"{\"password\":\"correct horse said: \\\"hi… (cut)"#;
        let out = mask_cut(nested, m);
        assert!(!out.contains("correct horse"), "{out}");
        // A colon whose "key" has no closing quote (strip_suffix), and one whose closing quote
        // has no opening one (rfind): each is passed over, and the password is still found.
        for tricky in [
            r#"{"password":"say: \"x… (cut)"#,
            r#"{"password":"a y\": \"b… (cut)"#,
        ] {
            let out = mask_cut(tricky, m);
            assert!(out.ends_with("[removed]… (cut)"), "{tricky} -> {out}");
            assert!(!out.contains("say") && !out.contains("a y"), "{out}");
        }
        // What a cut leaves of a long key is a short stretch: `sk-` + 7 and `hf_` + 7 stay
        // (about a fifth of the token), 8 or more go.
        assert_eq!(mask_cut("x sk-abcdefg… (cut)", m), "x sk-abcdefg… (cut)");
        assert_eq!(mask_cut("x sk-abcdefgh… (cut)", m), "x [removed]… (cut)");
        assert_eq!(mask_cut("x hf_abcdefg… (cut)", m), "x hf_abcdefg… (cut)");
        assert_eq!(mask_cut("x hf_abcdefgh… (cut)", m), "x [removed]… (cut)");
        // Not under a secret name: kept, whole.
        let note = r#"{"note":"a plain sentence that was cut… (cut)"#;
        assert_eq!(mask_cut(note, m), note);
        // A closed value, uncut text, and a short or ordinary last word are left alone.
        let closed = r#"{"password":"x","note":"hello… (cut)"#;
        assert_eq!(mask_cut(closed, m), closed);
        assert_eq!(mask_cut("plain text", m), "plain text");
        assert_eq!(
            mask_cut("we will skip ahead… (cut)", m),
            "we will skip ahead… (cut)"
        );
        // The rules that ignore case: capitals are hidden too.
        assert!(mask_cut("x NPM_Ab12Cd34Ef56… (cut)", m).starts_with("x [removed]"));
        assert!(mask_cut("x XAPP-1-A0B1C2D3E4… (cut)", m).starts_with("x [removed]"));
        // A Telegram bot token, a Terraform token and a Slack webhook URL cut part-way.
        let tg = "bot 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALD… (cut)";
        assert!(mask_cut(tg, m).starts_with("bot [removed]"));
        let tf = "t abcdefghijklmn.atlasv1.abcdefgh… (cut)";
        assert!(mask_cut(tf, m).starts_with("t [removed]"));
        let hook = "post to https://hooks.slack.com/services/T000/B000/abcdef… (cut)";
        assert!(
            mask_cut(hook, m).starts_with("post to [removed]"),
            "{}",
            mask_cut(hook, m)
        );
    }

    #[test]
    fn a_result_scan_looks_at_shapes_only_and_is_not_cut_by_size() {
        let token = format!(
            "{}_{}",
            "ghp",
            "a1B2c3D4e5F6g7H8i9J0".repeat(2).get(..36).unwrap()
        );
        let big = "plain words ".repeat(20_000);
        assert!(
            !holds_secret(&Value::String(big.clone()), false),
            "240 KB of plain text"
        );
        assert!(
            holds_secret(&Value::String(format!("{big}{token}")), false),
            "a token past 64 KB"
        );
        for ordinary in [
            r#"{"next_page_token": "abc123def"}"#,
            "token: string",
            "max_tokens: 1000",
            "secret: Option<String>",
        ] {
            assert!(
                !holds_secret(&Value::String(ordinary.into()), false),
                "{ordinary}"
            );
        }
        assert!(holds_secret(
            &serde_json::json!({"password": "hunter2hunter2"}),
            true
        ));
        assert_eq!(OUR_RULES.last().map(|r| r.0), Some("named-secret-value"));
        // Over the limit it can't be checked: it counts.
        let over = Value::String("plain words ".repeat(100));
        assert!(!holds_secret_within(&over, Names::Tokens, 10_000));
        assert!(
            holds_secret_within(&over, Names::Tokens, 100),
            "over the limit fails closed"
        );
        // A bare 40-character AWS secret next to a key id; and only the hit is masked.
        let id = format!(
            "AKIA{}",
            "ABCDEFGH23456723".chars().take(16).collect::<String>()
        );
        // Made of two parts, so the 40 characters are not one literal in the source.
        let secret = format!("{}{}", "wJalrXUtnFEMI/K7MDENG/", "bPxRfiCYzZzZzZzZzZ");
        assert_eq!(secret.len(), 40);
        let both = Value::String(format!("id {id} secret {secret}"));
        assert!(holds_secret(&both, false));
        let shown = mask_secrets(&serde_json::json!({"q": format!("use {}", token), "n": 5}));
        let shown = shown.to_string();
        assert!(
            !shown.contains(&token) && shown.contains("\"n\":5"),
            "{shown}"
        );
    }

    #[test]
    fn camel_case_and_prefixed_secret_keys_count_and_so_do_non_text_values() {
        for key in [
            "clientSecret",
            "accessToken",
            "refreshToken",
            "db_password",
            "x-api-key",
        ] {
            let v = serde_json::json!({ key: "plain words" });
            assert!(holds_secret_in_arguments(&v), "{key}");
        }
        assert!(holds_secret_in_arguments(
            &serde_json::json!({"password": 123456})
        ));
        assert!(holds_secret_in_arguments(
            &serde_json::json!({"secret": ["a", "b"]})
        ));
        // Ordinary fields stay ordinary, and an empty or boolean value holds nothing.
        assert!(!holds_secret_in_arguments(
            &serde_json::json!({"is_secret": true, "password": ""})
        ));
        assert!(!holds_secret_in_arguments(
            &serde_json::json!({"keyword": "x", "nopassword": "x"})
        ));
    }
}
