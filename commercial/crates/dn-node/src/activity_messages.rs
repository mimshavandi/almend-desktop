// SPDX-License-Identifier: Elastic-2.0
//! The activity messages on the paired channel (protocol minor 9, #940): a member reads the
//! Node's own activity rows page by page and can ask the Node to drop them. The connection
//! loop has already checked that the sender is a current member.
//!
//! Rows are sent as stored: they were redacted when written, a Sensitive call's text is
//! never sent (only its fingerprint), and copies of another device's rows are not sent on.

use super::{Shared, lock};
use dn_sync::transport::{Message, NodeActivityRow};
use dn_sync_engine::node_wire::{ACTIVITY_PAGE_BYTES, ACTIVITY_PAGE_ROWS};

/// `ActivityRequest`: the rows after `after`.
pub(super) fn page(shared: &Shared, after: i64, limit: u32) -> Message {
    let limit = (limit as usize).clamp(1, ACTIVITY_PAGE_ROWS);
    match dn_tools::activity::export_after(&lock(&shared.db), after, limit, ACTIVITY_PAGE_BYTES) {
        Ok((rows, more)) => Message::Activity {
            rows: rows.into_iter().map(wire).collect(),
            more,
            now_ms: dn_store::now_ms(),
        },
        Err(e) => {
            eprintln!("dn node: reading the activity rows failed: {e}");
            Message::Refused {
                reason: "The Node couldn't read its activity. Try again.".into(),
            }
        }
    }
}

/// `ActivityDrop`: the rows up to the desktop's time of the Delete go (what the Node wrote
/// after it stays), and a call still being written can't add one before it. The two clocks may
/// differ a little; a row within that difference is the one that may be missed.
pub(super) fn drop_before(shared: &Shared, from: &dn_sync::Device, age_ms: i64) -> Message {
    match shared.tools.executor().delete_activity_before(age_ms) {
        Ok((n, up_to_id)) => {
            eprintln!(
                "dn node: {} ({}) deleted the Node's activity ({n} rows)",
                from.name, from.id
            );
            Message::ActivityDropped {
                removed: n as u64,
                up_to_id,
            }
        }
        Err(e) => {
            eprintln!(
                "dn node: deleting the activity failed: {}",
                e.developer_message
            );
            Message::Refused {
                reason: "The Node couldn't delete its activity. Try again.".into(),
            }
        }
    }
}

fn wire(r: dn_tools::activity::Row) -> NodeActivityRow {
    NodeActivityRow {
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
