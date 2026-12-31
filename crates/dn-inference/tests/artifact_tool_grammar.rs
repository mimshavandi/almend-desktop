//! The grammar a local model is held to for an artifact call (it is built from the tool's own
//! schema, `llamacpp::sampler`): a call with no content, no files and no document must not be
//! writable. Read from the generated GBNF, not assumed.
#![cfg(feature = "llamacpp")]

use dn_core::chat::ToolSpec;
use dn_inference::prompt::tool_call_schema;

fn grammar(tool: &str) -> String {
    let spec: ToolSpec = dn_artifacts::tool_specs()
        .into_iter()
        .find(|t| t.name == tool)
        .expect("tool");
    let schema = tool_call_schema(&[spec]).to_string();
    llama_cpp_2::json_schema_to_grammar(&schema).expect("grammar")
}

/// The rules that write one whole `arguments` object (`arguments-0 ::= "{" ...`): one per form
/// the tool accepts.
fn object_rules(g: &str) -> Vec<&str> {
    g.lines()
        .filter(|l| {
            l.strip_prefix("arguments-")
                .and_then(|r| r.split_once(" ::= \"{\""))
                .is_some_and(|(n, _)| n.chars().all(|c| c.is_ascii_digit()))
        })
        .collect()
}

/// Whether the rule writes `key` outright, not inside the optional tail (`( "," ... )?`).
fn has(rule: &str, key: &str) -> bool {
    let required = rule.split(" ( ").next().unwrap_or(rule);
    required.contains(&format!("-{key}-kv"))
}

#[test]
fn a_create_call_cannot_leave_out_its_payload() {
    let g = grammar("artifact_create");
    let rules = object_rules(&g);
    assert!(!rules.is_empty(), "no object rules found in:\n{g}");
    for r in rules {
        assert!(
            has(r, "content") || has(r, "files") || has(r, "doc") || has(r, "deck"),
            "a rule that writes a create call has no payload key: {r}\n--- grammar ---\n{g}"
        );
    }
}

#[test]
fn a_rewrite_call_cannot_leave_out_its_payload() {
    let g = grammar("artifact_rewrite");
    let rules = object_rules(&g);
    assert!(!rules.is_empty(), "no object rules found in:\n{g}");
    for r in rules {
        assert!(
            has(r, "content") || has(r, "doc") || has(r, "deck"),
            "a rule that writes a rewrite call has no payload key: {r}\n--- grammar ---\n{g}"
        );
    }
}
