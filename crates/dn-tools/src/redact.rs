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

fn walk(v: &mut Value, rules: &[Regex], budget: &mut usize, names: bool) -> Option<()> {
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
                if names && is_secret_name(&k) {
                    blank(&mut x, is_numeric_secret_name(&k));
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
    walk(&mut v, rules()?, &mut SCAN_BUDGET.clone(), true)?;
    Some(v)
}

/// `v` with only known token shapes replaced; names are not looked at, so a field called
/// `next_page_token` keeps its value. For output that is stored to be replayed.
pub fn redact_tokens(mut v: Value) -> Option<Value> {
    walk(&mut v, rules()?, &mut SCAN_BUDGET.clone(), false)?;
    Some(v)
}

// ---- text a Node already cut

/// What a cut token starts with, by the rule that would have caught it whole: `(rule id,
/// prefixes matched as written, prefixes matched in any case)`. A rule with no entry here
/// fails a test, so a rule added to the file can't be missed. An empty entry says the rule's
/// match isn't a token's shape (it has no fixed start): what it would catch is caught by the
/// quoted-value and private-key checks below, or isn't cut text.
const CUT_PREFIXES: &[(&str, &[&str], &[&str])] = &[
    (
        "aws-access-token",
        &["AKIA", "ASIA", "ABIA", "ACCA", "A3T"],
        &[],
    ),
    ("github-pat", &["ghp_"], &[]),
    ("github-fine-grained-pat", &["github_pat_"], &[]),
    ("github-oauth", &["gho_"], &[]),
    ("github-app-token", &["ghu_", "ghs_"], &[]),
    ("github-refresh-token", &["ghr_"], &[]),
    ("gitlab-pat", &["glpat-"], &[]),
    ("slack-bot-token", &["xoxb-"], &[]),
    ("slack-user-token", &["xoxp-", "xoxe-"], &[]),
    ("slack-app-token", &[], &["xapp-"]),
    (
        "slack-webhook-url",
        &[
            "https://hooks.slack.com/",
            "http://hooks.slack.com/",
            "hooks.slack.com/",
        ],
        &[],
    ),
    (
        "stripe-access-token",
        &[
            "sk_test_", "sk_live_", "sk_prod_", "rk_test_", "rk_live_", "rk_prod_",
        ],
        &[],
    ),
    (
        "openai-api-key",
        &["sk-proj-", "sk-svcacct-", "sk-admin-", "sk-"],
        &[],
    ),
    ("anthropic-api-key", &["sk-ant-"], &[]),
    ("anthropic-admin-api-key", &["sk-ant-"], &[]),
    ("gcp-api-key", &["AIza"], &[]),
    // A block: see `mask_cut` (everything after the header goes).
    ("private-key", &[], &[]),
    ("jwt", &["eyJ"], &[]),
    ("npm-access-token", &[], &["npm_"]),
    ("sendgrid-api-token", &["SG."], &[]),
    ("twilio-api-key", &["SK"], &[]),
    ("huggingface-access-token", &["hf_"], &[]),
    ("digitalocean-pat", &["dop_v1_"], &[]),
    ("shopify-access-token", &["shpat_"], &[]),
    // Starts with 14 characters and `.atlasv1.`: see `mask_cut`.
    ("hashicorp-tf-api-token", &[], &[]),
    ("pypi-upload-token", &["pypi-"], &[]),
    ("linear-api-key", &["lin_api_"], &[]),
    ("notion-api-token", &["ntn_"], &[]),
    // Headers of a curl command and a keyword with its value: no fixed start.
    ("curl-auth-header", &[], &[]),
    ("curl-auth-user", &[], &[]),
    ("slack-legacy-bot-token", &["xoxb-"], &[]),
    ("slack-legacy-token", &["xoxo-", "xoxs-"], &[]),
    ("slack-legacy-workspace-token", &["xoxa-", "xoxr-"], &[]),
    ("slack-config-access-token", &[], &["xoxe."]),
    ("slack-config-refresh-token", &[], &["xoxe-"]),
    // Digits, a colon and `A`: see `mask_cut`.
    ("telegram-bot-api-token", &[], &[]),
    ("url-password", &[], &[]),
    ("authorization-value", &[], &[]),
    ("bearer-token", &[], &[]),
    ("named-secret-value", &[], &[]),
];

/// A word needs this many characters before a short prefix (`SK`, `A3T`) is believed.
const MIN_CUT_WORD: usize = 6;

fn starts_like_a_token(word: &str) -> bool {
    if word.len() < MIN_CUT_WORD {
        return false;
    }
    let lower = word.to_ascii_lowercase();
    if CUT_PREFIXES.iter().any(|(_, exact, any_case)| {
        exact.iter().any(|p| word.starts_with(p))
            || any_case
                .iter()
                .any(|p| lower.starts_with(&p.to_ascii_lowercase()))
    }) {
        return true;
    }
    // `123456789:AAH...` (a Telegram bot token) and `<14 chars>.atlasv1.` (Terraform).
    let digits = word.bytes().take_while(u8::is_ascii_digit).count();
    (5..=16).contains(&digits) && word[digits..].starts_with(":A") || lower.contains(".atlasv1.")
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
    if let Some(open) = open_quoted_value(body) {
        let (key, value_start) = open;
        if is_secret_name(key) {
            return format!("{}{removed}{marker}", &body[..value_start]);
        }
    }
    // The last word.
    let start = body
        .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '=' | ',' | '(' | '{'))
        .map_or(0, |i| {
            i + body[i..].chars().next().map_or(1, char::len_utf8)
        });
    if starts_like_a_token(&body[start..]) {
        return format!("{}{removed}{marker}", &body[..start]);
    }
    text.to_owned()
}

/// The key and where the value starts, when `body` ends inside a quoted JSON-ish value
/// (`"key":"value so far`).
fn open_quoted_value(body: &str) -> Option<(&str, usize)> {
    // The last `":` that is followed (after spaces) by a quote opening a value.
    let colon = body.rfind("\":")?;
    let rest = &body[colon + 2..];
    let trimmed = rest.trim_start();
    let quote = trimmed.strip_prefix('"')?;
    // The value is still open: no closing quote after it.
    let mut escaped = false;
    for c in quote.chars() {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => return None,
            _ => escaped = false,
        }
    }
    let value_start = body.len() - quote.len();
    let key_end = colon;
    let key_start = body[..key_end].rfind('"')? + 1;
    Some((&body[key_start..key_end], value_start))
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
    fn every_rule_has_an_entry_in_the_cut_table_and_no_entry_names_a_missing_rule() {
        let ids: std::collections::BTreeSet<&str> = patterns().map(|(id, _)| id).collect();
        let table: std::collections::BTreeSet<&str> =
            CUT_PREFIXES.iter().map(|(id, _, _)| *id).collect();
        let missing: Vec<_> = ids.difference(&table).collect();
        assert!(
            missing.is_empty(),
            "rules with no cut-prefix entry: {missing:?}"
        );
        let extra: Vec<_> = table.difference(&ids).collect();
        assert!(
            extra.is_empty(),
            "entries for rules that don't exist: {extra:?}"
        );
    }

    /// Each prefix, followed by enough characters to read as a word, is hidden when cut.
    #[test]
    fn a_word_that_starts_like_any_listed_token_is_hidden_when_cut() {
        for (id, exact, any_case) in CUT_PREFIXES {
            for p in exact.iter().chain(any_case.iter()) {
                let word = format!("{p}Ab12Cd34Ef56");
                let text = format!("use {word}… (cut)");
                let masked = mask_cut(&text, "… (cut)");
                assert!(!masked.contains(&word), "{id} {p}: {masked}");
                assert!(masked.starts_with("use [removed]"), "{id} {p}: {masked}");
            }
            for p in any_case.iter() {
                let word = format!("{}Ab12Cd34Ef56", p.to_ascii_uppercase());
                let masked = mask_cut(&format!("x {word}… (cut)"), "… (cut)");
                assert!(!masked.contains(&word), "{id} {p} in capitals: {masked}");
            }
        }
    }

    #[test]
    fn a_cut_private_key_loses_everything_after_its_header_and_a_cut_value_under_a_secret_name_is_hidden()
     {
        let m = "… (cut)";
        let key = format!(
            "{{\"k\":\"-----BEGIN RSA PRIVATE KEY-----\\nMIIEowIBAAKCAQEA{}{m}",
            "x".repeat(60)
        );
        let out = mask_cut(&key, m);
        assert!(out.contains("PRIVATE KEY-----"), "{out}");
        assert!(!out.contains("MIIEow"), "{out}");
        assert!(out.ends_with("[removed]… (cut)"));
        let pw = r#"{"user":"ann","password":"hunter2 and the rest… (cut)"#;
        let out = mask_cut(pw, m);
        assert!(!out.contains("hunter2"), "{out}");
        assert!(out.contains(r#""user":"ann""#));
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
        // npm and xapp rules ignore case, so a cut one in capitals is hidden too.
        assert!(mask_cut("x NPM_Ab12Cd34Ef56… (cut)", m).starts_with("x [removed]"));
        assert!(mask_cut("x XAPP-1-A0B1C2D3… (cut)", m).starts_with("x [removed]"));
        // A Telegram bot token and a Terraform token cut part-way.
        let tg = "bot 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALD… (cut)";
        assert!(mask_cut(tg, m).starts_with("bot [removed]"));
        let tf = "t abcdefghijklmn.atlasv1.abcdefgh… (cut)";
        assert!(mask_cut(tf, m).starts_with("t [removed]"));
    }
}
