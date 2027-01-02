//! The tool boundary of the agent loop (ADR-0005, ADR-0006).
//!
//! `dn-agent` defines this trait; `dn-tools` implements it for MCP tools, builtin
//! capabilities and artifact tools (approval, preflight and the ledger live there).
//! The loop never sees MCP, approval UI or risk tiers — only this trait.

use crate::CancelToken;
use dn_core::CoreError;
use dn_core::chat::{ContentPart, ToolCall, ToolSpec};
use std::future::Future;
use std::pin::Pin;

/// Boxed, `Send` future, so [`ToolExecutor`] stays object-safe (`&dyn ToolExecutor`).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Context for one tool call, passed by the agent loop.
#[derive(Clone, Debug)]
pub struct ToolContext {
    /// Agent manifest id running the loop, e.g. `assistant.default`.
    pub agent_id: String,
    /// Caller tag of the loop's model calls, e.g. `chat.reply`.
    pub caller: String,
    /// Conversation the call belongs to, if any (ledger / approval scope).
    pub conversation_id: Option<dn_core::Id>,
    /// Fresh UUIDv7 per agent run (one user turn). Scope for tool-call idempotency:
    /// key ledgers and replays on `(run_id, call.id)`, because model-provided call ids are
    /// not unique (local models reuse `call_0` or send "").
    pub run_id: dn_core::Id,
    /// 0-based model step that produced this call.
    pub step: u32,
    /// Fires when the user stops the run. Long-running tools and approval waits must honour it.
    pub cancel: CancelToken,
    /// Allowlists of capability-id patterns this call must match, one per narrowing layer
    /// (a chat skill's `allowed-tools`, an add-on handler's inherited list). Empty means no
    /// narrowing. Layers are only ever added, so a nested call can't widen what its caller
    /// was allowed (ADR-0013 §4).
    pub allowed_tools: Vec<Vec<String>>,
    /// The run belongs to an incognito chat: a tool keeps nothing of it beyond the run
    /// (#510: full tool results stay in memory and go with [`ToolExecutor::run_finished`]).
    pub incognito: bool,
    /// What the run has read from connected services (ADR-0022 Amendment A), as the host
    /// tracks it. A tool that keeps what it's given (an add-on's) starts from it.
    pub origins: dn_core::origin::Origins,
}

/// Why a tool call failed, for the person's view of it (the model sees only the text). Stored
/// with the failed result as [`ToolFailure::stored`]; an unknown or absent code reads as
/// [`ToolFailure::Failed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolFailure {
    /// The person said no to the approval.
    Declined,
    /// Nothing ran: the tool is off, held, its permission changed, the sandbox isn't set up,
    /// the same call is already running, or its server is changing its tools.
    Refused,
    /// The server couldn't be reached or didn't answer in time.
    Unreachable,
    /// It never ran: the model hit its output limit while writing the call, and goes on in
    /// smaller steps.
    CutOff,
    /// It ran and failed (or its outcome isn't known).
    Failed,
}

impl ToolFailure {
    /// Prefix of the stored code, so it can't be taken for an error note in free text.
    pub const PREFIX: &'static str = "tool_failure:";

    pub fn code(self) -> &'static str {
        match self {
            Self::Declined => "declined",
            Self::Refused => "refused",
            Self::Unreachable => "unreachable",
            Self::CutOff => "cut_off",
            Self::Failed => "failed",
        }
    }

    /// The value kept with a failed result, e.g. `tool_failure:declined`.
    pub fn stored(self) -> String {
        format!("{}{}", Self::PREFIX, self.code())
    }

    /// Reads a stored value back. Anything that isn't one of the codes, an older row with no
    /// code included, is [`ToolFailure::Failed`].
    pub fn from_stored(value: Option<&str>) -> Self {
        match value.and_then(|v| v.strip_prefix(Self::PREFIX)) {
            Some("declined") => Self::Declined,
            Some("refused") => Self::Refused,
            Some("unreachable") => Self::Unreachable,
            Some("cut_off") => Self::CutOff,
            _ => Self::Failed,
        }
    }
}

/// Result of a tool call, fed back to the model as a `Role::Tool` message.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<ContentPart>,
    /// The tool ran (or was refused) and failed in a way the model should see and may
    /// recover from (bad arguments, not found, user denied approval, ...).
    pub is_error: bool,
    /// Why it failed, when `is_error`; `None` when it worked.
    pub failure: Option<ToolFailure>,
    /// Where its content came from (ADR-0022): a connected service with a data rule, or
    /// stored content read back (past chats). The run inherits them.
    pub origins: dn_core::origin::Origins,
    /// The call asked first because the chat had read outside content, and wasn't allowed:
    /// the chat row says so (ADR-0033 §3.5).
    pub after_read: bool,
    /// Set when the tool refused the call's input (a deck that doesn't fit its schema, an id that
    /// isn't there): the reason in the tool's own words, which a stop note may repeat. Only the
    /// app's own tools set it, and only from errors whose text is the host's own.
    pub invalid_input: Option<String>,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![ContentPart::Text { text: text.into() }],
            is_error: false,
            failure: None,
            origins: dn_core::origin::Origins::new(),
            after_read: false,
            invalid_input: None,
        }
    }

    /// With the origins of what its content came from.
    pub fn with_origins(mut self, origins: dn_core::origin::Origins) -> Self {
        self.origins = origins;
        self
    }

    /// A failure of a call that ran (the host's own tools use this).
    pub fn error(text: impl Into<String>) -> Self {
        Self::failure(text, ToolFailure::Failed)
    }

    /// A failure of a call whose input the tool refused; `reason` is what a stop note may say.
    pub fn invalid_input(text: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            invalid_input: Some(reason.into()),
            ..Self::error(text)
        }
    }

    /// A failure with its reason, e.g. [`ToolFailure::Declined`].
    pub fn failure(text: impl Into<String>, why: ToolFailure) -> Self {
        Self {
            content: vec![ContentPart::Text { text: text.into() }],
            is_error: true,
            failure: Some(why),
            origins: dn_core::origin::Origins::new(),
            after_read: false,
            invalid_input: None,
        }
    }
}

/// Runs the tools a model asks for.
///
/// Contract:
/// - [`tools`](Self::tools) lists what the model may call this run; names are unique.
/// - [`execute`](Self::execute) may wait (e.g. for user approval) and must return
///   promptly with `Err(CoreError::Cancelled)` once `ctx.cancel` fires.
/// - Failures the model can react to are `Ok(ToolOutput { is_error: true, .. })`
///   (including unknown tool names); `Err` ends the whole agent run.
pub trait ToolExecutor: Send + Sync {
    fn tools(&self) -> Vec<ToolSpec>;

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>>;

    /// The run `run_id` ended, however it ended: drop anything kept only for it. The loop
    /// calls it once per run; a wrapping executor passes it on to what it wraps.
    fn run_finished(&self, _run_id: dn_core::Id) {}

    /// Whether `name` is one of the app's own tools (artifacts, data, chat search), not a tool
    /// of a connected server. The loop uses it to tell a model that could not use our tools from
    /// a connected tool that failed. The default is `false`, the safe answer: an executor that
    /// wraps another must pass this on, and one that forgets only loses the wording for the
    /// first case.
    fn is_own_tool(&self, _name: &str) -> bool {
        false
    }

    /// Whether a call to `name` only reads and needs no approval, so the loop may run it at
    /// the same time as the calls next to it. The default is `false`, the safe answer: an
    /// executor that wraps another must pass this on, and one that forgets only loses the
    /// speed.
    fn is_read_only(&self, _name: &str) -> bool {
        false
    }

    /// Whether this call may ask the person first because of what the chat has read from
    /// outside (ADR-0033 §3.5), judged now, from what was read before it. The loop runs a
    /// call beside others only if it is read-only and this is `false`: a call that asks comes
    /// up alone, in its place. What a call of the same group reads counts only for the calls
    /// after the group. The default is `false`: an executor that has no such rule has
    /// nothing to ask about.
    fn may_ask(&self, _call: &ToolCall, _ctx: &ToolContext) -> bool {
        false
    }

    /// The connected server a call to `name` goes to, if it is one that may handle only one
    /// request at a time: the loop sends one call at a time to each. `None` for a tool with
    /// no such limit.
    fn server_of(&self, _name: &str) -> Option<String> {
        None
    }
}

/// No tools: the loop degenerates to a single streamed model reply.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTools;

impl ToolExecutor for NoTools {
    fn tools(&self) -> Vec<ToolSpec> {
        Vec::new()
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async move { Ok(ToolOutput::error(format!("unknown tool `{}`", call.name))) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_stored_as_a_prefixed_code_and_anything_else_reads_as_failed() {
        for f in [
            ToolFailure::Declined,
            ToolFailure::Refused,
            ToolFailure::Unreachable,
            ToolFailure::CutOff,
            ToolFailure::Failed,
        ] {
            assert!(f.stored().starts_with("tool_failure:"));
            assert_eq!(ToolFailure::from_stored(Some(&f.stored())), f);
        }
        assert_eq!(ToolFailure::from_stored(None), ToolFailure::Failed);
        // Free text, or a bare code without the prefix, is never taken for a reason.
        assert_eq!(
            ToolFailure::from_stored(Some("declined")),
            ToolFailure::Failed
        );
        assert_eq!(
            ToolFailure::from_stored(Some("tool_failure:later")),
            ToolFailure::Failed
        );
        assert_eq!(ToolOutput::error("x").failure, Some(ToolFailure::Failed));
        assert_eq!(ToolOutput::text("x").failure, None);
    }

    #[tokio::test]
    async fn is_object_safe_and_unknown_tools_are_model_visible_errors() {
        let exec: &dyn ToolExecutor = &NoTools;
        let ctx = ToolContext {
            agent_id: "test".into(),
            caller: "chat.reply".into(),
            conversation_id: None,
            run_id: dn_core::Id::new(),
            step: 0,
            cancel: CancelToken::new(),
            allowed_tools: Vec::new(),
            incognito: false,
            origins: Default::default(),
        };
        let call = ToolCall {
            id: "c1".into(),
            name: "nope".into(),
            arguments: serde_json::json!({}),
        };
        let out = exec.execute(&call, &ctx).await.unwrap();
        assert!(out.is_error);
        assert!(exec.tools().is_empty());
    }
}
