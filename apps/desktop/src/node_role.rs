//! This computer's Node role (ADR-0025 §1, §9; the screens are #810).
//!
//! Every desktop includes the Node runtime (`dn-node`), but holds the role only once Pro or a
//! trial is activated on it. The Node's folder is `node` inside the app's data folder, with
//! its own secret store (the system keychain under the Node's service name): its keys and its
//! licence are not the app's own device keys.
//!
//! **No licence check lives here.** [`status`] and [`activate`] call `dn_node::role`, which uses
//! the functions the Node itself starts with and re-checks daily, so the app and the Node
//! can't disagree about whether the Node may work. Nothing here starts or stops the Node: it
//! listens, owns mailboxes and runs jobs only once a device is paired or a job is on (later
//! changes), and a lapsed licence keeps the role, keys and data.
//!
//! The Node engine builds only on Unix today (#261), so on Windows the role can't be taken yet
//! and says so, rather than leaving a role that can't run.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_node::config::SecretsConfig;
use dn_node::role::{Activation, RoleState, Status};
use dn_sync::identity::DeviceId;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// What Settings › Node shows about the role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum RoleView {
    /// Pro or a trial hasn't been activated on this computer.
    NotActive,
    /// This computer is the Node. `licence.state` is `ended` once the licence lapses: the
    /// role, keys and data stay, and a new licence resumes it.
    Active { licence: Status },
}

fn node_dir(state: &AppState) -> IpcResult<PathBuf> {
    state
        .data_dir()
        .map(|d| d.join("node"))
        .ok_or_else(|| IpcError::new("node_role", "this app has no data folder to keep a Node in"))
}

fn now() -> i64 {
    dn_store::now_ms() / 1000
}

fn view(state: RoleState) -> RoleView {
    match state {
        RoleState::NotActive => RoleView::NotActive,
        RoleState::Active { licence, .. } => RoleView::Active { licence },
    }
}

fn read(dir: &Path) -> IpcResult<RoleView> {
    dn_node::role::state(dir, &|k| std::env::var_os(k), now())
        .map(view)
        .map_err(|e| IpcError::new("node_role", e))
}

fn take(
    dir: &Path,
    holder: DeviceId,
    name: String,
    secrets: SecretsConfig,
    licence: &str,
) -> IpcResult<RoleView> {
    let a = Activation {
        data_dir: dir,
        name,
        holder,
        listen: dn_node::config::DEFAULT_LISTEN
            .parse()
            .expect("a fixed address"),
        time_zone: dn_node::zone::system_name(
            &|k| std::env::var_os(k),
            Path::new("/etc/localtime"),
        )
        .map_err(|e| IpcError::new("node_role", e))?,
        secrets,
    };
    dn_node::role::activate(&a, licence, &|k| std::env::var_os(k), now())
        .map_err(|e| IpcError::new("node_licence", e))?;
    read(dir)
}

/// Whether this computer holds the role: its folder has a `node.json`.
pub fn is_active(state: &AppState) -> bool {
    node_dir(state)
        .map(|d| dn_node::config::NodeConfig::path(&d).exists())
        .unwrap_or(false)
}

/// "Delete all local data" for the role: the Node's keys, licence, database and folder. Blocking
/// (the keychain). Nothing happens when this computer holds no role. The app doesn't run the
/// Node yet; when it does, it must stop it before this.
pub fn delete_all(state: &AppState) -> Result<(), String> {
    match state.data_dir() {
        Some(d) => dn_node::role::delete_all(&d.join("node"), &|k| std::env::var_os(k)),
        None => Ok(()),
    }
}

/// Where the role stands. Reads the keychain, so it runs off the async threads.
pub async fn status(state: &AppState) -> IpcResult<RoleView> {
    let dir = node_dir(state)?;
    tokio::task::spawn_blocking(move || read(&dir))
        .await
        .map_err(|e| IpcError::new("node_role", e.to_string()))?
}

/// Makes this computer the Node when `licence` is a Pro or trial licence in force.
pub async fn activate(state: &AppState, licence: String) -> IpcResult<RoleView> {
    if cfg!(windows) {
        return Err(IpcError::new(
            "node_role",
            "The Node isn't available on Windows yet (#261). Nothing was changed.",
        ));
    }
    let dir = node_dir(state)?;
    let holder = crate::node::keys(state)?.id();
    let name = crate::node::device_name();
    tokio::task::spawn_blocking(move || take(&dir, holder, name, SecretsConfig::Keychain, &licence))
        .await
        .map_err(|e| IpcError::new("node_role", e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_sync::identity::DeviceKeys;

    fn folder(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "almend-role-{tag}-{}-{}",
            std::process::id(),
            dn_store::now_ms()
        ))
    }

    /// No Node without Pro: a file that isn't a licence is refused with the Node's own words,
    /// and no Node folder, key or keychain entry is made.
    #[test]
    fn a_file_that_is_no_licence_makes_no_node() {
        let base = folder("junk");
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.join("node");
        let holder = DeviceKeys::generate().unwrap().id();
        let err = take(
            &dir,
            holder,
            "Desk".into(),
            SecretsConfig::InsecurePlaintext,
            "not a licence",
        )
        .unwrap_err();
        assert_eq!(err.code, "node_licence");
        assert!(
            err.message.contains("Nothing was changed"),
            "{}",
            err.message
        );
        assert!(!dir.exists());
        assert_eq!(read(&dir).unwrap(), RoleView::NotActive);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
