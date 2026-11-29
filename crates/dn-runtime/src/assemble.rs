//! The context assembler (ADR-0020 §2): every model call's prompt, in a fixed slot order,
//! within the model's real budget, with a record of what was left out.
//!
//! **Layout** (§2.2 as amended; byte-stable up to the conversation, §2.3):
//! 1. One system message: the system parts, the skills index, the core profile and
//!    project knowledge (untrusted blocks with the notice), in that order.
//! 2. The running summary, if any, as a second system message.
//! 3. The stored conversation. Tool results are wrapped as untrusted blocks named after
//!    their tool (`tool:<name>`, with the call id) at render time, so the store keeps them as
//!    the tool returned them.
//! 4. The new input as the last user message, preceded by retrieved items (untrusted
//!    blocks with the notice) and followed by the recap. Those two are for this turn only:
//!    the store keeps just what the person wrote.
//!
//! Tools are sorted by name. Nothing here reads a clock or makes ids, so the same parts
//! always give the same bytes.

use crate::estimate::{Estimator, request_units};
use crate::policy::{Overflow, Policy};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, ChatModel, ChatRequest, ContentPart, Role, ToolSpec};
use dn_core::run::{ContextUse, DropAction, Dropped, Slot, TokenCount};
use dn_core::untrusted::{self, SourceRef};

/// A piece of untrusted text and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub source: SourceRef,
    pub text: String,
}

/// Everything a surface wants in one model call, slot by slot.
#[derive(Clone, Debug, Default)]
pub struct Parts {
    /// The system slot: the agent prompt, shared rules, the chat's project instructions and
    /// skill, in order. Written by Demios or the person, so not quoted.
    pub system: Vec<String>,
    pub tools: Vec<ToolSpec>,
    /// The skills index. Not quoted, so only skills the person installed or Demios ships;
    /// an add-on's skill text goes in as an [`Item`].
    pub skills: Option<String>,
    /// The core profile (memory). Not quoted, so only items the person stated or
    /// confirmed (ADR-0020 §4.1); anything from third-party content goes in as an [`Item`].
    pub profile: Option<String>,
    /// Project or add-on knowledge, in priority order (dropped from the end).
    pub knowledge: Vec<Item>,
    /// The running summary of earlier turns. A model wrote it from a conversation that may
    /// hold tool and retrieved output, so it's quoted as untrusted data.
    pub summary: Option<String>,
    /// The stored conversation, oldest first, without the new input.
    pub turns: Vec<ChatMessage>,
    /// Items retrieved for this turn, best first (dropped from the end).
    pub retrieved: Vec<Item>,
    /// The new input (a user message).
    pub input: Option<ChatMessage>,
    /// What this run added after the input so far (the model's tool calls and their results),
    /// in order. Tool results are quoted like those in `turns`.
    pub continuation: Vec<ChatMessage>,
    /// The one-line task recap with the date and other changing values.
    pub recap: Option<String>,
}

/// The request to send and how it was put together.
#[derive(Clone, Debug)]
pub struct Assembled {
    pub request: ChatRequest,
    pub context: ContextUse,
    pub dropped: Vec<Dropped>,
    /// `request.messages[..stable_through]` only grows from one turn to the next (except
    /// after a compaction, or when old tool results become placeholders): what a cache can
    /// reuse.
    pub stable_through: usize,
    /// The estimate's measure, for [`Estimator::calibrate`] once the provider reports.
    pub units: f64,
}

/// Why a prompt couldn't be assembled.
#[derive(Debug, thiserror::Error)]
pub enum AssembleError {
    /// Nobody knows the model's context size; the person sets it (design: ContextSize).
    #[error("Almend doesn't know how much text {model} can read at once")]
    UnknownContext { model: String },
    /// It doesn't fit even with everything droppable left out.
    #[error("this is too long for {model}: {needed} tokens, and it reads {budget} here")]
    TooLong {
        model: String,
        needed: u32,
        budget: u32,
    },
    #[error(transparent)]
    Count(#[from] CoreError),
}

impl From<AssembleError> for CoreError {
    fn from(e: AssembleError) -> Self {
        match e {
            AssembleError::UnknownContext { model } => CoreError::ModelUnavailable {
                user_message: format!(
                    "Almend doesn't know how much text {model} can read at once, so it can't \
                     fit this chat to it."
                ),
                developer_message: format!("{model}: context size unknown"),
                recovery: vec![dn_core::RecoveryAction::SetContextSize {
                    model_ref: model.clone(),
                }],
            },
            AssembleError::TooLong {
                model,
                needed,
                budget,
            } => CoreError::ModelUnavailable {
                user_message: format!("This chat is too long for {model}."),
                developer_message: format!("{needed} input tokens, budget {budget}"),
                recovery: vec![dn_core::RecoveryAction::NewChat],
            },
            AssembleError::Count(e) => e,
        }
    }
}

fn section(items: &[Item]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let blocks: Vec<String> = items
        .iter()
        .map(|i| untrusted::block(&i.source, &i.text))
        .collect();
    Some(format!("{}\n\n{}", untrusted::NOTICE, blocks.join("\n\n")))
}

/// The request for `parts` as they stand, and its stable boundary.
fn render(parts: &Parts, template: &ChatRequest) -> (ChatRequest, usize) {
    let mut messages = Vec::new();
    // With tools, results come back as untrusted blocks: say what they are once, up front,
    // whatever the system parts hold (the answer rules may not have loaded).
    let tools_notice = (!parts.tools.is_empty()).then(|| untrusted::NOTICE.to_owned());
    let system: Vec<String> = parts
        .system
        .iter()
        .cloned()
        .chain(tools_notice)
        .chain(parts.skills.clone())
        .chain(parts.profile.clone())
        .chain(section(&parts.knowledge))
        .filter(|s| !s.trim().is_empty())
        .collect();
    if !system.is_empty() {
        messages.push(ChatMessage::text(Role::System, system.join("\n\n")));
    }
    if let Some(s) = parts.summary.as_ref().filter(|s| !s.trim().is_empty()) {
        let block = untrusted::block(&SourceRef::new("summary").attr("of", "earlier messages"), s);
        messages.push(ChatMessage::text(
            Role::System,
            format!(
                "Summary of the earlier part of this conversation.\n{}\n\n{block}",
                untrusted::NOTICE
            ),
        ));
    }
    let names = tool_names(parts.turns.iter().chain(&parts.continuation));
    messages.extend(quote_tool_results(&parts.turns, &names));
    let stable_through = messages.len();
    if let Some(input) = &parts.input {
        let mut m = input.clone();
        let mut content = Vec::new();
        if let Some(r) = section(&parts.retrieved) {
            // Blank lines between the parts: some providers join a message's parts as they
            // are (OpenAI-compatible), and the input mustn't run into what's around it.
            content.push(ContentPart::Text {
                text: format!("{r}\n\n"),
            });
        }
        content.append(&mut m.content);
        if let Some(recap) = &parts.recap {
            content.push(ContentPart::Text {
                text: format!("\n\n{recap}"),
            });
        }
        m.content = content;
        messages.push(m);
    }
    messages.extend(quote_tool_results(&parts.continuation, &names));
    let mut tools = parts.tools.clone();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    let req = ChatRequest {
        messages,
        tools,
        // What a provider may cache through (ADR-0020 §6, #511).
        cache_prefix: u32::try_from(stable_through).ok(),
        ..template.clone()
    };
    (req, stable_through)
}

/// Tool call id → tool name, from the assistant messages' calls.
pub(crate) fn tool_names<'a>(
    messages: impl Iterator<Item = &'a ChatMessage>,
) -> std::collections::HashMap<String, String> {
    messages
        .flat_map(|m| m.tool_calls.iter())
        .map(|c| (c.id.clone(), c.name.clone()))
        .collect()
}

/// The turns with each tool result's text in an untrusted block. Tool output (MCP servers,
/// the web, files) is someone else's text (ADR-0020 §2.4).
fn quote_tool_results(
    turns: &[ChatMessage],
    names: &std::collections::HashMap<String, String>,
) -> Vec<ChatMessage> {
    turns
        .iter()
        .map(|m| {
            if m.role != Role::Tool {
                return m.clone();
            }
            let id = m.tool_call_id.clone().unwrap_or_default();
            let name = names.get(&id).map_or("unknown", String::as_str);
            let source = SourceRef::new(format!("tool:{name}")).attr("call", id.clone());
            let mut q = m.clone();
            q.content = m
                .content
                .iter()
                .map(|p| match p {
                    ContentPart::Text { text } => ContentPart::Text {
                        text: untrusted::block(&source, text),
                    },
                    other => other.clone(),
                })
                .collect();
            q
        })
        .collect()
}

/// The id a dropped item is recorded under.
fn source_id(i: &Item) -> String {
    i.source.id.clone()
}

/// Puts `parts` together for `model` under `policy`. `template` carries the request's
/// other fields (model, max_tokens, reasoning, caller); its messages and tools are
/// replaced. `estimator` and `estimate_key` are used when the model can't count.
pub async fn assemble(
    model: &dyn ChatModel,
    policy: &Policy,
    parts: Parts,
    template: &ChatRequest,
    estimator: &Estimator,
    estimate_key: &str,
) -> Result<Assembled, AssembleError> {
    let name = template.model.to_string();
    let limits = model.limits(&template.model).await;
    let (Some(context), Some(source)) = (limits.context_tokens, limits.source) else {
        return Err(AssembleError::UnknownContext { model: name });
    };
    let budget = policy.budget(context, source, template.max_tokens);
    let count = |req: &ChatRequest| -> Result<(u32, TokenCount), AssembleError> {
        match model.count_tokens(req) {
            Some(n) => Ok((n?, TokenCount::ModelTokenizer)),
            None => Ok((estimator.estimate(estimate_key, req), TokenCount::Estimate)),
        }
    };

    let mut parts = parts;
    let mut dropped = Vec::new();
    let (mut req, mut stable_through) = render(&parts, template);
    let (mut used, mut counted_by) = count(&req)?;
    loop {
        if used <= budget {
            return Ok(Assembled {
                units: request_units(&req),
                request: req,
                context: ContextUse {
                    budget_tokens: budget,
                    used_tokens: used,
                    counted_by,
                    compacted: false,
                },
                dropped,
                stable_through,
            });
        }
        // Leave out the last item of the lowest-priority droppable slot that has any.
        let Some(slot) = policy.droppable.iter().copied().find(|s| has(&parts, *s)) else {
            // Then old tool results become placeholders, one at a time (ADR-0020 §2.5).
            if policy.tool_placeholders
                && let Some(source) = placeholder_one(&mut parts)
            {
                (req, stable_through) = render(&parts, template);
                let (now, how) = count(&req)?;
                dropped.push(Dropped {
                    slot: Slot::Conversation,
                    source,
                    tokens: used.saturating_sub(now),
                    action: DropAction::Placeholder,
                });
                (used, counted_by) = (now, how);
                continue;
            }
            return match policy.overflow {
                Overflow::Fail | Overflow::Compact => Err(AssembleError::TooLong {
                    model: name,
                    needed: used,
                    budget,
                }),
            };
        };
        let source = drop_one(&mut parts, slot);
        (req, stable_through) = render(&parts, template);
        let (now, how) = count(&req)?;
        dropped.push(Dropped {
            slot,
            source,
            tokens: used.saturating_sub(now),
            action: DropAction::Dropped,
        });
        (used, counted_by) = (now, how);
    }
}

/// How a placeholder starts: one already in place isn't replaced again.
const PLACEHOLDER: &str = "[An earlier result of ";

fn text_of(m: &ChatMessage) -> String {
    m.content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The kept-result ref in a cut result's note ("… ref tr_<32 hex> …", #510 step 1), if any.
/// Only that exact shape is taken, so nothing else of the tool's text gets into the
/// placeholder.
pub(crate) fn kept_ref(text: &str) -> Option<&str> {
    text.match_indices("ref tr_").find_map(|(i, _)| {
        let r = text.get(i + 4..i + 4 + 35)?;
        let lower_hex = |b: u8| b.is_ascii_hexdigit() && !b.is_ascii_uppercase();
        let ends = !text.as_bytes().get(i + 39).copied().is_some_and(lower_hex);
        (r[3..].bytes().all(lower_hex) && ends).then_some(r)
    })
}

/// The placeholder for a result of `tool` whose text was `original`.
fn placeholder_text(tool: &str, original: &str) -> String {
    let n = original.chars().count();
    let mut t = format!(
        "{PLACEHOLDER}{tool} ({n} characters) was left out to fit. Call the tool again if you \
         need it."
    );
    if let Some(r) = kept_ref(original) {
        t.push_str(&format!(
            " Its full text is kept: call tool_result_more with ref {r} and offset 0."
        ));
    }
    t.push(']');
    t
}

/// Replaces the oldest tool result that may go with a placeholder, and returns what it was
/// ("tool:<name>:<call id>"). The results after the last assistant message (the model
/// hasn't read them yet) and the last error stay (ADR-0020 §2.5). `None`: nothing left.
fn placeholder_one(p: &mut Parts) -> Option<String> {
    let names = tool_names(p.turns.iter().chain(&p.continuation));
    let n_turns = p.turns.len();
    let all: Vec<&ChatMessage> = p.turns.iter().chain(&p.continuation).collect();
    let last_assistant = all.iter().rposition(|m| m.role == Role::Assistant)?;
    let last_error = all
        .iter()
        .rposition(|m| m.role == Role::Tool && text_of(m).starts_with("Error: "));
    let i = (0..last_assistant).find(|&i| {
        all[i].role == Role::Tool
            && Some(i) != last_error
            && !text_of(all[i]).starts_with(PLACEHOLDER)
    })?;
    let m = if i < n_turns {
        &mut p.turns[i]
    } else {
        &mut p.continuation[i - n_turns]
    };
    let id = m.tool_call_id.clone().unwrap_or_default();
    let tool = names.get(&id).map_or("a tool", String::as_str).to_owned();
    let text = placeholder_text(&tool, &text_of(m));
    m.content = vec![ContentPart::Text { text }];
    Some(format!("tool:{tool}:{id}"))
}

fn has(p: &Parts, s: Slot) -> bool {
    match s {
        Slot::Retrieved => !p.retrieved.is_empty(),
        Slot::Knowledge => !p.knowledge.is_empty(),
        Slot::Profile => p.profile.is_some(),
        Slot::Skills => p.skills.is_some(),
        _ => false,
    }
}

/// Removes one item from `slot` and returns its id.
fn drop_one(p: &mut Parts, slot: Slot) -> String {
    let id = match slot {
        Slot::Retrieved => p.retrieved.pop().map(|i| source_id(&i)),
        Slot::Knowledge => p.knowledge.pop().map(|i| source_id(&i)),
        Slot::Profile => p.profile.take().map(|_| "profile".to_owned()),
        Slot::Skills => p.skills.take().map(|_| "skills".to_owned()),
        _ => None,
    };
    id.unwrap_or_default()
}
