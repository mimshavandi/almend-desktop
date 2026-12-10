//! Canonical JSON (RFC 8785, JCS) and the hashes of a manifest (ADR-0014 §6a).
//!
//! A Node and a desktop must compute the same bytes for the same manifest, so the form is
//! written here, once, with no dependency beyond SHA-256. Only what a manifest and a consent
//! message hold is supported: objects, arrays, strings, integers, booleans and null. A
//! number that isn't an integer is refused, since no manifest field is one and RFC 8785's
//! number formatting isn't needed for any other. An integer beyond ±(2^53 − 1) is refused
//! too, since a peer that reads numbers as doubles would differ from one that doesn't.

use crate::error::PluginError;
use crate::manifest::{PermissionRequest, PluginManifest};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The largest integer a canonical form holds, 2^53 − 1: every JSON reader gets it exactly.
pub const MAX_SAFE_INTEGER: u128 = 9_007_199_254_740_991;

/// `value` as RFC 8785 canonical JSON: object keys sorted by UTF-16 code units, no
/// whitespace, strings escaped as in RFC 8785 §3.2.2.2. Integers only.
pub fn canonical_json(value: &Value) -> Result<Vec<u8>, PluginError> {
    let mut out = Vec::new();
    write(value, &mut out)?;
    Ok(out)
}

fn write(value: &Value, out: &mut Vec<u8>) -> Result<(), PluginError> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(n) => {
            let safe = |i: i128| i.unsigned_abs() <= MAX_SAFE_INTEGER;
            if let Some(i) = n.as_i64().filter(|i| safe(i128::from(*i))) {
                out.extend_from_slice(i.to_string().as_bytes());
            } else if let Some(u) = n.as_u64().filter(|u| safe(i128::from(*u))) {
                out.extend_from_slice(u.to_string().as_bytes());
            } else {
                return Err(PluginError::invalid(
                    "a canonical form holds integers up to 2^53 - 1 only, and this number isn't one",
                ));
            }
        }
        Value::String(s) => string(s, out),
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                string(k, out);
                out.push(b':');
                write(&map[k], out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

/// RFC 8785 §3.2.2.2: `"` and `\` escaped, the control characters as `\b \t \n \f \r` or
/// `\u00xx` in lower case, everything else as UTF-8.
fn string(s: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for c in s.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            '\r' => out.extend_from_slice(b"\\r"),
            c if (c as u32) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes());
            }
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out.push(b'"');
}

fn sha256_of(value: Value) -> [u8; 32] {
    // A manifest holds strings, integers and lists of them: writing its canonical form
    // can't fail.
    let bytes = canonical_json(&value).expect("a manifest holds only small integers");
    Sha256::digest(bytes).into()
}

/// SHA-256 of the manifest's canonical JSON: every field, nothing else (no build id, file or
/// signature). A field added to the manifest later must be left out of its JSON at its
/// default, so the hashes of existing manifests hold.
pub fn manifest_sha256(manifest: &PluginManifest) -> [u8; 32] {
    sha256_of(serde_json::to_value(manifest).expect("a manifest serialises to JSON"))
}

/// SHA-256 of the canonical JSON of `{"api_major": N, "request": R}`: one permission
/// request under the API major it was built for, so the same request means the same thing
/// to the person only under the interface version it was shown with.
pub fn permission_request_sha256(api_major: u32, request: &PermissionRequest) -> [u8; 32] {
    sha256_of(serde_json::json!({
        "api_major": api_major,
        "request": request,
    }))
}
