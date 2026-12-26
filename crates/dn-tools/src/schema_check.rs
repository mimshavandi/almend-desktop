//! Checks of a tool call against the schemas its server declared (#1245): the arguments
//! against `inputSchema` before the call runs, and `structuredContent` against `outputSchema`
//! after it.
//!
//! A schema comes from the server, so it is bounded before it is compiled: more than
//! [`MAX_SCHEMA_BYTES`] of JSON or more than [`MAX_NESTING`] levels is not compiled, and one
//! that is not valid, or points to a document outside itself (no remote or file `$ref` is
//! resolved), is refused. A schema that can't be checked fails the call with a clear message;
//! it is never taken to mean "anything goes".

use crate::server_text::MAX_SCHEMA_BYTES;
use serde_json::Value;

/// The deepest nesting of a schema that is compiled. Looser than the cleaned schema the model
/// sees (`MAX_SCHEMA_DEPTH`), which drops what is below it; a check has to read all of it.
pub(crate) const MAX_NESTING: usize = 32;
/// The longest regular expression (`pattern`, or a `patternProperties` name) a schema may
/// carry: it is compiled and run, and the server wrote it.
const MAX_PATTERN_CHARS: usize = 512;
/// The most problems named in one message.
const MAX_PROBLEMS: usize = 5;
/// The most characters of one problem.
const MAX_PROBLEM_CHARS: usize = 200;

/// Why a call did not pass its schema.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The schema can't be checked against: too big, too deep, not valid, or it needs
    /// something outside itself. `plain` is a fixed sentence in plain words (it never holds
    /// the server's own text); `detail` is the validator's wording, for the developer only.
    Unusable { plain: &'static str, detail: String },
    /// The value doesn't match: what is wrong, at most [`MAX_PROBLEMS`] places.
    Mismatch(Vec<String>),
}

/// The length of the longest regular expression in a schema.
fn longest_pattern(v: &Value) -> usize {
    match v {
        Value::Object(m) => m
            .iter()
            .map(|(k, x)| {
                let own = match (k.as_str(), x) {
                    ("pattern", Value::String(s)) => s.chars().count(),
                    _ => 0,
                };
                let named = if k == "patternProperties" {
                    x.as_object().map_or(0, |o| {
                        o.keys().map(|n| n.chars().count()).max().unwrap_or(0)
                    })
                } else {
                    0
                };
                own.max(named).max(longest_pattern(x))
            })
            .max()
            .unwrap_or(0),
        Value::Array(a) => a.iter().map(longest_pattern).max().unwrap_or(0),
        _ => 0,
    }
}

fn nesting(v: &Value, depth: usize) -> usize {
    match v {
        Value::Object(m) => m
            .values()
            .map(|x| nesting(x, depth + 1))
            .max()
            .unwrap_or(depth + 1),
        Value::Array(a) => a
            .iter()
            .map(|x| nesting(x, depth + 1))
            .max()
            .unwrap_or(depth + 1),
        _ => depth,
    }
}

/// Checks `instance` against `schema`.
pub(crate) fn check(schema: &Value, instance: &Value) -> Result<(), Refused> {
    let size = serde_json::to_string(schema).map_or(usize::MAX, |s| s.len());
    if size > MAX_SCHEMA_BYTES {
        return Err(Refused::Unusable {
            plain: "its schema is too large",
            detail: format!("its schema is larger than {MAX_SCHEMA_BYTES} bytes"),
        });
    }
    if nesting(schema, 0) > MAX_NESTING {
        return Err(Refused::Unusable {
            plain: "its schema is nested too deeply",
            detail: format!("its schema is nested deeper than {MAX_NESTING} levels"),
        });
    }
    if longest_pattern(schema) > MAX_PATTERN_CHARS {
        return Err(Refused::Unusable {
            plain: "its schema has a pattern that is too long",
            detail: format!("its schema has a pattern longer than {MAX_PATTERN_CHARS} characters"),
        });
    }
    let validator = jsonschema::validator_for(schema).map_err(|e| Refused::Unusable {
        plain: "its schema isn't valid or refers to another document",
        detail: format!("its schema can't be used: {e}"),
    })?;
    let problems: Vec<String> = validator
        .iter_errors(instance)
        .take(MAX_PROBLEMS)
        .map(|e| {
            let at = e.instance_path().to_string();
            let what: String = e.to_string().chars().take(MAX_PROBLEM_CHARS).collect();
            if at.is_empty() {
                what
            } else {
                format!("{at}: {what}")
            }
        })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Refused::Mismatch(problems))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {"n": {"type": "integer", "minimum": 1}, "s": {"enum": ["a", "b"]}},
            "required": ["n"],
            "additionalProperties": false
        })
    }

    #[test]
    fn a_matching_value_passes() {
        assert_eq!(check(&schema(), &json!({"n": 2, "s": "a"})), Ok(()));
    }

    #[test]
    fn a_wrong_type_range_enum_or_extra_field_is_named_by_place() {
        let Err(Refused::Mismatch(p)) =
            check(&schema(), &json!({"n": "x", "s": "c", "extra": true}))
        else {
            panic!()
        };
        let all = p.join("\n");
        assert!(all.contains("/n") && all.contains("/s"), "{all}");
        assert!(all.contains("extra"), "{all}");
        assert!(matches!(
            check(&schema(), &json!({"n": 0})),
            Err(Refused::Mismatch(_))
        ));
    }

    #[test]
    fn problems_are_few_and_short() {
        let long = "x".repeat(10_000);
        let s = json!({"type": "object", "properties": {
            "a": {"const": 1}, "b": {"const": 1}, "c": {"const": 1},
            "d": {"const": 1}, "e": {"const": 1}, "f": {"const": 1}, "g": {"const": 1}}});
        let v = json!({"a": long, "b": 2, "c": 2, "d": 2, "e": 2, "f": 2, "g": 2});
        let Err(Refused::Mismatch(p)) = check(&s, &v) else {
            panic!()
        };
        assert_eq!(p.len(), MAX_PROBLEMS);
        assert!(p.iter().all(|x| x.chars().count() < MAX_PROBLEM_CHARS + 20));
    }

    #[test]
    fn a_schema_over_the_size_budget_is_not_compiled() {
        let big = json!({"type": "object", "description": "x".repeat(MAX_SCHEMA_BYTES)});
        assert!(matches!(
            check(&big, &json!({})),
            Err(Refused::Unusable { detail, .. }) if detail.contains("larger")
        ));
    }

    #[test]
    fn a_schema_nested_past_the_budget_is_not_compiled() {
        let mut s = json!({"type": "string"});
        for _ in 0..=MAX_NESTING {
            s = json!({"items": s});
        }
        assert!(matches!(
            check(&s, &json!([])),
            Err(Refused::Unusable { detail, .. }) if detail.contains("deeper")
        ));
    }

    #[test]
    fn a_pattern_over_the_length_budget_is_not_compiled() {
        let long = "a".repeat(MAX_PATTERN_CHARS + 1);
        for schema in [
            json!({"type": "string", "pattern": long}),
            json!({"type": "object", "properties": {"x": {"type": "string", "pattern": long}}}),
            json!({"type": "object", "patternProperties": {long.clone(): {"type": "string"}}}),
        ] {
            assert!(matches!(
                check(&schema, &json!("a")),
                Err(Refused::Unusable { detail, .. }) if detail.contains("pattern")
            ));
        }
        let ok = "a".repeat(MAX_PATTERN_CHARS);
        assert_eq!(
            check(&json!({"type": "string", "pattern": ok}), &json!(ok)),
            Ok(())
        );
    }

    #[test]
    fn an_invalid_schema_and_a_remote_reference_are_refused() {
        assert!(matches!(
            check(&json!({"type": 5}), &json!({})),
            Err(Refused::Unusable { .. })
        ));
        assert!(matches!(
            check(
                &json!({"$ref": "https://example.invalid/schema.json"}),
                &json!({})
            ),
            Err(Refused::Unusable { .. })
        ));
        assert!(matches!(
            check(&json!({"$ref": "file:///etc/passwd"}), &json!({})),
            Err(Refused::Unusable { .. })
        ));
    }

    #[test]
    fn a_reference_inside_the_schema_works() {
        let s = json!({"type": "object", "properties": {"a": {"$ref": "#/$defs/n"}},
            "$defs": {"n": {"type": "integer"}}});
        assert_eq!(check(&s, &json!({"a": 1})), Ok(()));
        assert!(check(&s, &json!({"a": "x"})).is_err());
    }
}
