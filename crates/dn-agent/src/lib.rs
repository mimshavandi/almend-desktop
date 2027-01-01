//! dn-agent — the model-driven tool-use loop, agent/skill manifests and the prompt
//! registry (ADR-0005).
//!
//! The loop talks to models only through [`dn_core::chat::ChatModel`] and to tools only
//! through [`ToolExecutor`], so local backends, BYOK providers, MCP tools and builtin
//! skills all plug in the same way.
//!
//! - [`manifest`]: `agent.yaml` / `skill.yaml` / prompt `manifest.yaml` loaders, validated
//!   against `schemas/*.schema.json` (T-AGT-01).
//! - [`run_loop`]: streaming, tool execution, step limit, cancellation, token accounting
//!   (T-AGT-02).
//! - [`chat_skill`]: `SKILL.md` chat skills the user picks per chat (T-SKL-01).
//! - [`PromptRegistry`]: `load_prompt("id@v1")`, active versions, `{placeholder}`
//!   rendering (T-AGT-03).

mod agent_loop;
pub mod cancel;
pub mod chat_skill;
pub mod gen_ai;
pub mod manifest;
pub mod prompt;
pub mod schema;
pub mod stop_note;
pub mod tool;
pub mod tool_search;

pub use agent_loop::{
    AgentEvent, Built, DIAG_TARGET, LoopConfig, PassThrough, RequestBuilder, RunOutcome,
    observe_event, run_loop, run_loop_with,
};
pub use cancel::CancelToken;
pub use chat_skill::ChatSkill;
pub use dn_core::run::{RunMeter, RunResult, StopReason};
pub use manifest::{AgentManifest, ManifestError, SkillKind, SkillManifest, tool_name};
pub use prompt::{Prompt, PromptError, PromptRegistry};
pub use stop_note::StopNote;
pub use tool::{BoxFuture, NoTools, ToolContext, ToolExecutor, ToolFailure, ToolOutput};
pub use tool_search::{SEARCH_TOOL, SearchingTools};
