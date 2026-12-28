//! dn-tools — MCP client, capability wrapper, approval gate and side-effect ledger
//! (ADR-0006, tasks T-CON-01..05).
//!
//! - [`client`]: MCP over stdio and Streamable HTTP (`rmcp`), restarts and timeouts.
//! - [`capability`]: MCP tool → [`dn_core::capability::CapabilitySpec`], risk seeding,
//!   user overrides, preflight.
//! - [`approval`]: approval requests as an async channel for the UI.
//! - [`ledger`]: SQLite side-effect ledger (`tool_ledger_*` tables, [`migrations`]).
//! - [`executor`]: ties it together; the agent loop's `ToolExecutor` adapter wraps this.
//! - [`oauth`]: OAuth 2.1 (code + PKCE, discovery) for remote servers.
//! - [`agent`]: `dn_agent::ToolExecutor` for [`Executor`].
//! - [`contrast`]: the `contrast_check` tool, a WCAG contrast ratio worked out in code.
//!
//! Errors leave the crate as [`dn_core::CoreError::Capability`]. Threat model:
//! `docs/security/mcp-tools.md`.

pub mod activity;
mod activity_writer;
pub mod agent;
pub mod approval;
pub mod blocked_models;
pub mod capability;
pub mod catalogue;
pub mod client;
pub mod config;
pub mod contrast;
pub mod error;
pub mod executor;
pub mod in_process;
#[cfg(feature = "test-support")]
pub mod injection;
pub mod ledger;
pub mod narrow;
pub mod oauth;
mod outbound;
pub mod redact;
pub mod results;
mod schema_check;
pub mod secrets;
pub mod server_text;
pub mod token;
pub mod web;

pub use approval::{
    ApprovalDecision, ApprovalGate, ApprovalPrompt, ApprovalRequest, HeldGrant, PausedChoice,
    ReadKind, ReadSource, SecretIn,
};
pub use capability::{CapabilityOverride, McpCapability};
pub use client::{ConnectionStatus, McpCallOutput, McpClient, McpTool};
pub use config::{
    McpServerConfig, McpTransport, OAuthSettings, SandboxSettings, StdioSandbox, ValueRef,
};
pub use executor::{
    BuiltinCall, CallContext, CallOrigin, Executor, JobCall, PluginCall, RetryPolicy, ToolOutcome,
};
pub use in_process::{InProcessTool, PluginTool};
pub use ledger::migrations;
pub use narrow::{CapabilityResolver, Narrowed, ToolAllowlist};
pub use oauth::{
    FixedAuthServer, LoopbackRedirect, OAuthManager, PendingAuthorization, TokenCheck,
    sign_in_lock, sign_in_lock_blocking,
};
pub use secrets::{DnSecrets, MemorySecretStore, SecretStore};
pub use token::ApprovalToken;
