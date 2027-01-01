// SPDX-License-Identifier: Elastic-2.0
//! The desktop app's Node features (ADR-0014, ADR-0025): this computer as the Node, pairing
//! with a Node and the devices on it, syncing with it, the Node's activity, its add-ons and
//! Connect on the Node.
//!
//! The app links this crate only with its `commercial` feature. It reaches the app's state
//! through [`host::Host`], which the app implements; the app's commands are thin wrappers
//! over the functions here.

pub mod apps_entitlement;
pub mod host;
pub mod node;
pub mod node_activity;
pub mod node_activity_run;
pub mod node_addons;
pub mod node_connect;
// The Node's control channel is a Unix socket; Windows has none yet (#261).
#[cfg(unix)]
pub mod node_own_pair;
#[cfg(not(unix))]
pub mod node_own_pair_unsupported;
#[cfg(not(unix))]
pub use node_own_pair_unsupported as node_own_pair;
pub mod node_pair;
pub mod node_role;
pub mod node_run;
pub mod node_sync;
pub mod plan;
#[cfg(test)]
mod test_host;

/// The error every command returns, shared with the app.
pub use dn_ipc as error;
/// What a chat shows about message versions, read by the app's chat screen.
pub use dn_sync_engine::chat_versions;
