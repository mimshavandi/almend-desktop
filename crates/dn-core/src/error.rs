//! Typed errors shared across crates. User-facing text and developer detail are kept apart
//! (Demios `CapabilityError` / `ModelUnavailableError` envelopes).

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
    /// The chat is too long for the model even after summarising its earlier messages, or
    /// summarising failed (ADR-0020 §3, design SummaryMarker): the person can start a new
    /// chat. Their message is kept.
    NewChat,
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
