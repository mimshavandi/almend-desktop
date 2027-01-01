// SPDX-License-Identifier: Elastic-2.0
//! The Node running inside the app (ADR-0025 §1, A1). A computer that holds the role has its
//! Node's folder from the moment the licence is activated, but the Node itself, the part that
//! listens, owns mailboxes and runs jobs, is off until the person gives it a reason: the first
//! device is paired from this computer, or devices are already paired when the app opens.
//! It runs only while the app is open and stops when the app closes or the role is deleted.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use crate::node_role::{self, RoleView};
use std::path::PathBuf;
use std::sync::Arc;

fn node_dir(state: &AppState) -> IpcResult<PathBuf> {
    state
        .data_dir()
        .map(|d| d.join("node"))
        .ok_or_else(|| IpcError::new("node_run", "this app has no data folder to keep a Node in"))
}

/// Starts the Node of this computer, unless it runs. Only a computer that holds the role has
/// one to start; this checks the role, and the Node itself refuses to start without a licence
/// that can be used. The refusal says why. Nothing falls back to anything: a failed start
/// leaves nothing running, and the reason is the Node's own.
pub async fn start(state: &Arc<AppState>) -> IpcResult<()> {
    if !matches!(node_role::status(state).await?, RoleView::Active { .. }) {
        return Err(IpcError::new(
            "node_run",
            "This computer isn't your Node, so there is nothing to start.",
        ));
    }
    let dir = node_dir(state)?;
    state
        .node()
        .run
        .start(
            &dir,
            std::iter::empty(),
            &|k| std::env::var_os(k),
            Vec::new(),
            &dn_node::addons::NoModels,
        )
        .await
        .map_err(|e| IpcError::new("node_run", format!("The Node couldn't start. {e}")))
}

/// Whether the Node listens now.
pub async fn is_on(state: &AppState) -> bool {
    state.node().run.is_on().await
}

/// Stops the Node and waits until it has let go of its port, socket and database.
pub async fn stop(state: &AppState) {
    state.node().run.stop().await;
}

/// Delete all: stops the Node and its open pairing and refuses any start (the one the app's
/// launch may still have on its way included) until the returned guard is dropped. The guard
/// lifts the block however the deletion ends: done, failed, panicked or cancelled.
pub async fn block_for_delete(state: &Arc<AppState>) -> DeleteGuard {
    crate::node_own_pair::close(state).await;
    state.node().run.block().await;
    DeleteGuard(state.clone())
}

/// Keeps the Node from starting while the app's data is being deleted.
pub struct DeleteGuard(Arc<AppState>);

impl Drop for DeleteGuard {
    fn drop(&mut self) {
        self.0.node().run.allow();
    }
}

/// When the app opens: starts the Node only if devices are already paired with it. A Node
/// nobody paired stays off.
pub fn resume(state: &Arc<AppState>) {
    let Ok(dir) = node_dir(state) else { return };
    let st = state.clone();
    tauri::async_runtime::spawn(async move {
        // Reading the Node's database blocks, so it is off the launch and the async threads.
        // A read that fails leaves the Node off (nothing shows a reason to start it) and says so.
        let paired =
            tokio::task::spawn_blocking(move || dn_node::embedded::has_paired_devices(&dir))
                .await
                .map_err(|e| e.to_string())
                .and_then(|read| read);
        match paired {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                tracing::warn!("the Node wasn't started with the app: {e}");
                return;
            }
        }
        if let Err(e) = start(&st).await {
            tracing::warn!("the Node didn't start with the app: {}", e.message);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer with no role has no Node to start: it is refused with a reason and
    /// nothing runs; stopping then does nothing, and opening the app starts nothing.
    #[tokio::test]
    async fn a_computer_with_no_role_starts_nothing() {
        let base = std::env::temp_dir().join(format!(
            "almend-run-{}-{}",
            std::process::id(),
            dn_store::now_ms()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        let err = start(&state).await.unwrap_err();
        assert_eq!(err.code, "node_run");
        assert!(!is_on(&state).await);
        stop(&state).await;
        resume(&state);
        assert!(!is_on(&state).await);
        // Best effort, after the state lets go of its database: Windows won't delete an open file.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The block Delete all puts on starting the Node is lifted when its guard is dropped,
    /// however the deletion ends (here: the guard just goes out of scope).
    #[tokio::test]
    async fn the_delete_block_is_lifted_when_its_guard_is_dropped() {
        let base = std::env::temp_dir().join(format!("nr-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let state = crate::test_host::open_for_tests(&base.join("app.db"));
        let try_start = |state: Arc<AppState>, dir: PathBuf| async move {
            state
                .node()
                .run
                .start(
                    &dir,
                    std::iter::empty(),
                    &|k| std::env::var_os(k),
                    Vec::new(),
                    &dn_node::addons::NoModels,
                )
                .await
                .unwrap_err()
        };
        let dir = base.join("node");
        let guard = block_for_delete(&state).await;
        let err = try_start(state.clone(), dir.clone()).await;
        assert!(err.contains("being deleted"), "{err}");
        drop(guard);
        let err = try_start(state.clone(), dir).await;
        assert!(!err.contains("being deleted"), "{err}");
        // Best effort, after the state lets go of its database: Windows won't delete an open file.
        drop(state);
        let _ = std::fs::remove_dir_all(&base);
    }
}
