//! Strict JSON for manifests: I-JSON parsing (RFC 7493) and canonical JSON (RFC 8785, JCS)
//! for the manifest digest (OML §1.5: `SHA-256(JCS(manifest))`).
//!
//! `serde_json` keeps the last of two equal keys without a word, and accepts integers a peer
//! reading numbers as doubles would change. I-JSON forbids both, so [`parse_i_json`] refuses
//! them. `dn-plugin-api` has a JCS writer too, but it refuses non-integer numbers, which a
//! manifest may hold (`max_job_hours`), so this one formats numbers as RFC 8785 §3.2.2.3
//! requires.

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use std::fmt;

/// The largest integer every I-JSON reader holds exactly (2^53 − 1).
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Parses `bytes` as I-JSON: UTF-8, no duplicate object keys, integers within ±(2^53 − 1).
pub(crate) fn parse_i_json(bytes: &[u8]) -> Result<Value, String> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let v = Strict::deserialize(&mut de).map_err(|e| e.to_string())?;
    de.end().map_err(|e| e.to_string())?;
    Ok(v.0)
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an I-JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        if v.unsigned_abs() > MAX_SAFE_INTEGER {
            return Err(E::custom(format!("integer {v} is outside I-JSON's range")));
        }
        Ok(Value::Number(v.into()))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        if v > MAX_SAFE_INTEGER {
            return Err(E::custom(format!("integer {v} is outside I-JSON's range")));
        }
        Ok(Value::Number(v.into()))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        // An integral value written as a float (`1e16`, `9007199254740993.0`) is an integer
        // beyond I-JSON's range all the same.
        if v.fract() == 0.0 && v.abs() > MAX_SAFE_INTEGER as f64 {
            return Err(E::custom(format!("integer {v} is outside I-JSON's range")));
        }
        Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom("number is not finite"))
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_string()))
    }

    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            if out.contains_key(&k) {
                return Err(de::Error::custom(format!("duplicate key `{k}`")));
            }
            let Strict(v) = map.next_value()?;
            out.insert(k, v);
        }
        Ok(Value::Object(out))
    }
}

/// The RFC 8785 canonical form of `v`.
pub(crate) fn canonical(v: &Value) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

/// `SHA-256(JCS(v))`, lowercase hex.
pub(crate) fn digest_hex(v: &Value) -> String {
    Sha256::digest(canonical(v).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match (n.as_u64(), n.as_i64(), n.as_f64()) {
            (Some(u), _, _) => out.push_str(&u.to_string()),
            (_, Some(i), _) => out.push_str(&i.to_string()),
            (_, _, Some(f)) => out.push_str(&es6_number(f)),
            _ => unreachable!("a serde_json number is u64, i64 or f64"),
        },
        // serde_json escapes exactly as RFC 8785 §3.2.2.2: `"`, `\`, the short forms
        // \b \t \n \f \r, other control characters as lowercase \u00xx, nothing else.
        Value::String(s) => out.push_str(&Value::String(s.clone()).to_string()),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            // Keys sorted by their UTF-16 code units (RFC 8785 §3.2.3).
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write(&m[k], out);
            }
            out.push('}');
        }
    }
}

/// ECMAScript's `Number.prototype.toString` for a finite double (RFC 8785 §3.2.2.3).
fn es6_number(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    // Rust's `{:e}` writes the shortest digits that read back to the same double.
    let sci = format!("{:e}", x.abs());
    let (mantissa, exp) = sci.split_once('e').expect("`{:e}` writes an exponent");
    let exp: i32 = exp.parse().expect("`{:e}` writes an integer exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let e_sign = if e < 0 { '-' } else { '+' };
        let m = if k == 1 {
            digits.clone()
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        format!("{m}e{e_sign}{}", e.abs())
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_duplicate_keys_at_any_depth() {
        assert!(
            parse_i_json(br#"{"a":1,"a":2}"#)
                .unwrap_err()
                .contains("duplicate key `a`")
        );
        assert!(parse_i_json(br#"{"x":[{"b":1,"b":1}]}"#).is_err());
        assert!(parse_i_json(br#"{"a":1,"b":{"a":2}}"#).is_ok());
    }

    #[test]
    fn refuses_integers_beyond_i_json_and_trailing_text() {
        assert!(parse_i_json(b"9007199254740991").is_ok());
        assert!(parse_i_json(b"9007199254740992").is_err());
        assert!(parse_i_json(b"-9007199254740992").is_err());
        assert!(parse_i_json(b"1e16").is_err());
        assert!(parse_i_json(b"-9007199254740992.0").is_err());
        assert!(parse_i_json(b"9007199254740991.0").is_ok());
        assert!(parse_i_json(b"1.5e300").is_err());
        assert!(parse_i_json(b"0.5").is_ok());
        assert!(parse_i_json(b"{} x").is_err());
        assert!(parse_i_json(b"\xff").is_err());
    }

    #[test]
    fn numbers_follow_ecmascript() {
        for (x, s) in [
            (1.0, "1"),
            (100.0, "100"),
            (2.5, "2.5"),
            (-0.0, "0"),
            (0.000001, "0.000001"),
            (1.5e-7, "1.5e-7"),
            (1e21, "1e+21"),
            (1.2345e22, "1.2345e+22"),
            (123456789012345680000.0, "123456789012345680000"),
            (-3.25, "-3.25"),
            (0.1, "0.1"),
        ] {
            assert_eq!(es6_number(x), s, "{x}");
        }
    }

    #[test]
    fn canonical_form_sorts_keys_and_strips_space() {
        let v = parse_i_json(
            "{ \"b\": [1, 2.50, true, null], \"a\": \"\u{e9}\\n\\u0001\", \"\u{fb33}\": 3, \"\u{1f600}\": 2, \"\u{20ac}\": 1 }"
                .as_bytes(),
        )
        .unwrap();
        // UTF-16 order, as RFC 8785 §3.2.3: U+1F600 is D83D DE00, so it sorts after U+20AC
        // and before U+FB33 (UTF-8 byte order would put it last).
        assert_eq!(
            canonical(&v),
            "{\"a\":\"\u{e9}\\n\\u0001\",\"b\":[1,2.5,true,null],\"\u{20ac}\":1,\"\u{1f600}\":2,\"\u{fb33}\":3}"
        );
        assert_eq!(digest_hex(&v).len(), 64);
        let reordered = parse_i_json(
            "{\"\u{fb33}\":3,\"\u{20ac}\":1,\"\u{1f600}\":2,\"a\":\"\u{e9}\\n\\u0001\",\"b\":[1,2.5,true,null]}"
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(digest_hex(&v), digest_hex(&reordered));
    }
}
