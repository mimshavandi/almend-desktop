//! Shared domain types for almend-desktop. Every other crate depends on these;
//! changes here are contract changes and need an ADR reference in the PR.
//!
//! Modules map to ADRs: [`model`] → ADR-0003/0005, [`chat`] → ADR-0003,
//! [`artifact`] → ADR-0004, [`capability`] → ADR-0006, [`event`] → ADR-0008,
//! [`run`], [`untrusted`] and [`chat::ModelLimits`] → ADR-0020, [`origin`] → ADR-0022.

pub mod artifact;
pub mod capability;
pub mod chat;
pub mod error;
pub mod event;
pub mod id;
pub mod model;
pub mod origin;
pub mod run;
pub mod untrusted;

pub use error::{CoreError, LimitKind, LimitWindow, RecoveryAction};

/// Reverse-DNS application id (almend.ai). Used for the Tauri bundle identifier, the
/// OS app-data directory (`dn-store`) and the keychain service name (`dn-secrets`).
/// Changing it orphans users' data and stored keys.
pub const APP_ID: &str = "ai.almend.app";
pub use id::Id;

#[cfg(all(test, feature = "ts"))]
mod ts_bindings;
