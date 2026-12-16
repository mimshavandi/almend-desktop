//! The paired Node's activity on this computer (#940): its rows are copied here over the
//! paired connection, and "Delete activity" asks the Node to drop them.
//!
//! The Node sends rows already redacted; this computer stores them as `source = <Node id>`
//! (so the 90-day retention, chat and all-data deletion and ADR-0022 origin removal apply to
//! the copies like any row) and remembers how far it got in the same transaction. A Node that
//! can't be reached leaves what was copied before in place.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_sync::transport::{self, ACTIVITY_PAGE_ROWS, NodeActivityRow};
use dn_tools::activity::Row;
use std::sync::Arc;

/// Most pages one run copies, so a long backlog is taken over several runs.
const MAX_PAGES: usize = 40;

/// What a run did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub rows: usize,
    /// Rows remain on the Node: run again.
    pub more: bool,
    /// The Node was told to drop its rows (a "Delete activity" it hadn't heard).
    pub dropped: bool,
}

pub(crate) fn row(r: NodeActivityRow) -> Row {
    Row {
        id: r.id,
        at_ms: r.at_ms,
        capability_id: r.capability_id,
        title: r.title,
        server_id: r.server_id,
        risk: r.risk,
        who_kind: r.who_kind,
        who_id: r.who_id,
        who_name: r.who_name,
        job_name: r.job_name,
        approval: r.approval,
        via_device: r.via_device,
        result: r.result,
        reason: r.reason,
        arguments: r.arguments,
        fingerprint: r.fingerprint,
        origins: r.origins,
    }
}

/// How long the Node has to answer one request.
const REPLY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

async fn bounded<T>(
    request: impl std::future::Future<Output = Result<T, dn_sync::SyncError>>,
) -> Result<T, dn_sync::SyncError> {
    tokio::time::timeout(REPLY_TIMEOUT, request)
        .await
        .unwrap_or_else(|_| {
            Err(dn_sync::SyncError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the Node didn't answer",
            )))
        })
}

/// Why a run ended early, apart from the Node's own answers.
enum Fail {
    Sync(dn_sync::SyncError),
    /// This computer's database refused: not the Node's doing.
    Local(String),
    /// The Node was unpaired or forgotten meanwhile: nothing more is written.
    Stopped,
}

impl From<dn_sync::SyncError> for Fail {
    fn from(e: dn_sync::SyncError) -> Self {
        Fail::Sync(e)
    }
}

fn local(e: dn_tools::error::ToolError) -> Fail {
    Fail::Local(e.developer_message)
}

/// Copies the paired Node's new activity rows here. First tells the Node to drop its rows if
/// a "Delete activity" hasn't reached it yet. `live` says whether the Node is still paired:
/// it is checked before the Node is told and before each page is stored, and a run that finds
/// it false writes nothing more.
pub async fn copy_node_activity(
    state: &Arc<AppState>,
    live: &(dyn Fn() -> bool + Sync),
) -> IpcResult<Copied> {
    let exec = state
        .executor
        .clone()
        .ok_or_else(|| IpcError::new("activity", "Activity isn't available."))?;
    let (_, link, mut ch) = crate::node::member_channel(state).await?;
    let node = link.node.id.to_hex();
    let mut done = Copied::default();
    let result: Result<(), Fail> = async {
        if !live() {
            return Err(Fail::Stopped);
        }
        let (mut after, to_tell) = exec.node_activity_state(&node).map_err(local)?;
        // Told up to the time read before sending: a Delete pressed meanwhile has a later
        // time and is still to be told.
        if let Some(before_ms) = to_tell {
            // How long ago, by this computer's clock: the Node cuts by its own.
            let age_ms = (dn_store::now_ms() - before_ms).max(0);
            let (_, up_to_id) = bounded(transport::send_activity_drop(&mut ch, age_ms)).await?;
            if !live() {
                return Err(Fail::Stopped);
            }
            after = after.max(up_to_id);
            exec.node_activity_dropped(&node, before_ms, up_to_id)
                .map_err(local)?;
            done.dropped = true;
        }
        for _ in 0..MAX_PAGES {
            let (rows, more) = bounded(transport::request_activity(
                &mut ch,
                after,
                ACTIVITY_PAGE_ROWS as u32,
            ))
            .await?;
            let Some(last) = rows.last().map(|r| r.id) else {
                done.more = false;
                return Ok(());
            };
            let page: Vec<Row> = rows.into_iter().map(row).collect();
            if !live() {
                return Err(Fail::Stopped);
            }
            done.rows += exec.import_node_activity(&node, &page).map_err(local)?;
            after = last;
            done.more = more;
            if !more {
                return Ok(());
            }
        }
        Ok(())
    }
    .await;
    let _ = ch.close().await;
    result.map_err(|e| match e {
        Fail::Stopped => IpcError::new("activity_stopped", "The Node was unpaired."),
        Fail::Local(detail) => {
            tracing::warn!("couldn't store the Node's activity: {detail}");
            IpcError::new(
                "activity",
                "Couldn't save the Node's activity on this computer.",
            )
        }
        Fail::Sync(dn_sync::SyncError::NodeTooOld { .. }) => IpcError::new(
            "node_version",
            "Your Node is too old to share its activity. Update it.",
        ),
        Fail::Sync(e) => crate::node::channel_problem(&link, &e),
    })?;
    Ok(done)
}
