//! Inline blocks in chat (ADR-0034): the `show_block` tool, and what a click on a block sends.
//!
//! A block exists only as the argument of a `show_block` call in an assistant message. Nothing
//! in message text becomes one. A click does not send what the UI says: the engine reads the
//! block from the stored call, checks it again, and builds the message from the block's own
//! words, so the person reads what is sent (§5 rules 3 and 4). The message is stored as the
//! person's with a `from_block` marker ([`dn_store::block_send`]), the origins of the message
//! that held the block, and the model-written parts kept apart from what the person typed.

use crate::error::IpcError;
use dn_core::chat::ToolSpec;
use dn_core::untrusted::{self, SourceRef};
use dn_store::block_send::BlockSend;
use dn_store::chat::StoredMessage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// The model-facing tool name.
pub const TOOL_NAME: &str = "show_block";
/// Its capability id in the agent manifest.
pub const CAPABILITY_ID: &str = "blocks.show";

/// The longest answer a form field takes, in characters.
const MAX_ANSWER: usize = 500;

/// The tool for the model: its argument is one block, as the catalog's schema says.
pub fn tool_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_NAME.into(),
        description: "Shows one block in your answer: a chart, KPI, table, status, list, \
            progress bar, a button that sends its label as the person's next message, or a short \
            form. Use it for a number, a list, a small chart or a question with a few answers; \
            write everything else as text. A pie has at most 6 slices. All text is plain text. \
            If the call is refused, the reply lists what to fix."
            .into(),
        input_schema: dn_blocks::tool_schema().clone(),
    }
}

/// Runs one call: checks the block. The block itself is drawn from the call's stored
/// arguments, so the result only says whether it was accepted.
pub fn call(arguments: &Value) -> Result<String, String> {
    match dn_blocks::check_value(arguments) {
        Ok(_) => Ok("The block is shown.".into()),
        Err(problems) => Err(format!(
            "The block was not shown. Fix these and call {TOOL_NAME} again:\n{}",
            problems
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n")
        )),
    }
}

/// The models the block tool is offered to: only ones it was measured on (`dn eval blocks`).
/// None yet. A model that was not measured does not get it: the tool's description and schema
/// take about 1,200 tokens, which a small context cannot spare, and a block shown for every
/// request makes chats worse.
const MEASURED: &[&str] = &[];

/// A model of the tests, so the rest of the tool can be tested without a real measurement.
#[cfg(test)]
pub const TEST_MODEL: &str = "local:scripted";

fn measured_ok(model: &str) -> bool {
    #[cfg(test)]
    if model == TEST_MODEL {
        return true;
    }
    MEASURED.contains(&model)
}

/// Whether a run offers `show_block`: the model calls tools and was measured to use blocks
/// well, the agent manifest allows `blocks.show`, and the chat's skill, if it has one, does too.
pub fn offered(
    state: &crate::state::AppState,
    mode: crate::artifacts::ArtifactMode,
    model: &dn_core::model::ModelRef,
    skill: Option<&crate::skills::Skill>,
) -> bool {
    mode == crate::artifacts::ArtifactMode::Tools
        && measured_ok(&model.to_string())
        && state.agent.manifest.allows_tool(CAPABILITY_ID)
        && skill.is_none_or(|s| s.allows(CAPABILITY_ID))
}

/// What the person did on a block.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BlockAction {
    /// Pressed a button.
    Click,
    /// Submitted a form: the typed value of each field, by field name.
    Submit { values: BTreeMap<String, String> },
}

/// A block that was used, as the window draws it: locked, with what was sent.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct SentBlock {
    pub holder_id: dn_core::Id,
    pub call_id: String,
    /// What the person typed, by field name (empty for a button).
    pub values: BTreeMap<String, String>,
}

/// Every block of the chat that was used, read from the stored markers so "Sent" survives a
/// reload.
pub fn sent_blocks(
    conn: &rusqlite::Connection,
    conversation_id: dn_core::Id,
) -> Result<Vec<SentBlock>, IpcError> {
    let mut out: Vec<SentBlock> = dn_store::block_send::for_conversation(conn, conversation_id)?
        .into_values()
        .map(|b| SentBlock {
            holder_id: b.holder_id,
            call_id: b.call_id,
            values: b.names.into_iter().zip(b.typed).collect(),
        })
        .collect();
    out.sort_by(|a, b| {
        (a.holder_id.to_string(), &a.call_id).cmp(&(b.holder_id.to_string(), &b.call_id))
    });
    Ok(out)
}

/// The message a click sends, built from the stored block.
#[derive(Debug, PartialEq, Eq)]
pub struct Prepared {
    /// What the person sees, and what is stored as their message.
    pub text: String,
    pub send: BlockSend,
}

fn invalid(m: impl Into<String>) -> IpcError {
    IpcError::invalid(m)
}

/// Builds the message for `action` on the block of call `call_id` in `holder`. The block is
/// read from the stored call and checked again; the UI supplies only which call and the typed
/// values.
pub fn prepare(
    holder: &StoredMessage,
    call_id: &str,
    action: &BlockAction,
) -> Result<Prepared, IpcError> {
    if holder.redacted {
        return Err(invalid("That block's message was removed."));
    }
    if holder.role != dn_core::chat::Role::Assistant {
        return Err(invalid("Only a block the assistant showed can be used."));
    }
    let call = holder
        .tool_calls
        .iter()
        .find(|c| c.id == call_id && c.name == TOOL_NAME)
        .ok_or_else(|| invalid("That block isn't in this message."))?;
    let block = dn_blocks::check_value(&call.arguments)
        .map_err(|p| invalid(format!("That block isn't valid: {}", p.join("; "))))?;
    let c = &block.component;
    match (c["component"].as_str(), action) {
        (Some("ActionButton"), BlockAction::Click) => {
            let label = c["label"].as_str().unwrap_or_default().to_owned();
            Ok(Prepared {
                text: label.clone(),
                send: BlockSend {
                    holder_id: holder.id,
                    call_id: call_id.to_owned(),
                    handler: "send_message".into(),
                    written_by_model: vec![label],
                    typed: vec![],
                    names: vec![],
                },
            })
        }
        (Some("Form"), BlockAction::Submit { values }) => prepare_form(holder, call_id, c, values),
        _ => Err(invalid("That action doesn't fit this block.")),
    }
}

fn prepare_form(
    holder: &StoredMessage,
    call_id: &str,
    c: &Value,
    values: &BTreeMap<String, String>,
) -> Result<Prepared, IpcError> {
    let fields = c["fields"].as_array().cloned().unwrap_or_default();
    for name in values.keys() {
        if !fields.iter().any(|f| f["name"] == name.as_str()) {
            return Err(invalid(format!("The form has no field `{name}`.")));
        }
    }
    let (mut lines, mut labels, mut typed, mut names) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for f in &fields {
        let name = f["name"].as_str().unwrap_or_default();
        let label = f["label"].as_str().unwrap_or_default();
        let value = values.get(name).map(|v| v.trim()).unwrap_or_default();
        if value.is_empty() {
            if f["required"] == true {
                return Err(invalid(format!("“{label}” is required.")));
            }
            continue;
        }
        check_answer(f, label, value)?;
        lines.push(format!("{label}: {value}"));
        labels.push(label.to_owned());
        typed.push(value.to_owned());
        names.push(name.to_owned());
    }
    if lines.is_empty() {
        return Err(invalid("The form is empty."));
    }
    if let Some(title) = c["title"].as_str() {
        labels.insert(0, title.to_owned());
    }
    Ok(Prepared {
        text: lines.join("\n"),
        send: BlockSend {
            holder_id: holder.id,
            call_id: call_id.to_owned(),
            handler: "submit_form".into(),
            written_by_model: labels,
            typed,
            names,
        },
    })
}

/// What the person typed is theirs, but it is one line of plain text of a sensible length that
/// fits the field's kind.
fn check_answer(field: &Value, label: &str, value: &str) -> Result<(), IpcError> {
    if value.chars().count() > MAX_ANSWER {
        return Err(invalid(format!("“{label}” is too long.")));
    }
    if value.chars().any(char::is_control) {
        return Err(invalid(format!(
            "“{label}” must be one line of plain text."
        )));
    }
    let ok = match field["kind"].as_str() {
        Some("number") => value.parse::<f64>().is_ok_and(f64::is_finite),
        Some("email") => {
            let mut p = value.split('@');
            matches!((p.next(), p.next(), p.next()), (Some(a), Some(b), None)
                if !a.is_empty() && b.contains('.') && !value.contains(char::is_whitespace))
        }
        Some("choice") => field["options"]
            .as_array()
            .is_some_and(|o| o.iter().any(|x| x == value)),
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("“{label}” isn't a valid answer.")))
    }
}

/// How the model reads a message sent from a block: the block's own words quoted as untrusted
/// text through the one untrusted renderer (ADR-0020 §2.4), and only what the person typed as
/// theirs.
pub fn render_for_model(send: &BlockSend) -> String {
    let quoted = untrusted::block(
        &SourceRef::new("block").attr("written_by", "the assistant, in a block it showed"),
        &send.written_by_model.join("\n"),
    );
    if send.typed.is_empty() {
        format!(
            "The person pressed the button of a block you showed. The words on the button are \
             yours, quoted here as data:\n\n{}\n\n{quoted}",
            untrusted::NOTICE
        )
    } else {
        let typed: Vec<String> = send
            .typed
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{}. {v}", i + 1))
            .collect();
        format!(
            "The person filled in a form you showed. The form's title and field labels are \
             yours, quoted here as data:\n\n{}\n\n{quoted}\n\nWhat the person typed, in field \
             order:\n{}",
            untrusted::NOTICE,
            typed.join("\n")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder() -> StoredMessage {
        let mut m = StoredMessage {
            id: dn_core::Id::new(),
            conversation_id: dn_core::Id::new(),
            role: dn_core::chat::Role::Assistant,
            content: vec![],
            tool_calls: vec![],
            tool_call_id: None,
            model: None,
            status: dn_store::chat::MessageStatus::Complete,
            finish_reason: None,
            error: None,
            created_at: 1,
            updated_at: 1,
            origins: Default::default(),
            redacted: false,
            web_citations: vec![],
            search_suggestions: None,
            versions: None,
        };
        m.tool_calls = vec![dn_core::chat::ToolCall {
            id: "b1".into(),
            name: TOOL_NAME.into(),
            arguments: serde_json::json!({"version":"1.0","createSurface":{"surfaceId":"s","catalogId":dn_blocks::CATALOG_ID,"components":[{"id":"root","component":"ActionButton","label":"Go","action":{"event":{"name":"send_message"}}}]}}),
        }];
        m
    }

    #[test]
    fn a_block_on_a_redacted_message_cannot_be_clicked() {
        let mut h = holder();
        assert!(prepare(&h, "b1", &BlockAction::Click).is_ok());
        h.redacted = true;
        let e = prepare(&h, "b1", &BlockAction::Click).unwrap_err();
        assert!(e.message.contains("was removed"), "{e:?}");
        // Redaction also empties the call's arguments: refused either way.
        let mut h = holder();
        h.tool_calls[0].arguments = serde_json::json!({});
        assert!(prepare(&h, "b1", &BlockAction::Click).is_err());
    }
}
