//! Typed errors shared across crates. User-facing text and developer detail are kept apart
//! (the earlier codebase's `CapabilityError` / `ModelUnavailableError` envelopes).

use crate::model::Capability;
use serde::{Deserialize, Serialize};

/// Something the UI can offer the user to fix an error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RecoveryAction {
    DownloadModel {
        capability: Capability,
    },
    AddProviderKey,
    ChooseModelForSlot {
        agent_id: String,
        slot_id: String,
    },
    ReconnectServer {
        server_id: String,
    },
    Retry {
        after_seconds: Option<u32>,
    },
    /// Nobody knows how much `model_ref` reads at once; the person sets it in Settings ›
    /// Models (ADR-0020 §2.1, design ContextSize). Never guessed.
    SetContextSize {
        model_ref: String,
    },
    /// The provider is limiting requests (HTTP 429; ADR-0003 Amendment A). Unlike
    /// [`Self::Retry`], nothing retries on its own: the person waits, or picks another
    /// model. Every field is parsed from the provider's headers into closed values; no
    /// header text reaches the UI or the logs. `None` where the provider doesn't say.
    RateLimited {
        kind: LimitKind,
        window: Option<LimitWindow>,
        /// How many of `of` are used, when the provider says.
        used: Option<u32>,
        of: Option<u32>,
        /// At most 7 days.
        resets_in_seconds: Option<u32>,
    },
    /// The chat is too long for the model even after summarising its earlier messages, or
    /// summarising failed (ADR-0020 §3, design SummaryMarker): the person can start a new
    /// chat. Their message is kept.
    NewChat,
}

/// What a provider's limit counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LimitKind {
    Requests,
    Tokens,
    /// The provider didn't say which limit.
    Unknown,
}

/// The period a provider's limit covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LimitWindow {
    Minute,
    Day,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum CoreError {
    /// No model is configured for this capability. Never fall back silently to another source.
    #[error("no model configured for {capability:?} (agent `{agent_id}`, slot `{slot_id}`)")]
    ModelSourceRequired {
        capability: Capability,
        agent_id: String,
        slot_id: String,
        recovery: Vec<RecoveryAction>,
    },
    #[error("model unavailable: {developer_message}")]
    ModelUnavailable {
        user_message: String,
        developer_message: String,
        recovery: Vec<RecoveryAction>,
    },
    #[error("capability `{capability_id}` failed: {developer_message}")]
    Capability {
        capability_id: String,
        user_message: String,
        developer_message: String,
        retryable: bool,
        reconnect_required: bool,
    },
    #[error("cancelled")]
    Cancelled,
}
