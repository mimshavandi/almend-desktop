//! Compaction (ADR-0020 §3, #510 step 3): when a conversation reaches [`COMPACT_AT`] of its
//! budget, or no longer fits, the oldest part becomes a running summary and the recent turns
//! stay verbatim. The stored messages are never touched: the surface keeps the summary with
//! the conversation through its [`Compactor`] and the person still sees every message.

use dn_agent::{CancelToken, LoopConfig, NoTools, PassThrough, run_loop_with};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, ChatModel, ContentPart, Role};
use dn_core::model::ModelRef;
use dn_core::untrusted::{self, SourceRef};

/// The share of the budget at which the conversation is summarised.
pub const COMPACT_AT: f64 = 0.7;

/// The share of the budget the verbatim recent turns may keep after a compaction. The rest
/// is left for the summary, the other slots and the run's own steps.
const KEEP_SHARE: f64 = 0.3;

/// The summary's length limit, in output tokens.
pub const SUMMARY_MAX_TOKENS: u32 = 1024;

/// How much of one tool result the summariser reads: what a tool found is summarised from
/// its start; the full result stays stored with the chat.
const TOOL_TEXT: usize = 2_000;

/// A new running summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compaction {
    /// The summary of everything before the first verbatim message, the previous summary
    /// included.
    pub summary: String,
    /// How many of the turns the run was given (counted from the first) the summary now
    /// covers. The first verbatim message is turn `covers`.
    pub covers: usize,
}

/// The surface's side of compaction: it keeps the summary with the conversation (ADR-0020
/// §3) and tells the person it's happening. Without one, a chat that doesn't fit fails.
pub trait Compactor: Send + Sync {
    /// Called before the summary is written ("Summarising earlier messages…").
    fn summarising(&self) {}
    /// Keeps `c` with the conversation. An error fails the turn: the summary isn't used
    /// unless it's kept, so what the model read can always be shown.
    fn save(&self, c: &Compaction) -> Result<(), CoreError>;
    /// Summarising failed while the conversation still fitted (at [`COMPACT_AT`]): the turn
    /// goes on unsummarised and this run doesn't try again. When it doesn't fit, the turn
    /// fails instead.
    fn summary_failed(&self, _e: &CoreError) {}
    /// The whole conversation fits again (a model with a larger context): the summary is no
    /// longer used, and the surface forgets it, so the marker goes.
    fn cleared(&self) -> Result<(), CoreError> {
        Ok(())
    }
    /// Stops the summary call with the turn.
    fn cancel(&self) -> CancelToken {
        CancelToken::new()
    }
}

/// A rough token count for picking the cut: about 4 characters a token. The assembler's
/// own count decides whether the result fits.
fn approx_tokens(m: &ChatMessage) -> usize {
    text_of(m).chars().count() / 4 + 4
}

pub(crate) fn text_of(m: &ChatMessage) -> String {
    m.content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Where to cut `turns`: the first verbatim turn, always a message the person wrote, so a
/// tool call is never split from its result. The verbatim part keeps the last exchange
/// whole and at most [`KEEP_SHARE`] of `budget`. `None`: nothing before the last exchange
/// to summarise.
pub fn cut(turns: &[ChatMessage], budget: u32) -> Option<usize> {
    let starts: Vec<usize> = (1..turns.len())
        .filter(|&i| turns[i].role == Role::User)
        .collect();
    let last = *starts.last()?;
    let keep = (f64::from(budget) * KEEP_SHARE) as usize;
    // From the end back: the earliest exchange start whose suffix still fits `keep`.
    let mut suffix = 0;
    let mut at = last;
    for i in (1..turns.len()).rev() {
        suffix += approx_tokens(&turns[i]);
        if i < last && suffix > keep {
            break;
        }
        if i <= last && turns[i].role == Role::User {
            at = i;
        }
    }
    Some(at)
}

/// The summariser's instructions (Almend-written).
fn instructions() -> String {
    format!(
        "You write the running summary of a conversation between a person and Almend, their \
         assistant, so the conversation can go on when its earlier messages no longer fit. \
         Keep what the rest of the conversation may need: facts the person gave (names, \
         numbers, dates, places), their decisions and preferences, what they asked and what \
         was answered, what tools found that still matters, and open questions and tasks. \
         Leave out greetings and repetition. Write plain sentences, the most important first, \
         in the person's language, in at most {} words. {}",
        SUMMARY_MAX_TOKENS * 3 / 5,
        untrusted::NOTICE
    )
}

/// The messages as a transcript for the summariser.
fn transcript(turns: &[ChatMessage], names: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::new();
    for m in turns {
        let text = text_of(m);
        match m.role {
            Role::User => out.push_str(&format!("Person: {text}\n\n")),
            Role::Assistant => {
                if !text.trim().is_empty() {
                    out.push_str(&format!("Almend: {text}\n\n"));
                }
                for c in &m.tool_calls {
                    out.push_str(&format!("Almend used the tool {}.\n\n", c.name));
                }
            }
            Role::Tool => {
                let tool = m
                    .tool_call_id
                    .as_ref()
                    .and_then(|id| names.get(id))
                    .map_or("a tool", String::as_str);
                let n = text.chars().count();
                let shown: String = text.chars().take(TOOL_TEXT).collect();
                let more = if n > TOOL_TEXT {
                    format!(" [{} more characters not shown]", n - TOOL_TEXT)
                } else {
                    String::new()
                };
                out.push_str(&format!("Result of {tool}: {shown}{more}\n\n"));
            }
            Role::System => {}
        }
    }
    out
}

/// Writes the new running summary of `previous` and `turns` with `model`, the chat's own
/// model (no other model is tried). Fails on an empty answer.
pub async fn summarise(
    backend: &dyn ChatModel,
    model: &ModelRef,
    previous: Option<&str>,
    turns: &[ChatMessage],
    cancel: &CancelToken,
) -> Result<String, CoreError> {
    let names = crate::assemble::tool_names(turns.iter());
    let mut request = String::new();
    if let Some(p) = previous.filter(|p| !p.trim().is_empty()) {
        request.push_str("The summary so far:\n");
        request.push_str(&untrusted::block(
            &SourceRef::new("summary").attr("of", "earlier messages"),
            p,
        ));
        request.push_str("\n\nThe messages after it:\n");
    } else {
        request.push_str("The messages:\n");
    }
    request.push_str(&untrusted::block(
        &SourceRef::new("conversation"),
        &transcript(turns, &names),
    ));
    request.push_str("\n\nWrite the updated summary of all of it.");
    let mut cfg = LoopConfig::new("assistant.summary", model.clone());
    cfg.caller = "chat.summary".into();
    cfg.max_steps = 1;
    cfg.max_tokens = Some(SUMMARY_MAX_TOKENS);
    let history = vec![
        ChatMessage::text(Role::System, instructions()),
        ChatMessage::text(Role::User, request),
    ];
    let out = run_loop_with(
        backend,
        &NoTools,
        &cfg,
        history,
        &PassThrough,
        cancel,
        &mut |_| {},
    )
    .await?;
    let text = out.final_text.trim().to_owned();
    if text.is_empty() {
        return Err(CoreError::ModelUnavailable {
            user_message: "the model wrote an empty summary".into(),
            developer_message: "empty summary".into(),
            recovery: vec![],
        });
    }
    Ok(text)
}

/// The error when the conversation doesn't fit and summarising it failed: nothing is
/// dropped silently (design: SummaryMarker, "Couldn't summarise").
pub(crate) fn failed(model: &str, why: &CoreError) -> CoreError {
    let reason = match why {
        CoreError::ModelUnavailable { user_message, .. } => user_message.clone(),
        other => other.to_string(),
    };
    let reason = reason.trim_end_matches('.');
    CoreError::ModelUnavailable {
        user_message: format!(
            "This chat is too long for {model}, and summarising the earlier messages failed: \
             {reason}."
        ),
        developer_message: format!("compaction failed: {why}"),
        recovery: vec![
            dn_core::RecoveryAction::Retry {
                after_seconds: None,
            },
            dn_core::RecoveryAction::NewChat,
        ],
    }
}
