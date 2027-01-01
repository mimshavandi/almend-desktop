//! The one error type the desktop app's IPC commands return. The UI gets a code, a message it may show,
//! and recovery actions from `dn-core`; developer detail stays in the backend.

use dn_core::RecoveryAction;
use serde::Serialize;

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct IpcError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recovery: Vec<RecoveryAction>,
    /// Set when a cloud model was refused for content from a service the person hasn't
    /// allowed to go there: the chat offers to allow it (#478).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consent: Option<ConsentNeeded>,
}

/// The service whose content a chat on a cloud model can't take yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConsentNeeded {
    /// The tool server's id; `None` for an origin that isn't a tool server (an add-on's
    /// consent is given through its own dialog).
    pub server_id: Option<String>,
    pub name: String,
}

impl IpcError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            recovery: vec![],
            consent: None,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }
}

impl From<dn_store::StoreError> for IpcError {
    fn from(e: dn_store::StoreError) -> Self {
        match e {
            dn_store::StoreError::NotFound(what) => Self::new("not_found", what),
            dn_store::StoreError::Invalid(what) => Self::invalid(what),
            other => {
                tracing::warn!("store error: {other}");
                Self::new("storage", "Could not read or write local data.")
            }
        }
    }
}

impl From<dn_secrets::SecretError> for IpcError {
    fn from(e: dn_secrets::SecretError) -> Self {
        use dn_secrets::SecretError as E;
        // SecretError never contains secret values.
        match e {
            E::Denied(_) => Self::new(
                "key_store_denied",
                "Access to your system keychain was denied. Allow it, then try again.",
            ),
            E::Unavailable(_) => Self::new(
                "key_store_unavailable",
                "Your system keychain isn't available, so the key can't be stored.",
            ),
            // Only a Node's passphrase store locks; the app uses the system keychain.
            E::Locked => Self::new(
                "key_store_locked",
                "The secret store is locked. Unlock it, then try again.",
            ),
            E::TooLarge { .. } | E::EmptyValue(_) | E::InvalidId(_) => Self::invalid(e.to_string()),
            E::Backend { .. } => {
                tracing::warn!("keychain error: {e}");
                Self::new("key_store", "Couldn't use your system keychain. Try again.")
            }
        }
    }
}

pub type IpcResult<T> = Result<T, IpcError>;

/// Definitions (the fact sheets' columns) as the UI is told about them.
impl From<dn_data::definitions::store::StoreError> for IpcError {
    fn from(e: dn_data::definitions::store::StoreError) -> Self {
        use dn_data::definitions::store::StoreError;
        match e {
            StoreError::Invalid(i) => IpcError::invalid(i.0),
            StoreError::Duplicate(_) | StoreError::TooMany => IpcError::invalid(e.to_string()),
            StoreError::NotFound => IpcError::new("not_found", e.to_string()),
            StoreError::Sql(_) | StoreError::Corrupt(_) => {
                tracing::warn!("definitions: {e}");
                IpcError::new("storage", "Couldn't read or save the definitions.")
            }
        }
    }
}

/// Memory as the UI is told about it.
impl From<dn_memory::MemoryError> for IpcError {
    fn from(e: dn_memory::MemoryError) -> Self {
        use dn_memory::MemoryError as E;
        match e {
            E::Off => IpcError::new("memory_off", "Memory is off. Turn it on to add memories."),
            E::NotFound(_) => IpcError::new("not_found", "That memory doesn't exist any more."),
            E::SourcesGone | E::OriginRemoved => IpcError::new("expired", e.to_string()),
            // The project it belonged to was deleted since: the same words as an Undo that ran out.
            E::ScopeGone(_) => IpcError::new("expired", "That can no longer be undone."),
            E::AliasTaken { .. } => IpcError::new("alias_taken", e.to_string()),
            E::Invalid(m) => IpcError::invalid(m),
            E::Sqlite(e) => {
                tracing::warn!("memory: {e}");
                IpcError::new("storage", "Couldn't read or save your memories.")
            }
        }
    }
}
