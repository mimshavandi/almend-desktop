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

/// Whether `lhs` names the rule of one whole call: `tool-json` (one tool) or `alternative-<n>`.
fn is_call_rule(lhs: &str) -> bool {
    lhs == "tool-json"
        || lhs
            .strip_prefix("alternative-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The rules that write one whole call (not `tool-json ::= alternative-0 | ...`).
fn call_rules(g: &str) -> Vec<&str> {
    g.lines()
        .filter(|l| {
            l.split_once(" ::= ")
                .is_some_and(|(lhs, rhs)| is_call_rule(lhs) && rhs.starts_with("\"{\""))
        })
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
    let raw = raw.replace("root ::=", "tool-json ::=");
    let g = wrap_tool_grammar(
        &llama_cpp_2::json_schema_to_grammar(&tool_call_schema(&set).to_string()).unwrap(),
    );
    let raw_lines: Vec<&str> = raw.lines().filter(|l| !l.is_empty()).collect();
    // Our two added rules lead the wrapped grammar; the rest has the raw grammar's line count.
    let new_lines: Vec<&str> = g
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with("root ::=") && !l.starts_with("tool-call ::="))
        .collect();
    assert_eq!(raw_lines.len(), new_lines.len());
    for (before, after) in raw_lines.iter().zip(&new_lines) {
        let lhs = before.split_once(" ::= ").map_or("", |(l, _)| l);
        let is_call = before
            .split_once(" ::= ")
            .is_some_and(|(_, rhs)| rhs.starts_with("\"{\""))
            && is_call_rule(lhs);
        if is_call {
            // The raw rule with the two key tokens swapped.
            let (_, rhs) = before.split_once(" ::= ").unwrap();
            let t: Vec<&str> = rhs.split(' ').collect();
            let swapped = [t[0], t[1], t[5], t[3], t[4], t[2], t[6], t[7]].join(" ");
            assert_eq!(*after, format!("{lhs} ::= {swapped}"));
        } else {
            assert_eq!(before, after, "a rule that is not a call changed");
        }
    }
}

#[test]
fn a_nested_object_with_name_and_arguments_keys_is_not_counted_or_changed() {
    let mut set = specs();
    set.push(tool(
        "nested",
        json!({"opts":{"type":"object","properties":{"name":{"type":"string"},"arguments":{"type":"string"}},
            "required":["name","arguments"],"additionalProperties":false}}),
        &["opts"],
    ));
    let g = grammar(&set);
    assert_eq!(call_rules(&g).len(), set.len(), "{g}");
    for l in call_rules(&g) {
        assert!(
            l.find("name-kv") < l.find("arguments-kv"),
            "name must come first: {l}"
        );
    }
    let nested = g
        .lines()
        .find(|l| l.contains("-opts ::=") || l.contains("opts ::= \"{\""))
        .expect("the nested object's rule");
    assert!(
        nested.find("arguments-kv") < nested.find("name-kv"),
        "{nested}"
    );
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
