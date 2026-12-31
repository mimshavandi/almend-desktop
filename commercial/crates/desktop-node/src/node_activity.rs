// SPDX-License-Identifier: Elastic-2.0
//! The paired Node's activity on this computer (#940): its rows are copied here over the
//! paired connection, and "Delete activity" asks the Node to drop them.
//!
//! The Node sends rows already redacted; this computer stores them as `source = <Node id>`
//! (so the 90-day retention, chat and all-data deletion and ADR-0022 origin removal apply to
//! the copies like any row) and remembers how far it got in the same transaction. A Node that
//! can't be reached leaves what was copied before in place.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use dn_sync::transport::{self, NodeActivityRow};
use dn_sync_engine::node_wire;
use dn_sync_engine::node_wire::ACTIVITY_PAGE_ROWS;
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

/// How far the Node's clock may be from this computer's before its rows aren't trusted to be
/// placed by time (the 90-day limit is judged by the Node's times).
const MAX_CLOCK_OFFSET_MS: i64 = 24 * 60 * 60 * 1000;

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
#[derive(Debug)]
pub(crate) enum Fail {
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

/// Where pages of a Node's rows come from.
pub(crate) trait Pages {
    async fn page(
        &mut self,
        after: i64,
    ) -> Result<(Vec<NodeActivityRow>, bool, i64), dn_sync::SyncError>;

    /// Asks the Node to drop its rows up to a Delete made `age_ms` ago: how many went, and the
    /// highest id among them.
    async fn drop_rows(&mut self, age_ms: i64) -> Result<(u64, i64), dn_sync::SyncError>;
}

struct Wire<'a, S>(&'a mut transport::Channel<S>);

impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> Pages for Wire<'_, S> {
    async fn page(
        &mut self,
        after: i64,
    ) -> Result<(Vec<NodeActivityRow>, bool, i64), dn_sync::SyncError> {
        bounded(node_wire::request_activity(
            self.0,
            after,
            ACTIVITY_PAGE_ROWS as u32,
        ))
        .await
    }

    async fn drop_rows(&mut self, age_ms: i64) -> Result<(u64, i64), dn_sync::SyncError> {
        bounded(node_wire::send_activity_drop(self.0, age_ms)).await
    }
}

/// Asks `source` for pages after the cursor and copies each in, the next request starting
/// after the last row of the one before. A Node whose clock is far from this computer's is
/// refused with a message saying so, not skipped silently.
pub(crate) async fn copy_pages(
    exec: &dn_tools::Executor,
    node: &str,
    mut after: i64,
    source: &mut impl Pages,
    done: &mut Copied,
    live: &(dyn Fn() -> bool + Sync),
) -> Result<(), Fail> {
    for _ in 0..MAX_PAGES {
        let (rows, more, node_now) = source.page(after).await?;
        // The Node's number is untrusted: no arithmetic that can overflow.
        let offset = node_now.saturating_sub(dn_store::now_ms());
        if node_now != 0 && offset.unsigned_abs() > MAX_CLOCK_OFFSET_MS as u64 {
            let hours = offset.unsigned_abs() / 3_600_000;
            return Err(Fail::Sync(dn_sync::SyncError::Refused(format!(
                "The Node's clock is {hours} hours {} this computer's. Set it right; its activity isn't copied until then.",
                if offset > 0 { "ahead of" } else { "behind" }
            ))));
        }
        let Some(last) = rows.last().map(|r| r.id) else {
            done.more = false;
            return Ok(());
        };
        let page: Vec<Row> = rows.into_iter().map(row).collect();
        if !live() {
            return Err(Fail::Stopped);
        }
        done.rows += exec.import_node_activity(node, &page).map_err(local)?;
        after = last;
        done.more = more;
        if !more {
            return Ok(());
        }
    }
    Ok(())
}

/// Tells the Node of a Delete it hasn't heard, then copies its new rows. `live` is asked before
/// the Node is told, after it has answered and before each page is stored.
async fn tell_and_copy(
    exec: &dn_tools::Executor,
    node: &str,
    source: &mut impl Pages,
    done: &mut Copied,
    live: &(dyn Fn() -> bool + Sync),
) -> Result<(), Fail> {
    if !live() {
        return Err(Fail::Stopped);
    }
    let (mut after, to_tell) = exec.node_activity_state(node).map_err(local)?;
    // Told up to the time read before sending: a Delete pressed meanwhile has a later time and
    // is still to be told.
    if let Some(before_ms) = to_tell {
        // How long ago, by this computer's clock: the Node cuts by its own.
        let age_ms = (dn_store::now_ms() - before_ms).max(0);
        let (_, up_to_id) = source.drop_rows(age_ms).await?;
        if !live() {
            return Err(Fail::Stopped);
        }
        after = after.max(up_to_id);
        exec.node_activity_dropped(node, before_ms, up_to_id)
            .map_err(local)?;
        done.dropped = true;
    }
    copy_pages(exec, node, after, source, done, live).await
}

/// What the app shows for a run that ended early; `sync` words what the Node's own answers
/// mean.
fn into_ipc(e: Fail, sync: impl FnOnce(&dn_sync::SyncError) -> IpcError) -> IpcError {
    match e {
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
        Fail::Sync(e) => sync(&e),
    }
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
        .executor()
        .ok_or_else(|| IpcError::new("activity", "Activity isn't available."))?;
    let (_, link, mut ch) = crate::node::member_channel(state).await?;
    let node = link.node.id.to_hex();
    let mut done = Copied::default();
    let result = tell_and_copy(exec, &node, &mut Wire(&mut ch), &mut done, live).await;
    let _ = ch.close().await;
    result.map_err(|e| into_ipc(e, |e| crate::node::channel_problem(&link, e)))?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::Id;

    fn wire_row(id: i64) -> NodeActivityRow {
        NodeActivityRow {
            id,
            at_ms: dn_store::now_ms() - 1000,
            capability_id: format!("mcp.s.t{id}"),
            title: format!("t{id}"),
            server_id: "s".into(),
            risk: "Read".into(),
            who_kind: "addon".into(),
            who_id: Some("brief".into()),
            who_name: Some("Brief".into()),
            job_name: None,
            approval: None,
            via_device: None,
            result: "done".into(),
            reason: None,
            arguments: None,
            fingerprint: None,
            origins: None,
        }
    }

    /// Pages by the cursor asked for, noting what was asked; the Node's clock as given.
    struct Fake {
        asked: Vec<i64>,
        node_now_offset_ms: i64,
        /// What the Node says its clock is, in place of now plus the offset.
        node_now: Option<i64>,
    }

    impl Pages for Fake {
        async fn page(
            &mut self,
            after: i64,
        ) -> Result<(Vec<NodeActivityRow>, bool, i64), dn_sync::SyncError> {
            self.asked.push(after);
            let now = self
                .node_now
                .unwrap_or_else(|| dn_store::now_ms() + self.node_now_offset_ms);
            Ok(match after {
                0 => (vec![wire_row(1), wire_row(2)], true, now),
                2 => (vec![wire_row(3)], false, now),
                other => panic!("asked for {other}: the cursor didn't move to the last row"),
            })
        }

        async fn drop_rows(&mut self, _age_ms: i64) -> Result<(u64, i64), dn_sync::SyncError> {
            Ok((0, 0))
        }
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                asked: Vec::new(),
                node_now_offset_ms: 0,
                node_now: None,
            }
        }
    }

    fn state_executor(dir: &std::path::Path) -> (Arc<AppState>, Arc<dn_tools::Executor>) {
        let st = crate::test_host::open_for_tests(&dir.join("db.sqlite3"));
        let exec = st.executor().cloned().unwrap();
        (st, exec)
    }

    #[test]
    fn each_request_starts_after_the_last_row_of_the_page_before() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-pages-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (_st, exec) = state_executor(&dir);
            let mut src = Fake {
                asked: Vec::new(),
                node_now_offset_ms: 0,
                node_now: None,
            };
            let mut done = Copied::default();
            copy_pages(&exec, "node-a", 0, &mut src, &mut done, &|| true)
                .await
                .unwrap();
            assert_eq!(src.asked, [0, 2]);
            assert_eq!((done.rows, done.more), (3, false));
            assert_eq!(exec.node_activity_state("node-a").unwrap().0, 3);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_node_whose_clock_is_far_off_is_refused_with_a_message_and_nothing_is_copied() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-clock-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (_st, exec) = state_executor(&dir);
            for offset in [100 * 24 * 3600 * 1000, -100 * 24 * 3600 * 1000] {
                let mut src = Fake {
                    asked: Vec::new(),
                    node_now_offset_ms: offset,
                    node_now: None,
                };
                let mut done = Copied::default();
                let err = copy_pages(&exec, "node-a", 0, &mut src, &mut done, &|| true)
                    .await
                    .unwrap_err();
                let Fail::Sync(dn_sync::SyncError::Refused(msg)) = err else {
                    panic!("{err:?}");
                };
                assert!(msg.contains("clock") && msg.contains("hours"), "{msg}");
                assert_eq!(done.rows, 0);
            }
            assert_eq!(exec.node_activity_state("node-a").unwrap().0, 0);
            // An hour off is fine.
            let mut src = Fake {
                asked: Vec::new(),
                node_now_offset_ms: 3_600_000,
                node_now: None,
            };
            let mut done = Copied::default();
            copy_pages(&exec, "node-a", 0, &mut src, &mut done, &|| true)
                .await
                .unwrap();
            assert_eq!(done.rows, 3);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hostile_clock_value_is_refused_without_overflowing_and_a_missing_one_is_skipped() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-hostile-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (_st, exec) = state_executor(&dir);
            for hostile in [i64::MIN, i64::MAX] {
                let mut src = Fake {
                    asked: Vec::new(),
                    node_now_offset_ms: 0,
                    node_now: Some(hostile),
                };
                let mut done = Copied::default();
                let err = copy_pages(&exec, "node-a", 0, &mut src, &mut done, &|| true)
                    .await
                    .unwrap_err();
                assert!(
                    matches!(err, Fail::Sync(dn_sync::SyncError::Refused(_))),
                    "{hostile}"
                );
                assert_eq!(done.rows, 0);
            }
            // An older minor-9 Node sends no clock (0): the check is skipped, rows copy.
            let mut src = Fake {
                asked: Vec::new(),
                node_now_offset_ms: 0,
                node_now: Some(0),
            };
            let mut done = Copied::default();
            copy_pages(&exec, "node-a", 0, &mut src, &mut done, &|| true)
                .await
                .unwrap();
            assert_eq!(done.rows, 3);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A run that finds the Node unpaired stores nothing: not before the first page, and not
    /// before a later one.
    #[test]
    fn a_stopped_run_stores_no_further_page() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-live-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (_st, exec) = state_executor(&dir);
            let fresh = || Fake {
                asked: Vec::new(),
                node_now_offset_ms: 0,
                node_now: None,
            };
            let mut done = Copied::default();
            let err = copy_pages(&exec, "node-a", 0, &mut fresh(), &mut done, &|| false)
                .await
                .unwrap_err();
            assert!(matches!(err, Fail::Stopped));
            assert_eq!(exec.node_activity_state("node-a").unwrap().0, 0);
            // Allowed for the first page, stopped before the second.
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let live = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
            let mut done = Copied::default();
            let err = copy_pages(&exec, "node-a", 0, &mut fresh(), &mut done, &live)
                .await
                .unwrap_err();
            assert!(matches!(err, Fail::Stopped));
            assert_eq!(done.rows, 2, "only the first page was stored");
            assert_eq!(exec.node_activity_state("node-a").unwrap().0, 2);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    struct Boom;

    impl Pages for Boom {
        async fn page(
            &mut self,
            _after: i64,
        ) -> Result<(Vec<NodeActivityRow>, bool, i64), dn_sync::SyncError> {
            let mut r = wire_row(1);
            r.title = "boom".into();
            Ok((vec![r], false, dn_store::now_ms()))
        }

        async fn drop_rows(&mut self, _age_ms: i64) -> Result<(u64, i64), dn_sync::SyncError> {
            Ok((0, 0))
        }
    }

    /// This computer's own database refusing is not the Node's refusal: it has its own code
    /// and words, not the raw error.
    #[test]
    fn a_database_error_is_reported_as_activity_not_as_a_refusal() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-db-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (_st, exec) = state_executor(&dir);
            exec.with_activity_connection(|c| {
                c.execute_batch(
                    "CREATE TRIGGER stop BEFORE INSERT ON tool_activity WHEN NEW.title = 'boom' \
                     BEGIN SELECT RAISE(ABORT, 'secret sqlite words'); END;",
                )
                .unwrap();
            });
            let mut done = Copied::default();
            let err = copy_pages(&exec, "node-a", 0, &mut Boom, &mut done, &|| true)
                .await
                .unwrap_err();
            assert!(matches!(err, Fail::Local(_)), "{err:?}");
            let shown = into_ipc(err, |_| panic!("not a Node answer"));
            assert_eq!(shown.code, "activity");
            assert!(!shown.message.contains("sqlite"), "{}", shown.message);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A Node that goes quiet is given up on after the reply time (paused clock: no waiting).
    #[tokio::test(start_paused = true)]
    async fn a_node_that_never_answers_is_given_up_on_after_the_reply_time() {
        let timed_out = |e: dn_sync::SyncError| matches!(&e, dn_sync::SyncError::Io(io) if io.kind() == std::io::ErrorKind::TimedOut);
        let waited = tokio::time::Instant::now();
        let err = bounded::<()>(std::future::pending()).await.unwrap_err();
        assert!(timed_out(err));
        let took = waited.elapsed();
        assert!(
            took >= std::time::Duration::from_secs(60) && took < std::time::Duration::from_secs(61),
            "{took:?}"
        );
        // A reply in time passes.
        assert_eq!(bounded(async { Ok(7) }).await.unwrap(), 7);
    }

    /// A Delete the Node was told of is recorded only if the Node is still paired when its
    /// answer comes back.
    #[test]
    fn a_stop_while_the_node_answers_a_drop_records_nothing() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-drop-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (_st, exec) = state_executor(&dir);
            exec.delete_activity().unwrap();
            let calls = std::sync::atomic::AtomicUsize::new(0);
            // Live when asked first, stopped when asked after the drop.
            let live = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
            let mut done = Copied::default();
            let err = tell_and_copy(&exec, "node-a", &mut Fake::new(), &mut done, &live)
                .await
                .unwrap_err();
            assert!(matches!(err, Fail::Stopped), "{err:?}");
            assert!(!done.dropped);
            let (_, to_tell) = exec.node_activity_state("node-a").unwrap();
            assert!(to_tell.is_some(), "the Delete is still to be told");
        });
        let _ = std::fs::remove_dir_all(dir);
    }
}
