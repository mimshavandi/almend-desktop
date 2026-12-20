//! Sync with the paired Node, in the background (docs/design/dn-sync.md §9, §14 step 4).
//!
//! - Sync runs only while a Node is paired: it starts when pairing finishes and when the
//!   app opens with a Node paired, and stops on Unpair, Forget and Delete all, which also
//!   end change logging and delete the group keys and what sync kept ([`leave`]).
//! - A round runs every [`INTERVAL_SECS`], and at once on "Sync now".
//! - A failed round is shown in Settings › Devices. It's tried again after a growing pause,
//!   at most [`MAX_FAILURES`] times in a row; then sync stops until "Sync now". A failure
//!   that waiting won't fix (this computer was removed, the Node's key or version doesn't
//!   match, the Node refused) stops it at once.
//! - The round lets go of the database between batches, so a first sync of a long history
//!   doesn't block the app.

use crate::state::AppState;
use dn_sync::SyncError;
use dn_sync::identity::DeviceKeys;
use dn_sync::link::{self, NodeLink};
use dn_sync::records::store_collections;
use dn_sync::session::{self, Device, Report};
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Time between rounds while all is well.
pub const INTERVAL_SECS: u64 = 60;
/// Failed rounds in a row before sync stops and waits for "Sync now".
pub const MAX_FAILURES: u32 = 5;
/// The first pause after a failure; it doubles each time.
const FIRST_RETRY_SECS: u64 = 5;
/// The longest a round may take before it counts as failed.
const ROUND_SECS: u64 = 15 * 60;

/// Where sync stands, for Settings › Devices.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// No Node paired.
    #[default]
    Off,
    Syncing,
    /// The last round worked; the next comes on its own.
    UpToDate,
    /// The last round failed; it's tried again after a pause.
    Retrying,
    /// Sync stopped after a failure; "Sync now" tries again.
    Stopped,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SyncStatus {
    pub state: SyncState,
    /// Unix milliseconds of the last round that worked.
    pub last_synced_at: Option<i64>,
    /// Failed rounds in a row.
    pub failures: u32,
    /// Why the last round failed, in the user's words.
    pub error: Option<String>,
    /// Changes from other devices applied in the last round that worked.
    pub applied: usize,
    /// When sync stopped because this device keeps message versions: the devices to update
    /// or remove first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held_by: Vec<BehindDevice>,
}

/// A device the group waits for before message versions turn on: it was last seen below
/// protocol minor 10.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BehindDevice {
    /// Its device id (hex), for Remove.
    pub id: String,
    /// As versions notices show it (`dn_sync::versions::shown_name`).
    pub name: String,
    /// It can be removed from the group: any member but the Node.
    pub removable: bool,
}

/// A message continued on two or more devices at the same time: the versions that continue
/// it, and those devices' names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatFork {
    pub messages: Vec<dn_core::Id>,
    pub devices: Vec<String>,
}

/// What a chat shows about message versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatVersions {
    /// Edit keeps versions on this device.
    pub on: bool,
    /// The most versions a message keeps.
    pub max: usize,
    /// With versions off: the devices to update before they turn on, by name. Empty before
    /// the first sync, and with no Node.
    pub behind: Vec<BehindDevice>,
    pub forks: Vec<ChatFork>,
}

/// The group's chain as this device holds it, if a Node is paired.
fn chain(db: &rusqlite::Connection) -> Result<Option<dn_sync::membership::Chain>, String> {
    let Some(l) = link::get(db).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    dn_sync::membership::load(db, &l.node.keys).map_err(|e| e.to_string())
}

/// The members last seen below minor 10, by name. This device is at this build's minor, so
/// it is never one of them.
pub fn behind(db: &rusqlite::Connection) -> Result<Vec<BehindDevice>, String> {
    let Some(chain) = chain(db)? else {
        return Ok(Vec::new());
    };
    let minors = dn_sync::versions::group_minors(db).map_err(|e| e.to_string())?;
    if minors.is_empty() {
        return Ok(Vec::new());
    }
    let mut out: Vec<BehindDevice> = chain
        .current_members()
        .filter(|(id, _)| {
            minors.get(&id.to_hex()).copied().unwrap_or(0) < dn_sync::versions::VERSIONS_MINOR
        })
        .map(|(id, m)| BehindDevice {
            id: id.to_hex(),
            name: dn_sync::versions::shown_name(&m.name),
            removable: m.kind != dn_sync::devices::DeviceKind::Node,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// What the chat `conversation_id` shows about versions.
pub fn chat_versions(
    db: &rusqlite::Connection,
    conversation_id: dn_core::Id,
) -> Result<ChatVersions, String> {
    let store = |e: dn_store::StoreError| e.to_string();
    let on = dn_store::chat::versions_on(db).map_err(store)?;
    let behind = if on { Vec::new() } else { behind(db)? };
    let mut forks = Vec::new();
    let chat = conversation_id.to_string();
    let found = dn_sync::versions::forks(db, &chat).map_err(|e| e.to_string())?;
    if !found.is_empty() {
        let chain = chain(db)?;
        for (after, devices) in found {
            // Versions deleted since (removed, expired or purged): the fork is forgotten.
            let held = dn_store::sync_rows::continuing(db, &chat, &after).map_err(store)?;
            if held.len() < 2 {
                dn_sync::versions::forget_fork(db, &after).map_err(|e| e.to_string())?;
                continue;
            }
            let names: Vec<String> = devices
                .iter()
                .filter_map(|d| dn_sync::identity::DeviceId::from_hex(d))
                .filter_map(|d| {
                    chain
                        .as_ref()?
                        .member(d)
                        .map(|m| dn_sync::versions::shown_name(&m.name))
                })
                .collect();
            if names.len() < devices.len() {
                tracing::warn!("a fork names a device this device doesn't know; not shown");
                continue;
            }
            let messages = held
                .iter()
                .filter_map(|id| crate::search_suggestions::parse_id(id))
                .collect();
            forks.push(ChatFork {
                messages,
                devices: names,
            });
        }
    }
    Ok(ChatVersions {
        on,
        max: dn_store::chat::MAX_VERSIONS,
        behind,
        forks,
    })
}

/// The background task and its status.
#[derive(Default)]
pub struct SyncControl {
    status: Mutex<SyncStatus>,
    wake: tokio::sync::Notify,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    /// Bumped when sync ends, under the database lock: work of an earlier task that is
    /// still running (on a blocking thread) sees it and writes nothing.
    generation: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl SyncControl {
    pub fn status(&self) -> SyncStatus {
        lock(&self.status).clone()
    }

    fn set(&self, f: impl FnOnce(&mut SyncStatus)) {
        f(&mut lock(&self.status));
    }

    /// Stops the task (between two awaits: never inside a database write).
    fn stop(&self) {
        if let Some(t) = lock(&self.task).take() {
            t.abort();
        }
        *lock(&self.status) = SyncStatus::default();
    }
}

/// Message versions with no Node paired: on, since no other device has to show them. With
/// a Node, sync turns them on once the group has them on (dn-sync.md §6.3.1).
pub fn versions_when_unpaired(db: &rusqlite::Connection) -> Result<(), String> {
    if link::get(db).map_err(|e| e.to_string())?.is_none() {
        dn_store::chat::turn_versions_on(db).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Message versions once a Node is paired: off until the group has them on, unless this
/// device already keeps versions; then its first sync sends nothing and names the device to
/// update or remove.
pub fn versions_when_paired(db: &rusqlite::Connection) -> Result<(), String> {
    let store = |e: dn_store::StoreError| e.to_string();
    if !dn_sync::versions::seen(db).map_err(|e| e.to_string())?
        && !dn_store::chat::holds_versions(db).map_err(store)?
    {
        dn_store::chat::set_versions_on(db, false).map_err(store)?;
    }
    Ok(())
}

/// Starts the background task if a Node is paired and it isn't running.
pub fn start(state: &Arc<AppState>) {
    let paired = state
        .db()
        .ok()
        .and_then(|db| link::get(&db).ok().flatten())
        // A Node reached only through a Relay has no address to sync with yet.
        .is_some_and(|l| l.address.is_some());
    if !paired {
        return;
    }
    let control = &state.node.sync;
    let mut task = lock(&control.task);
    if task.is_some() {
        return;
    }
    let st = state.clone();
    let generation = control.generation.load(Ordering::SeqCst);
    *task = Some(tauri::async_runtime::spawn(async move {
        run_loop(st, generation).await
    }));
}

/// "Sync now": a round at once; after sync stopped, it starts again.
pub fn sync_now(state: &Arc<AppState>) {
    let running = lock(&state.node.sync.task).is_some();
    if running {
        state.node.sync.wake.notify_one();
    } else {
        start(state);
    }
}

/// Stops the task and waits until it has ended, so nothing of a round still running
/// (a key kept, a table written) lands after [`leave`]. Call it before `leave`.
pub async fn stop_and_wait(state: &AppState) {
    let control = &state.node.sync;
    control.generation.fetch_add(1, Ordering::SeqCst);
    let task = lock(&control.task).take();
    if let Some(t) = task {
        t.abort();
        let _ = t.await;
    }
    *lock(&control.status) = SyncStatus::default();
}

/// Ends sync with the Node: stops the task, stops change logging, and deletes the group
/// keys and what sync kept. Call it before the link is forgotten, after
/// [`stop_and_wait`]. Returns `false` when some group keys may remain in the keychain,
/// because the stored chain naming them can't be read: the caller says so.
pub fn leave(state: &AppState) -> Result<bool, String> {
    state.node.sync.stop();
    let db = state.db().map_err(|e| e.message)?;
    // Under the lock: a round's blocking step that starts after this does nothing.
    state.node.sync.generation.fetch_add(1, Ordering::SeqCst);
    let all_keys = match link::get(&db) {
        Ok(Some(l)) => {
            session::reset(&db, &*state.keys.store, &l.node.keys).map_err(|e| e.to_string())?
        }
        Ok(None) => true,
        // A record that can't be read (its Node's entry is gone, or its id is damaged) must
        // still be forgettable: what sync kept in the database goes, and the group keys
        // the stored chain names (read without the Node's key).
        Err(SyncError::UnknownDevice) => {
            tracing::warn!("forgetting a Node whose pairing record can't be read");
            session::reset_unreadable(&db, &*state.keys.store).map_err(|e| e.to_string())?
        }
        Err(e) => return Err(e.to_string()),
    };
    if !all_keys {
        tracing::warn!(
            "the stored membership chain can't be read, so its group keys could not be named \
             and may remain in the keychain"
        );
    }
    dn_store::sync_rows::disable(&db).map_err(|e| e.to_string())?;
    // No group any more: versions are this device's alone.
    dn_store::chat::turn_versions_on(&db).map_err(|e| e.to_string())?;
    Ok(all_keys)
}

/// The devices to update or remove before this device, which keeps versions, can sync.
fn held_by(state: &Arc<AppState>) -> Vec<BehindDevice> {
    let found = state
        .db()
        .map_err(|e| e.message.clone())
        .and_then(|db| behind(&db));
    match found {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!("couldn't list the devices holding message versions back: {e}");
            Vec::new()
        }
    }
}

/// Whether waiting won't help: sync stops at once.
fn lasting(e: &SyncError) -> bool {
    matches!(
        e,
        SyncError::Removed
            | SyncError::Refused(_)
            | SyncError::VersionsHeld(_)
            | SyncError::NodeKeyMismatch
            | SyncError::VersionMismatch(_)
            | SyncError::ForkedChain
            | SyncError::Equivocation(_)
            | SyncError::DamagedKeys(_)
    )
}

fn message(e: &SyncError) -> String {
    match e {
        SyncError::Removed => {
            "Your Node removed this computer. Forget the Node here, then pair again.".into()
        }
        SyncError::Refused(reason) => format!("Your Node refused to sync: {reason}."),
        SyncError::VersionsHeld(name) => format!(
            "Update {name}, or remove it, first. This device keeps message versions, and \
             {name} can't show them yet."
        ),
        SyncError::NodeKeyMismatch => "The device at your Node's address isn't your Node. \
             Sync stopped; check the Node, then choose Sync now."
            .into(),
        SyncError::Io(_) => {
            "Couldn't reach your Node. Check that it's running and on the same network or VPN."
                .into()
        }
        other => other.to_string(),
    }
}

async fn run_loop(state: Arc<AppState>, generation: u64) {
    let control = &state.node.sync;
    loop {
        control.set(|s| s.state = SyncState::Syncing);
        let result =
            tokio::time::timeout(Duration::from_secs(ROUND_SECS), round(&state, generation))
                .await
                .unwrap_or(Err(SyncError::Io(std::io::ErrorKind::TimedOut.into())));
        let pause = match result {
            Ok(report) => {
                if report.skipped > 0 {
                    tracing::warn!(
                        "sync skipped {} record(s) from other devices as invalid",
                        report.skipped
                    );
                }
                control.set(|s| {
                    *s = SyncStatus {
                        state: SyncState::UpToDate,
                        last_synced_at: Some(dn_store::now_ms()),
                        failures: 0,
                        error: None,
                        applied: report.applied,
                        held_by: Vec::new(),
                    }
                });
                after_purge(&state, &report).await;
                Some(Duration::from_secs(INTERVAL_SECS))
            }
            Err(e) => {
                tracing::warn!("sync with the Node failed: {e}");
                let mut failures = 0;
                control.set(|s| {
                    s.failures += 1;
                    failures = s.failures;
                    s.error = Some(message(&e));
                    s.held_by = match &e {
                        SyncError::VersionsHeld(_) => held_by(&state),
                        _ => Vec::new(),
                    };
                    s.state = if lasting(&e) || s.failures >= MAX_FAILURES {
                        SyncState::Stopped
                    } else {
                        SyncState::Retrying
                    };
                });
                if lasting(&e) || failures >= MAX_FAILURES {
                    None
                } else {
                    Some(Duration::from_secs(FIRST_RETRY_SECS << (failures - 1)))
                }
            }
        };
        match pause {
            Some(d) => {
                let _ = tokio::time::timeout(d, control.wake.notified()).await;
            }
            None => {
                // Stopped: only "Sync now" starts it again, from no failures.
                control.wake.notified().await;
                control.set(|s| s.failures = 0);
            }
        }
    }
}

/// What a round needs from the app.
fn prepare(state: &AppState, generation: u64) -> Result<(DeviceKeys, NodeLink), SyncError> {
    let db = state
        .db()
        .map_err(|e| SyncError::Store(e.message.to_string()))?;
    // Sync ended while this waited for the lock: write nothing, make no keys.
    if state.node.sync.generation.load(Ordering::SeqCst) != generation {
        return Err(SyncError::Store("sync was stopped".into()));
    }
    let l = link::get(&db)?.ok_or(SyncError::Store("no Node is paired".into()))?;
    // Change logging is on while a Node is paired (it seeds what's already here once).
    dn_store::sync_rows::enable(&db).map_err(|e| SyncError::Store(e.to_string()))?;
    let keys = DeviceKeys::load_or_create(&*state.keys.store)?;
    drop(db);
    Ok((keys, l))
}

async fn round(state: &Arc<AppState>, generation: u64) -> Result<Report, SyncError> {
    let st = state.clone();
    let (keys, l) = tauri::async_runtime::spawn_blocking(move || prepare(&st, generation))
        .await
        .map_err(|e| SyncError::Store(e.to_string()))??;
    let mut ch = crate::node::connect_member(&keys, &l).await?;
    let cols = store_collections();
    let now = || dn_store::now_ms() as u64;
    let dev = Device {
        db: state.db_mutex(),
        store: &*state.keys.store,
        me: &keys,
        node: &l.node.keys,
        collections: &cols,
        now_ms: &now,
    };
    let report = session::run(&mut ch, &dev).await;
    let _ = ch.close().await;
    report
}

/// Records another device deleted for good are gone here too; what the app keeps about
/// them outside the store goes with them.
async fn after_purge(state: &Arc<AppState>, report: &Report) {
    let chats: Vec<String> = report
        .purged
        .iter()
        .filter(|(collection, _)| collection == "chat")
        .map(|(_, id)| id.clone())
        .collect();
    if chats.is_empty() {
        return;
    }
    let st = state.clone();
    let done = tauri::async_runtime::spawn_blocking(move || {
        for id in chats {
            // Ids from other devices were checked when the purge was applied; one that
            // isn't canonical here is a bug, said out loud rather than skipped.
            match dn_store::sync_rows::canonical_id(&id) {
                Ok(chat) => {
                    let left = st.forget_purged_chat(chat);
                    if !left.is_empty() {
                        tracing::warn!(
                            "sync: chat {id} was deleted on another device; couldn't remove its {}",
                            left.join(", ")
                        );
                    }
                }
                Err(e) => tracing::warn!("sync: a purged chat has a bad id {id:?}: {e}"),
            }
        }
    })
    .await;
    if let Err(e) = done {
        tracing::warn!("sync: cleaning up after purged chats failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A paired device names the members below minor 10 (a Node can't be removed), and the
    /// forks of the open chat only, by device name; a fork whose versions are gone is
    /// forgotten, and leaving the group clears both.
    #[test]
    fn a_chat_names_the_devices_behind_and_its_own_forks() {
        use dn_store::chat::{self, NewMessage};
        let state = Arc::new(AppState::in_memory().unwrap());
        let node_keys = DeviceKeys::generate().unwrap();
        let phone = DeviceKeys::generate().unwrap();
        let (c, other) = {
            let db = state.db().unwrap();
            link::save(
                &db,
                &node_keys.public(),
                "Home server",
                link::Reach {
                    address: Some("127.0.0.1:9"),
                    relay_url: None,
                },
                5,
            )
            .unwrap();
            let mut group =
                dn_sync::membership::NodeChain::create(&node_keys, "Home server").unwrap();
            group
                .add(
                    &node_keys,
                    &phone.public(),
                    "Work\u{2060} phone",
                    dn_sync::devices::DeviceKind::Phone,
                    None,
                    &[],
                )
                .unwrap();
            dn_sync::membership::save(&db, group.chain()).unwrap();
            let node = node_keys.id();
            dn_sync::versions::remember_minors(
                &db,
                node,
                &std::collections::BTreeMap::from([(node.to_hex(), 10), (phone.id().to_hex(), 9)]),
            )
            .unwrap();
            chat::set_versions_on(&db, true).unwrap();
            let c = chat::create_conversation(&db, "Plans").unwrap();
            let q = chat::add_message(&db, c.id, NewMessage::user_text("q")).unwrap();
            chat::edit_message(&db, c.id, q.id, NewMessage::user_text("q2")).unwrap();
            let other = chat::create_conversation(&db, "Other").unwrap();
            dn_sync::versions::note_fork(&db, &c.id.to_string(), "", &[node, phone.id()]).unwrap();
            // A fork whose versions are gone.
            dn_sync::versions::note_fork(
                &db,
                &c.id.to_string(),
                &q.id.to_string(),
                &[node, phone.id()],
            )
            .unwrap();
            chat::set_versions_on(&db, false).unwrap();
            (c, other)
        };
        let db = state.db().unwrap();
        let v = chat_versions(&db, c.id).unwrap();
        assert_eq!(
            v.behind,
            [BehindDevice {
                id: phone.id().to_hex(),
                name: "Work phone".into(),
                removable: true
            }]
        );
        assert_eq!(v.forks.len(), 1);
        let mut names = v.forks[0].devices.clone();
        names.sort();
        assert_eq!(names, ["Home server", "Work phone"]);
        assert_eq!(v.forks[0].messages.len(), 2);
        assert_eq!(
            dn_sync::versions::forks(&db, &c.id.to_string())
                .unwrap()
                .len(),
            1,
            "the empty fork is forgotten"
        );
        assert!(chat_versions(&db, other.id).unwrap().forks.is_empty());
        drop(db);
        assert_eq!(
            held_by(&state),
            chat_versions(&state.db().unwrap(), c.id).unwrap().behind
        );
        leave(&state).unwrap();
        let db = state.db().unwrap();
        assert!(dn_sync::versions::group_minors(&db).unwrap().is_empty());
        assert!(
            dn_sync::versions::forks(&db, &c.id.to_string())
                .unwrap()
                .is_empty()
        );
    }

    /// With no Node paired, a chat's versions view is on, with nothing to update and no
    /// forks; with versions off and no sync yet, still nobody is named.
    #[test]
    fn a_chat_without_a_node_names_no_device() {
        let state = AppState::in_memory().unwrap();
        let db = state.db().unwrap();
        let c = dn_store::chat::create_conversation(&db, "Plans").unwrap();
        dn_store::chat::set_versions_on(&db, true).unwrap();
        let v = chat_versions(&db, c.id).unwrap();
        assert!(v.on);
        assert_eq!(v.max, dn_store::chat::MAX_VERSIONS);
        assert!(v.behind.is_empty() && v.forks.is_empty());
        dn_store::chat::set_versions_on(&db, false).unwrap();
        let v = chat_versions(&db, c.id).unwrap();
        assert!(!v.on && v.behind.is_empty());
    }

    /// A round's blocking step that started before sync ended writes nothing after it:
    /// no change logging switched back on, no device keys made.
    #[tokio::test(flavor = "multi_thread")]
    async fn work_of_a_stopped_round_writes_nothing() {
        let state = Arc::new(AppState::in_memory().unwrap());
        let before = state.node.sync.generation.load(Ordering::SeqCst);
        stop_and_wait(&state).await;
        leave(&state).unwrap();
        let err = prepare(&state, before).unwrap_err();
        assert!(err.to_string().contains("sync was stopped"), "{err}");
        assert!(!dn_store::sync_rows::enabled(&state.db().unwrap()).unwrap());
        assert!(
            state
                .keys
                .store
                .get(&dn_sync::identity::secret_id())
                .unwrap()
                .is_none(),
            "no device keys were made"
        );
        assert_eq!(state.node.sync.status(), SyncStatus::default());
    }
}
