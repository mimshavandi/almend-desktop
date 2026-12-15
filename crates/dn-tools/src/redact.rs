//! Removes secrets from what is about to be kept (the arguments of the activity list, #959).
//!
//! Three things are removed, whatever tool the arguments were for:
//! - anything shaped like a known key or token: a selection of Gitleaks' rules (36 of the
//!   config's rules; MIT, see `NOTICE`), taken from `config/gitleaks.toml` at commit
//!   `09242ce9c8a60d9b051fc2d166f9e849b88c7ac0` (2025-11-20, between v8.29.1 and v8.30.0).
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

/// `(id, pattern)`: Gitleaks' rules (see the module for what is changed), then ours.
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
    (
        "anthropic-admin-api-key",
        r#"\b(sk-ant-admin01-[a-zA-Z0-9_\-]{93}AA)(?:[\x60'"\s;]|\\[nr]|$)"#,
    ),
    (
        "curl-auth-header",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "curl-auth-user",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "slack-legacy-bot-token",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "slack-legacy-token",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "slack-legacy-workspace-token",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "slack-config-access-token",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "slack-config-refresh-token",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    (
        "telegram-bot-api-token",
        r####"(?i)[\w.-]{0,50}?(?:zendesk)(?:[ \t\w.-]{0,20})[\s'"]{0,3}(?:=|>|:{1,3}=|\|\||:|=>|\?=|,)[\x60'"\s=]{0,5}([a-z0-9]{40})(?:[\x60'"\s;]|\\[nr]|$)"####,
    ),
    // Ours from here.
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
                    blank(&mut x, is_numeric_secret_name(&k));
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
}
