//! The grammar a local model is held to for a tool call: the tool's name comes before its
//! arguments. llama.cpp writes object keys alphabetically, so the generated grammar wrote
//! `arguments` first; a model then had to write the arguments before it had named the tool, and
//! the first argument key it chose (`id`, `name`) decided the tool for it. Read from the
//! generated GBNF, not assumed.
#![cfg(feature = "llamacpp")]

use dn_core::chat::ToolSpec;
use dn_inference::prompt::{tool_call_schema, wrap_tool_grammar};
use serde_json::json;

fn tool(name: &str, props: serde_json::Value, required: &[&str]) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: String::new(),
        input_schema: json!({"type":"object","properties":props,"required":required,"additionalProperties":false}),
    }
}

fn grammar(specs: &[ToolSpec]) -> String {
    let raw =
        llama_cpp_2::json_schema_to_grammar(&tool_call_schema(specs).to_string()).expect("grammar");
    wrap_tool_grammar(&raw)
}

fn specs() -> Vec<ToolSpec> {
    vec![
        tool(
            "create",
            json!({"title":{"type":"string"},"content":{"type":"string"}}),
            &["title", "content"],
        ),
        tool(
            "update",
            json!({"id":{"type":"string"},"old":{"type":"string"}}),
            &["id", "old"],
        ),
        tool("guide", json!({"name":{"type":"string"}}), &["name"]),
    ]
}

/// The rules that write one whole call: both keys in the rule, the two `-kv` rules.
fn call_rules(g: &str) -> Vec<&str> {
    g.lines()
        .filter(|l| l.contains("arguments-kv") && l.contains("name-kv") && l.contains("\"{\""))
        .collect()
}

#[test]
fn every_call_rule_writes_the_name_first() {
    for set in [specs(), specs().into_iter().take(1).collect()] {
        let g = grammar(&set);
        let rules = call_rules(&g);
        assert_eq!(rules.len(), set.len(), "one call rule per tool in:\n{g}");
        for l in rules {
            assert!(
                l.find("name-kv") < l.find("arguments-kv"),
                "name must come first: {l}"
            );
        }
    }
}

#[test]
fn only_the_call_rules_change() {
    let set = specs();
    let raw = llama_cpp_2::json_schema_to_grammar(&tool_call_schema(&set).to_string()).unwrap();
    let g = grammar(&set);
    // Same rules, same text, but for the two keys swapped in each call rule.
    let strip = |s: &str| -> Vec<String> {
        let mut v: Vec<String> = s
            .lines()
            .filter(|l| !l.is_empty() && !l.contains("arguments-kv") || l.starts_with("tool-call"))
            .map(str::to_string)
            .collect();
        v.sort();
        v
    };
    let raw_rules = strip(&raw.replace("root ::=", "tool-json ::="));
    for l in strip(&g) {
        assert!(
            l.starts_with("root ::=") || l.starts_with("tool-call ::=") || raw_rules.contains(&l),
            "rule changed: {l}"
        );
    }
}

#[test]
fn a_rule_that_is_not_a_call_is_left_alone() {
    // The `arguments` object of a tool may itself have keys named `name` and `arguments`.
    let set = vec![tool(
        "t",
        json!({"arguments":{"type":"string"},"name":{"type":"string"}}),
        &["arguments", "name"],
    )];
    let g = grammar(&set);
    assert!(g.contains("\"\\\"arguments\\\"\""), "{g}");
    let args_rule = g
        .lines()
        .find(|l| l.starts_with("arguments ::="))
        .expect("arguments rule");
    assert!(
        args_rule.find("arguments-arguments-kv") < args_rule.find("arguments-name-kv"),
        "{args_rule}"
    );
}
