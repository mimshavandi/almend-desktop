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
pub const TOOL_NAME: &str = dn_blocks::TOOL_NAME;
/// Its capability id in the agent manifest.
pub const CAPABILITY_ID: &str = "blocks.show";

/// The longest answer a form field takes, in characters.
const MAX_ANSWER: usize = 500;

/// The tool for the model: its argument is one block, as the catalog's schema says.
pub fn tool_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_NAME.into(),
        description: dn_blocks::TOOL_DESCRIPTION.into(),
        input_schema: dn_blocks::tool_schema().clone(),
    }
}

/// Runs one call: checks the block. The block itself is drawn from the call's stored
/// arguments, so the result only says whether it was accepted.
pub fn call(arguments: &Value) -> Result<String, String> {
    dn_blocks::reply(arguments)
}

/// A model the block tool was measured on (`dn eval blocks`; the results are in
/// `evals/inline-blocks`), with the counts of that run.
pub struct Measured {
    /// The model ref and quant as the chat names it, e.g. `local:<catalogue id>`.
    pub model: &'static str,
    /// Runs that wanted a block and ended with the right component accepted, of `wanted`.
    pub right: u32,
    pub wanted: u32,
    /// Runs that should be answered in text and got a `show_block` call anyway, of `plain`.
    pub false_positives: u32,
    pub plain: u32,
}

#[cfg(test)]
use dn_blocks::{EVAL_PLAIN as PLAIN, EVAL_WANTED as WANTED};

/// The models that qualify. A model that was not measured does not get the tool, and neither
/// does one that was measured and fell short: a block shown for every request makes chats
/// worse. Not listed because they fell short: Llama 3.2 3B Q4_K_M (10 of 14 right, 12 of 12
/// false positives) and gpt-oss 20B Q4_K_M (5 of 14 right), both on the first 26-request set.
/// The two below were measured with the show_block text that names `Choices` (nine blocks),
/// `dn eval blocks --provider anthropic --repeats 3` on the 39-request set (the app's own
/// Anthropic adapter, #1203), and `dn_blocks::MEASURED_TOOL_SHA256` pins that text
/// (`evals/inline-blocks`).
pub const MEASURED: &[Measured] = &[
    Measured {
        model: "byok:anthropic:claude-haiku-5-5",
        right: 63,
        wanted: 63,
        false_positives: 0,
        plain: 54,
    },
    Measured {
        model: "byok:anthropic:claude-sonnet-5-5",
        right: 63,
        wanted: 63,
        false_positives: 0,
        plain: 54,
    },
];

impl Measured {
    pub fn qualifies(&self) -> bool {
        dn_blocks::qualifies(self.right, self.wanted, self.false_positives, self.plain)
    }
}

/// A model of the tests, so the rest of the tool can be tested without a real measurement.
#[cfg(test)]
pub const TEST_MODEL: Measured = Measured {
    model: "local:scripted",
    right: WANTED,
    wanted: WANTED,
    false_positives: 0,
    plain: PLAIN,
};

fn measured_ok(model: &str) -> bool {
    #[cfg(test)]
    if TEST_MODEL.model == model && TEST_MODEL.qualifies() {
        return true;
    }
    MEASURED.iter().any(|m| m.model == model && m.qualifies())
}

/// Whether a run offers `show_block`: the model calls tools and was measured to use blocks
/// well ([`MEASURED`]), the agent manifest allows `blocks.show`, and the chat's skill, if it
/// has one, does too.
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
    /// Chose an option of a `Choices` block, by its position in the stored block. Never the
    /// option's text: the window says which one, the engine reads what it says.
    Pick { index: usize },
}

/// A block that was used, as the window draws it: locked, with what was sent.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct SentBlock {
    pub holder_id: dn_core::Id,
    pub call_id: String,
    /// What the person typed, by field name (empty for a button).
    pub values: BTreeMap<String, String>,
    /// The words of the button or option that was pressed, so a `Choices` block can show which
    /// one. `None` for a form, and after the sent message was removed (only the fact that the
    /// block was used stays).
    pub picked: Option<String>,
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
            picked: (b.handler == "send_message")
                .then(|| b.written_by_model.into_iter().next())
                .flatten(),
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
        (Some("Choices"), BlockAction::Pick { index }) => {
            let label = c["options"]
                .get(*index)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("That option isn't in this block."))?
                .to_owned();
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

    /// What each hosted adapter sends for the tool is `flat_schema(input_schema)`: it drops a
    /// top-level `oneOf`/`anyOf` that sits beside `properties` (Anthropic and OpenAI's strict
    /// mode refuse one). The block schema must lose nothing there, and stay a size a tool list
    /// can carry.
    #[test]
    fn only_a_model_that_was_measured_and_passed_gets_the_tool() {
        let m = |right, false_positives| Measured {
            model: "x",
            right,
            wanted: WANTED,
            false_positives,
            plain: PLAIN,
        };
        // Three repeats count as the same rate as one pass.
        let triple = |right, false_positives| Measured {
            model: "x",
            right,
            wanted: WANTED * 3,
            false_positives,
            plain: PLAIN * 3,
        };
        assert!(triple(dn_blocks::MIN_RIGHT * 3, dn_blocks::MAX_FALSE_POSITIVES * 3).qualifies());
        assert!(!triple(dn_blocks::MIN_RIGHT * 3 - 1, 0).qualifies());
        assert!(m(dn_blocks::MIN_RIGHT, dn_blocks::MAX_FALSE_POSITIVES).qualifies());
        assert!(!m(dn_blocks::MIN_RIGHT - 1, 0).qualifies(), "too few right");
        assert!(
            !m(WANTED, dn_blocks::MAX_FALSE_POSITIVES + 1).qualifies(),
            "too many false positives"
        );
        // The two models measured so far fell short, and nothing unmeasured is offered.
        assert!(!measured_ok("local:llama-3.2-3b-instruct-q4_k_m"));
        assert!(measured_ok("byok:anthropic:claude-sonnet-5-5"));
        assert!(measured_ok("byok:anthropic:claude-haiku-5-5"));
        assert!(
            !measured_ok("byok:anthropic:claude-opus-5-5"),
            "not measured"
        );
        assert!(!measured_ok("local:unmeasured"));
        for e in MEASURED {
            assert!(e.qualifies(), "{} is listed but does not pass", e.model);
            assert!(e.right <= e.wanted && e.false_positives <= e.plain);
        }
    }

    #[test]
    fn the_tool_schema_goes_to_every_provider_unchanged_and_small() {
        let spec = tool_spec();
        assert_eq!(
            dn_core::chat::flat_schema(&spec.input_schema),
            spec.input_schema
        );
        let o = spec.input_schema.as_object().expect("an object schema");
        assert_eq!(o.get("type"), Some(&serde_json::json!("object")));
        for k in ["oneOf", "anyOf", "allOf", "$ref", "$defs", "$schema"] {
            assert!(!o.contains_key(k), "top level has {k}");
        }
        let bytes = serde_json::to_string(&spec).unwrap().len();
        eprintln!("show_block tool spec: {bytes} bytes");
        assert!(bytes < 16_000, "{bytes} bytes");
    }

    fn choices_holder() -> StoredMessage {
        let mut m = holder();
        m.tool_calls[0].arguments = serde_json::json!({"version":"1.0","createSurface":{"surfaceId":"s","catalogId":dn_blocks::CATALOG_ID,"components":[{"id":"root","component":"Choices","title":"Which train?","options":["08:40, direct","09:15, one change","Later"]}]}});
        m
    }

    #[test]
    fn a_pick_sends_the_stored_options_own_words_by_position() {
        let h = choices_holder();
        let p = prepare(&h, "b1", &BlockAction::Pick { index: 1 }).unwrap();
        assert_eq!(p.text, "09:15, one change");
        assert_eq!(p.send.handler, "send_message");
        assert_eq!(
            p.send.written_by_model,
            vec!["09:15, one change".to_owned()]
        );
        assert!(p.send.typed.is_empty() && p.send.names.is_empty());
        assert_eq!(p.send.holder_id, h.id);
        // A position that is not in the stored block sends nothing.
        let e = prepare(&h, "b1", &BlockAction::Pick { index: 3 }).unwrap_err();
        assert!(e.message.contains("isn't in this block"), "{e:?}");
        assert!(prepare(&h, "b1", &BlockAction::Pick { index: usize::MAX }).is_err());
    }

    #[test]
    fn a_pick_and_a_click_each_fit_only_their_own_block() {
        assert!(prepare(&choices_holder(), "b1", &BlockAction::Click).is_err());
        assert!(
            prepare(
                &choices_holder(),
                "b1",
                &BlockAction::Submit {
                    values: BTreeMap::new()
                }
            )
            .is_err()
        );
        assert!(prepare(&holder(), "b1", &BlockAction::Pick { index: 0 }).is_err());
    }

    #[test]
    fn the_window_asks_for_a_pick_by_position_only() {
        let a: BlockAction = serde_json::from_str(r#"{"kind":"pick","index":2}"#).unwrap();
        assert!(matches!(a, BlockAction::Pick { index: 2 }));
        for bad in [
            r#"{"kind":"pick"}"#,
            r#"{"kind":"pick","index":-1}"#,
            r#"{"kind":"pick","index":"x"}"#,
            r#"{"kind":"pick","text":"Later"}"#,
        ] {
            assert!(serde_json::from_str::<BlockAction>(bad).is_err(), "{bad}");
        }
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
