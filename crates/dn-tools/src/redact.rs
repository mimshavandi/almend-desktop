//! Removes secrets from what is about to be kept (the arguments of the activity list, #959).
//!
//! Two things are removed, whatever tool the arguments were for:
//! - anything shaped like a known key or token: the patterns are Gitleaks' default rules
//!   (MIT, see `NOTICE`), with one change: where a rule ends in a delimiter (a quote, a space,
//!   `;`) and captures the token in group 1, only the token is replaced; and the
//!   `pypi-upload-token` repeat `{50,1000}` is `{50,}` (the bounded count is too big for the
//!   engine's size limit);
//! - every string under an argument whose name says it is a secret (`password`, `token`,
//!   `api_key`, `authorization`, `cookie` and the like); a token used as a name is replaced too.
//!
//! It fails closed: a pattern that can't be compiled or that stops at its backtracking limit
//! makes [`redact`] return `None`, and the caller keeps nothing.

use fancy_regex::{Regex, RegexBuilder};
use serde_json::Value;
use std::sync::OnceLock;

const REDACTED: &str = "[redacted]";
const BACKTRACK_LIMIT: usize = 1_000_000;

/// `(id, pattern)`: Gitleaks' default rules (see the module for the one pattern changed).
const RULES: &[(&str, &str)] = &[
    (
        "aws-access-token",
        r#"\b((?:A3T[A-Z0-9]|AKIA|ASIA|ABIA|ACCA)[A-Z2-7]{16})\b"#,
    ),
    ("github-pat", r#"ghp_[0-9a-zA-Z]{36}"#),
    ("github-fine-grained-pat", r#"github_pat_\w{82}"#),
    ("github-oauth", r#"gho_[0-9a-zA-Z]{36}"#),
    ("github-app-token", r#"(?:ghu|ghs)_[0-9a-zA-Z]{36}"#),
    ("github-refresh-token", r#"ghr_[0-9a-zA-Z]{36}"#),
    ("gitlab-pat", r#"glpat-[\w-]{20}"#),
    (
        "slack-bot-token",
        r#"xoxb-[0-9]{10,13}-[0-9]{10,13}[a-zA-Z0-9-]*"#,
    ),
    (
        "slack-user-token",
        r#"xox[pe](?:-[0-9]{10,13}){3}-[a-zA-Z0-9-]{28,34}"#,
    ),
    ("slack-app-token", r#"(?i)xapp-\d-[A-Z0-9]+-\d+-[a-z0-9]+"#),
    (
        "slack-webhook-url",
        r#"(?:https?://)?hooks.slack.com/(?:services|workflows|triggers)/[A-Za-z0-9+/]{43,56}"#,
    ),
    (
        "stripe-access-token",
        r#"\b((?:sk|rk)_(?:test|live|prod)_[a-zA-Z0-9]{10,99})(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "openai-api-key",
        r#"\b(sk-(?:proj|svcacct|admin)-(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})T3BlbkFJ(?:[A-Za-z0-9_-]{74}|[A-Za-z0-9_-]{58})\b|sk-[a-zA-Z0-9]{20}T3BlbkFJ[a-zA-Z0-9]{20})(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "anthropic-api-key",
        r#"\b(sk-ant-api03-[a-zA-Z0-9_\-]{93}AA)(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "gcp-api-key",
        r#"\b(AIza[\w-]{35})(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "private-key",
        r#"(?i)-----BEGIN[ A-Z0-9_-]{0,100}PRIVATE KEY(?: BLOCK)?-----[\s\S-]{64,}?KEY(?: BLOCK)?-----"#,
    ),
    (
        "jwt",
        r#"\b(ey[a-zA-Z0-9]{17,}\.ey[a-zA-Z0-9\/\\_-]{17,}\.(?:[a-zA-Z0-9\/\\_-]{10,}={0,2})?)(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "npm-access-token",
        r#"(?i)\b(npm_[a-z0-9]{36})(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "sendgrid-api-token",
        r#"\b(SG\.(?i)[a-z0-9=_\-\.]{66})(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    ("twilio-api-key", r#"SK[0-9a-fA-F]{32}"#),
    (
        "huggingface-access-token",
        r#"\b(hf_(?i:[a-z]{34}))(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "digitalocean-pat",
        r#"\b(dop_v1_[a-f0-9]{64})(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    ("shopify-access-token", r#"shpat_[a-fA-F0-9]{32}"#),
    (
        "hashicorp-tf-api-token",
        r#"(?i)[a-z0-9]{14}\.(?-i:atlasv1)\.[a-z0-9\-_=]{60,70}"#,
    ),
    ("pypi-upload-token", r#"pypi-AgEIcHlwaS5vcmc[\w-]{50,}"#),
    ("linear-api-key", r#"lin_api_(?i)[a-z0-9]{40}"#),
    (
        "notion-api-token",
        r#"\b(ntn_[0-9]{11}[A-Za-z0-9]{32}[A-Za-z0-9]{3})(?:[\x60'"\s;]|\\[nr]|$)"#,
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
    "pwd",
    "cookie",
    "bearer",
    "sessionid",
    "session_id",
    "access_key",
    "accesskey",
];

/// Names that are a secret's only as a whole (as a part they'd catch `author`, `monkey`).
const SECRET_NAMES_EXACT: &[&str] = &["pass", "auth", "key", "sid", "session"];

fn rules() -> Option<&'static [Regex]> {
    static RULES_COMPILED: OnceLock<Option<Vec<Regex>>> = OnceLock::new();
    RULES_COMPILED
        .get_or_init(|| {
            RULES
                .iter()
                .map(|(_, p)| {
                    RegexBuilder::new(p)
                        .backtrack_limit(BACKTRACK_LIMIT)
                        .build()
                        .ok()
                })
                .collect()
        })
        .as_deref()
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
            let m = caps.get(1).or_else(|| caps.get(0))?;
            spans.push((m.start(), m.end()));
        }
        for (a, b) in spans.into_iter().rev() {
            out.replace_range(a..b, REDACTED);
        }
    }
    Some(out)
}

/// Every string under `v`, whatever it holds, becomes `[redacted]` (numbers and flags stay).
fn blank_strings(v: &mut Value) {
    match v {
        Value::String(s) => *s = REDACTED.to_owned(),
        Value::Array(a) => a.iter_mut().for_each(blank_strings),
        Value::Object(m) => m.values_mut().for_each(blank_strings),
        _ => {}
    }
}

fn walk(v: &mut Value, rules: &[Regex]) -> Option<()> {
    match v {
        Value::String(s) => *s = redact_text(s, rules)?,
        Value::Array(a) => {
            for x in a {
                walk(x, rules)?;
            }
        }
        Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (k, mut x) in std::mem::take(m) {
                // A name that says it holds a secret blanks everything under it; a token
                // used as a name is replaced too.
                if is_secret_name(&k) {
                    blank_strings(&mut x);
                } else {
                    walk(&mut x, rules)?;
                }
                out.insert(redact_text(&k, rules)?, x);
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
    walk(&mut v, rules()?)?;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_rule_compiles() {
        assert!(rules().is_some());
        assert_eq!(rules().map(<[Regex]>::len), Some(RULES.len()));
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
    fn ordinary_text_is_left_alone() {
        let v = json!({"text": "Meet at 10, bring the sk-notes and ghp docs", "n": [1, 2]});
        assert_eq!(redact(v.clone()), Some(v));
    }
}
