//! What the model reads of an artifact's earlier writes (ADR-0024 Amendment, the replayed
//! history).
//!
//! The stored chat keeps every `artifact_create`, `artifact_update` and `artifact_rewrite` call
//! as it was made, and the person sees all of it. The model, though, gets the history again on
//! every turn, so each version's full source would pile up in its context. Here the source in
//! the arguments of all but the latest write of each artifact is replaced by a short pointer;
//! the model reads the current version with `artifact_view`.
//!
//! This changes a copy made for one request. Nothing stored is touched.

use crate::protocol::{TOOL_CREATE, TOOL_REWRITE, TOOL_UPDATE, TOOL_VIEW};
use dn_core::chat::{ChatMessage, ContentPart, Role};
use serde_json::{Value, json};
use std::collections::HashMap;

/// A string argument shorter than this stays as it is: a pointer would not be shorter.
pub const SHRINK_MIN_CHARS: usize = 400;

/// What one write call did, read from its result.
struct Outcome {
    /// `Some((artifact id, version))` for a call that was saved.
    saved: Option<(String, u64)>,
}

fn outcome(text: &str) -> Outcome {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let saved = (v["ok"] == json!(true))
        .then(|| {
            Some((
                v["id"].as_str()?.to_owned(),
                v["version"].as_u64().unwrap_or(0),
            ))
        })
        .flatten();
    Outcome { saved }
}

fn result_text(m: &ChatMessage) -> String {
    m.content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            ContentPart::Image { .. } => None,
        })
        .collect()
}

/// Where a write call sits in the history: message index, call index.
type At = (usize, usize);

/// A write call: where it is, what it saved (artifact id, version), and whether its arguments
/// are a whole source (create, rewrite) rather than a patch.
type Write = (At, Option<(String, u64)>, bool);

/// Replaces the source in older artifact write calls of `history` with a pointer to
/// `artifact_view`. The latest saved write of each artifact is left whole if it is a create or
/// a rewrite (its arguments are the artifact's current source); a call that failed or never got
/// an answer carries nothing the model needs. Returns how many characters were left out.
pub fn leave_out_old_sources(history: &mut [ChatMessage]) -> usize {
    // call id → its results with the message each is in. Providers reuse ids (`call_0`) from one
    // turn to the next, so a call's result is the first one after the message that made it.
    let mut results: HashMap<&str, Vec<(usize, Outcome)>> = HashMap::new();
    for (i, m) in history.iter().enumerate() {
        if m.role == Role::Tool
            && let Some(id) = &m.tool_call_id
        {
            results
                .entry(id.as_str())
                .or_default()
                .push((i, outcome(&result_text(m))));
        }
    }
    // Every write call, in order, with what it did.
    let mut writes: Vec<Write> = Vec::new();
    for (mi, m) in history.iter().enumerate() {
        for (ci, c) in m.tool_calls.iter().enumerate() {
            if !matches!(c.name.as_str(), TOOL_CREATE | TOOL_UPDATE | TOOL_REWRITE) {
                continue;
            }
            let saved = results
                .get(c.id.as_str())
                .and_then(|r| r.iter().find(|(at, _)| *at > mi))
                .and_then(|(_, o)| o.saved.clone());
            writes.push(((mi, ci), saved, c.name != TOOL_UPDATE));
        }
    }
    // The latest saved write of each artifact.
    let mut latest: HashMap<&str, At> = HashMap::new();
    for (at, saved, _) in &writes {
        if let Some((id, _)) = saved {
            latest.insert(id.as_str(), *at);
        }
    }
    // A view is stale once its artifact has a later saved write.
    let mut stale_views: Vec<(usize, String, String)> = Vec::new();
    for (mi, m) in history.iter().enumerate() {
        for (ci, c) in m
            .tool_calls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name == TOOL_VIEW)
        {
            let Some(id) = c.arguments["id"].as_str() else {
                continue;
            };
            // A write after the view, in a later message or later in the same one.
            let changed_since = latest.get(id.trim()).is_some_and(|at| *at > (mi, ci));
            if changed_since {
                stale_views.push((mi, c.id.clone(), id.trim().to_owned()));
            }
        }
    }
    let mut left_out = 0;
    for (from, call_id, artifact) in &stale_views {
        let pointer = format!(
            "[artifact {artifact} view left out: it has changed since; call {TOOL_VIEW} for the current version]"
        );
        // Only the view's own result: the first with this id after the call.
        let own = history
            .iter()
            .enumerate()
            .find(|(i, m)| {
                *i > *from
                    && m.role == Role::Tool
                    && m.tool_call_id.as_deref() == Some(call_id.as_str())
            })
            .map(|(i, _)| i);
        for (i, m) in history.iter_mut().enumerate() {
            if Some(i) == own && result_text(m).chars().count() >= SHRINK_MIN_CHARS {
                left_out += result_text(m)
                    .chars()
                    .count()
                    .saturating_sub(pointer.chars().count());
                m.content = vec![ContentPart::Text {
                    text: pointer.clone(),
                }];
            }
        }
    }
    for (at, saved, carries_whole_source) in &writes {
        let keep = saved
            .as_ref()
            .is_some_and(|(id, _)| latest.get(id.as_str()) == Some(at) && *carries_whole_source);
        if keep {
            continue;
        }
        let pointer = match saved {
            Some((id, n)) => format!(
                "[artifact {id} v{n} source left out; call {TOOL_VIEW} for the current version]"
            ),
            None => format!(
                "[source of a call that did not save left out; call {TOOL_VIEW} if you need the current version]"
            ),
        };
        left_out += shrink(&mut history[at.0].tool_calls[at.1].arguments, &pointer);
    }
    left_out
}

/// The argument fields that hold source text.
const SOURCE_FIELDS: [&str; 4] = ["content", "doc", "old_str", "new_str"];

fn shrink(args: &mut Value, pointer: &str) -> usize {
    let Some(obj) = args.as_object_mut() else {
        return 0;
    };
    let mut gone = 0;
    for key in SOURCE_FIELDS {
        if let Some(v) = obj.get_mut(key) {
            gone += cut(v, pointer);
        }
    }
    if let Some(Value::Array(files)) = obj.get_mut("files") {
        for f in files {
            if let Some(o) = f.as_object_mut() {
                for key in ["content", "text"] {
                    if let Some(v) = o.get_mut(key) {
                        gone += cut(v, pointer);
                    }
                }
            }
        }
    }
    gone
}

/// A string (or a JSON value, for a document) over the limit becomes the pointer.
fn cut(v: &mut Value, pointer: &str) -> usize {
    let size = match v {
        Value::String(s) => s.chars().count(),
        Value::Object(_) | Value::Array(_) => v.to_string().chars().count(),
        _ => 0,
    };
    if size < SHRINK_MIN_CHARS {
        return 0;
    }
    *v = Value::String(pointer.to_owned());
    size.saturating_sub(pointer.chars().count())
}

/// The artifacts a chat already has, with ids, for the model's system text, so a follow-up
/// change reaches for `artifact_view` and `artifact_update` and not for a second
/// `artifact_create`. None when there is none. Titles are text a model or a person wrote: one
/// line, neutralised.
pub fn artifacts_note(list: &[crate::ArtifactSummary]) -> Option<String> {
    if list.is_empty() {
        return None;
    }
    let rows: Vec<String> = list
        .iter()
        .map(|a| {
            let flat: String = a
                .title
                .chars()
                .map(|c| {
                    if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            format!(
                "- \"{}\" ({}), id {}, latest version {}",
                dn_core::untrusted::neutralise(&flat.replace('"', "'")),
                crate::type_name(&a.artifact_type),
                a.id,
                a.latest_n
            )
        })
        .collect();
    Some(format!(
        "Artifacts in this chat:\n{}\nIf the person asks for a change to one of these, use \
         the lines you were already shown (call artifact_view with its id only for lines you \
         have not seen), then artifact_update; do not create it again. Call \
         artifact_create only for a separate, new artifact.",
        rows.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::chat::ToolCall;

    fn assistant(calls: Vec<ToolCall>) -> ChatMessage {
        let mut m = ChatMessage::text(Role::Assistant, "");
        m.tool_calls = calls;
        m
    }

    fn call(id: &str, name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
        }
    }

    fn result(id: &str, body: Value) -> ChatMessage {
        let mut m = ChatMessage::text(Role::Tool, body.to_string());
        m.tool_call_id = Some(id.into());
        m
    }

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";

    fn big(tag: &str) -> String {
        format!("<p>{tag}</p>\n").repeat(100)
    }

    fn arg<'a>(h: &'a [ChatMessage], m: usize, key: &str) -> &'a str {
        h[m].tool_calls[0].arguments[key].as_str().unwrap()
    }

    #[test]
    fn after_five_versions_only_the_latest_source_is_whole() {
        let mut h = vec![
            assistant(vec![call(
                "c1",
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": big("v1")}),
            )]),
            result("c1", json!({"ok": true, "id": A, "version": 1})),
        ];
        for n in 2..=5 {
            h.push(assistant(vec![call(
                &format!("c{n}"),
                TOOL_REWRITE,
                json!({"id": A, "content": big(&format!("v{n}"))}),
            )]));
            h.push(result(
                &format!("c{n}"),
                json!({"ok": true, "id": A, "version": n}),
            ));
        }
        let before: usize = h
            .iter()
            .flat_map(|m| &m.tool_calls)
            .map(|c| c.arguments.to_string().len())
            .sum();
        let gone = leave_out_old_sources(&mut h);
        let after: usize = h
            .iter()
            .flat_map(|m| &m.tool_calls)
            .map(|c| c.arguments.to_string().len())
            .sum();
        assert!(gone > 0 && after * 3 < before, "{before} -> {after}");
        // Create and rewrites 2 to 4 are pointers; the last rewrite is whole.
        assert_eq!(
            arg(&h, 0, "content"),
            format!(
                "[artifact {A} v1 source left out; call artifact_view for the current version]"
            )
        );
        assert!(arg(&h, 2, "content").contains("v2 source left out"));
        assert!(arg(&h, 6, "content").contains("v4 source left out"));
        assert_eq!(arg(&h, 8, "content"), big("v5"));
        // The structure is the same: same calls, same ids, same results.
        assert_eq!(h[0].tool_calls[0].name, TOOL_CREATE);
        assert_eq!(h[1].tool_call_id.as_deref(), Some("c1"));
    }

    #[test]
    fn each_artifact_keeps_its_own_latest() {
        let mut h = vec![
            assistant(vec![call("a", TOOL_CREATE, json!({"content": big("a")}))]),
            result("a", json!({"ok": true, "id": A, "version": 1})),
            assistant(vec![call("b", TOOL_CREATE, json!({"content": big("b")}))]),
            result("b", json!({"ok": true, "id": B, "version": 1})),
        ];
        assert_eq!(leave_out_old_sources(&mut h), 0);
        assert_eq!(arg(&h, 0, "content"), big("a"));
        assert_eq!(arg(&h, 2, "content"), big("b"));
    }

    #[test]
    fn after_an_update_no_stale_full_source_is_left_but_the_small_edit_is() {
        let mut h = vec![
            assistant(vec![call("a", TOOL_CREATE, json!({"content": big("a")}))]),
            result("a", json!({"ok": true, "id": A, "version": 1})),
            assistant(vec![call(
                "u",
                TOOL_UPDATE,
                json!({"id": A, "old_str": "<p>a</p>", "new_str": "<p>b</p>"}),
            )]),
            result("u", json!({"ok": true, "id": A, "version": 2})),
        ];
        leave_out_old_sources(&mut h);
        assert!(arg(&h, 0, "content").contains("source left out"));
        assert_eq!(arg(&h, 2, "new_str"), "<p>b</p>");
    }

    #[test]
    fn a_failed_call_is_left_out_with_no_version() {
        let mut h = vec![
            assistant(vec![call(
                "r",
                TOOL_REWRITE,
                json!({"id": A, "content": big("x")}),
            )]),
            result("r", json!({"ok": false, "error": "too large"})),
        ];
        leave_out_old_sources(&mut h);
        assert!(arg(&h, 0, "content").starts_with("[source of a call that did not save left out"));
    }

    #[test]
    fn files_and_short_arguments_are_handled() {
        let mut h = vec![
            assistant(vec![call(
                "a",
                TOOL_CREATE,
                json!({"files": [{"path": "index.tsx", "content": big("f")}, {"path": "s.ts", "content": "x"}]}),
            )]),
            result("a", json!({"ok": true, "id": A, "version": 1})),
            assistant(vec![call(
                "b",
                TOOL_REWRITE,
                json!({"id": A, "path": "s.ts", "content": big("g")}),
            )]),
            result("b", json!({"ok": true, "id": A, "version": 2})),
        ];
        leave_out_old_sources(&mut h);
        let files = h[0].tool_calls[0].arguments["files"].as_array().unwrap();
        assert!(files[0]["content"].as_str().unwrap().contains("left out"));
        assert_eq!(files[1]["content"], "x");
    }

    #[test]
    fn a_view_taken_before_a_later_write_is_left_out_and_a_current_one_stays() {
        let mut h = vec![
            assistant(vec![call("a", TOOL_CREATE, json!({"content": "x"}))]),
            result("a", json!({"ok": true, "id": A, "version": 1})),
            assistant(vec![call("v1", TOOL_VIEW, json!({"id": A}))]),
            ChatMessage::text(Role::Tool, big("shown")),
            assistant(vec![call(
                "u",
                TOOL_UPDATE,
                json!({"id": A, "old_str": "a", "new_str": "b"}),
            )]),
            result("u", json!({"ok": true, "id": A, "version": 2})),
            assistant(vec![call("v2", TOOL_VIEW, json!({"id": A}))]),
            ChatMessage::text(Role::Tool, big("now")),
        ];
        h[3].tool_call_id = Some("v1".into());
        h[7].tool_call_id = Some("v2".into());
        assert!(leave_out_old_sources(&mut h) > 0);
        assert!(result_text(&h[3]).contains("view left out"));
        assert_eq!(result_text(&h[7]), big("now"));
    }

    #[test]
    fn call_ids_reused_across_turns_are_matched_to_their_own_results() {
        // A provider that numbers calls call_0 in every turn: the second `call_0` is a failed
        // update, the first a create that saved. Each result belongs to the call before it.
        let mut h = vec![
            assistant(vec![call(
                "call_0",
                TOOL_CREATE,
                json!({"content": big("v1")}),
            )]),
            result("call_0", json!({"ok": true, "id": A, "version": 1})),
            assistant(vec![call(
                "call_0",
                TOOL_REWRITE,
                json!({"id": A, "content": big("v2")}),
            )]),
            result("call_0", json!({"ok": true, "id": A, "version": 2})),
        ];
        assert!(leave_out_old_sources(&mut h) > 0);
        assert!(arg(&h, 0, "content").contains("v1 source left out"));
        assert_eq!(arg(&h, 2, "content"), big("v2"));
    }

    #[test]
    fn a_view_and_a_write_in_one_message_leave_the_view_stale() {
        let mut h = vec![
            assistant(vec![call("a", TOOL_CREATE, json!({"content": "x"}))]),
            result("a", json!({"ok": true, "id": A, "version": 1})),
            assistant(vec![
                call("v", TOOL_VIEW, json!({"id": A})),
                call(
                    "u",
                    TOOL_UPDATE,
                    json!({"id": A, "old_str": "a", "new_str": "b"}),
                ),
            ]),
            ChatMessage::text(Role::Tool, big("shown")),
            result("u", json!({"ok": true, "id": A, "version": 2})),
        ];
        h[3].tool_call_id = Some("v".into());
        leave_out_old_sources(&mut h);
        assert!(result_text(&h[3]).contains("view left out"));
    }

    #[test]
    fn other_tools_and_messages_are_untouched() {
        let mut h = vec![
            ChatMessage::text(Role::User, big("q")),
            assistant(vec![call(
                "g",
                "artifact_guide",
                json!({"name": "artifact-doc"}),
            )]),
        ];
        let copy = h.clone();
        assert_eq!(leave_out_old_sources(&mut h), 0);
        assert_eq!(h, copy);
    }
}
