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

/// Copies the paired Node's new activity rows here. First tells the Node to drop its rows if
/// a "Delete activity" hasn't reached it yet.
pub async fn copy_node_activity(state: &Arc<AppState>) -> IpcResult<Copied> {
    let exec = state
        .executor
        .clone()
        .ok_or_else(|| IpcError::new("activity", "Activity isn't available."))?;
    let (_, link, mut ch) = crate::node::member_channel(state).await?;
    let node = link.node.id.to_hex();
    let mut done = Copied::default();
    let result: Result<(), dn_sync::SyncError> = async {
        let (mut after, to_tell) = exec
            .node_activity_state(&node)
            .map_err(|e| dn_sync::SyncError::Refused(e.developer_message))?;
        // Told up to the time read before sending: a Delete pressed meanwhile has a later
        // time and is still to be told.
        if let Some(before_ms) = to_tell {
            // How long ago, by this computer's clock: the Node cuts by its own.
            let age_ms = (dn_store::now_ms() - before_ms).max(0);
            let (_, up_to_id) = transport::send_activity_drop(&mut ch, age_ms).await?;
            after = after.max(up_to_id);
            exec.node_activity_dropped(&node, before_ms, up_to_id)
                .map_err(|e| dn_sync::SyncError::Refused(e.developer_message))?;
            done.dropped = true;
        }
        for _ in 0..MAX_PAGES {
            let (rows, more) =
                transport::request_activity(&mut ch, after, ACTIVITY_PAGE_ROWS as u32).await?;
            let Some(last) = rows.last().map(|r| r.id) else {
                done.more = false;
                return Ok(());
            };
            let page: Vec<Row> = rows.into_iter().map(row).collect();
            done.rows += exec
                .import_node_activity(&node, &page)
                .map_err(|e| dn_sync::SyncError::Refused(e.developer_message))?;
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
        dn_sync::SyncError::NodeTooOld { .. } => IpcError::new(
            "node_version",
            "Your Node is too old to share its activity. Update it.",
        ),
        e => crate::node::channel_problem(&link, &e),
    })?;
    Ok(done)
}
