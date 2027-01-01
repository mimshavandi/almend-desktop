// SPDX-License-Identifier: Elastic-2.0
//! Settings › Devices: pairing this computer with an Almend Node, and the Node's status and
//! devices (ADR-0014 §2; design: NodeSettings and PairDevice in the design system).
//!
//! - **This device's keys** live in the system keychain (`device/identity`). If the
//!   keychain can't be read, Settings › Devices says so with the keychain message (#200). It
//!   never makes new keys in that case.
//! - **Joining** takes the link from `dn node pair`:
//!   1. connect pinned to the Node's key from the link;
//!   2. prove we have the code on this connection;
//!   3. show the check numbers;
//!   4. wait while the person confirms on the Node.
//! - **The overview** connects to the Node on demand and asks for its status and devices.
//!   When the Node doesn't answer, it says since when.
//!
//! "Pair another device" from this computer needs the Node to relay a second device's
//! check numbers here; that's #269. Until then the screen points to `dn node pair`.

use crate::error::{IpcError, IpcResult};
use crate::host::AppState;
use dn_relay::client::HttpRelay;
use dn_sync::SyncError;
use dn_sync::devices::DeviceKind;
use dn_sync::identity::DeviceKeys;
use dn_sync::link::{self, NodeLink};
use dn_sync::pairing::PairingLink;
use dn_sync::transport::{self, Channel, DeviceInfo, JoinPending, Message, NodeStatus};
use dn_sync_engine::node_pairing::OFFER_TTL_SECS;
use dn_sync_engine::relay_pair::{RelayJoinPending, join_through_relay};
use serde::Serialize;
use std::time::Duration;
use tokio::net::TcpStream;

/// How long reaching the Node may take before it counts as not answering. No person waits
/// on a prompt here.
const CONNECT_SECS: u64 = 10;

/// A join waiting for the person to confirm on the Node.
pub enum PendingJoin {
    /// Through the Node's own address.
    Direct(Box<DirectJoin>),
    /// Through the Relay named in the link, for a Node with no address devices can reach
    /// (ADR-0014 §4a).
    Relay(Box<RelayJoin>),
}

pub struct DirectJoin {
    id: u64,
    join: JoinPending<TcpStream>,
    link: PairingLink,
    address: String,
}

pub struct RelayJoin {
    id: u64,
    /// When this device started waiting, by its own clock: the wait ends from here, not
    /// from the expiry a link claims.
    started: u64,
    pending: RelayJoinPending,
    relay: HttpRelay,
    keys: DeviceKeys,
    link: PairingLink,
    url: String,
}

#[derive(Default)]
pub struct NodeState {
    pending: tokio::sync::Mutex<Option<PendingJoin>>,
    /// The join that may still be recorded. Cancel, "They don't match" and Delete all clear
    /// it, and a join that is waiting checks it, so a yes that arrives afterwards records
    /// nothing. Held while the Node is recorded, so a cancel can't slip in between.
    active: tokio::sync::Mutex<Option<u64>>,
    next_join: std::sync::atomic::AtomicU64,
    /// Counts cancels, so one that arrives while a join is still being set up (reaching
    /// the Node, reading the keychain) isn't lost.
    cancels: std::sync::atomic::AtomicU64,
    /// Sync with the paired Node (crate::node_sync).
    pub sync: crate::node_sync::SyncControl,
    /// Copying the Node's activity rows (crate::node_activity_run).
    pub activity: crate::node_activity_run::Control,
    /// This computer's own Node, when it holds the role and has a reason to run it
    /// (crate::node_run).
    pub run: dn_node::embedded::Embedded,
    /// The pairing this computer's own Node has open (crate::node_own_pair).
    pub own_pair: crate::node_own_pair::Own,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PairedNode {
    pub name: String,
    pub address: String,
    /// Unix milliseconds.
    pub paired_at: i64,
    pub last_reached_at: Option<i64>,
}

/// What Settings › Devices shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeOverview {
    /// `None`: no Node paired.
    pub paired: Option<PairedNode>,
    /// This computer's name (`device_name`), what it is called on the Node's list. It is here
    /// because the device list is empty when the Node doesn't answer or nothing is paired.
    pub this_computer: String,
    /// The Node answered just now.
    pub online: bool,
    pub status: Option<NodeStatus>,
    pub devices: Vec<DeviceInfo>,
    /// Why the Node couldn't be used, in the user's words (version, removed, wrong key,
    /// keychain). Offline alone isn't a problem: `online` is false and the screen says since
    /// when.
    pub problem: Option<String>,
    /// Where sync stands.
    pub sync: crate::node_sync::SyncStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JoinStarted {
    /// Three groups of four digits.
    pub numbers: [String; 3],
    pub address: String,
}

pub(crate) fn keys(state: &AppState) -> IpcResult<DeviceKeys> {
    DeviceKeys::load_or_create(&**state.secret_store()).map_err(|e| match e {
        SyncError::Secrets(e) => state
            .keychain_error(&e)
            .unwrap_or_else(|| IpcError::new("key_store", e.to_string())),
        SyncError::DamagedKeys(what) => IpcError::new(
            "device_keys_damaged",
            format!(
                "This computer's pairing keys in the system keychain are damaged ({what}). \
                 Remove the entry \"device/identity\" from the keychain, then pair again."
            ),
        ),
        other => IpcError::new("device_keys", other.to_string()),
    })
}

/// This computer's name on the Node's device list.
pub(crate) fn device_name() -> String {
    sysinfo::System::host_name()
        .map(|n| n.trim().trim_end_matches(".local").to_owned())
        .filter(|n| !n.is_empty() && n.chars().count() <= 64)
        .unwrap_or_else(|| "This computer".to_owned())
}

fn link_problem(e: &SyncError) -> IpcError {
    let msg = match e {
        SyncError::OfferClosed => {
            "This link has expired or was already used. Run dn node pair again for a new one."
                .to_owned()
        }
        SyncError::NewerLinkVersion => {
            "This link is from a newer Almend. Update this app, then pair.".to_owned()
        }
        SyncError::BadLink(why) => format!("That isn't an Almend pairing link: {why}."),
        other => other.to_string(),
    };
    IpcError::new("node_link", msg)
}

fn connect_problem(address: &str, e: &SyncError) -> IpcError {
    match e {
        SyncError::NodeKeyMismatch => IpcError::new(
            "node_key_mismatch",
            "Pairing stopped. The device at that address isn't the Node from your link. \
             Someone may be between them. Get a new link from the Node itself.",
        ),
        SyncError::VersionMismatch(m) => IpcError::new("node_version", m.to_string()),
        SyncError::Declined => {
            IpcError::new("node_declined", "The Node didn't accept this device.")
        }
        // A Relay's own sentence, or why it couldn't be reached.
        SyncError::Relay(message) => IpcError::new("node_relay", message.clone()),
        _ => IpcError::new(
            "node_unreachable",
            format!(
                "Couldn't reach {address}. Check that the Node is running and that this \
                 device is on the same network or VPN."
            ),
        ),
    }
}

async fn open(address: &str) -> Result<TcpStream, SyncError> {
    match tokio::time::timeout(
        Duration::from_secs(CONNECT_SECS),
        TcpStream::connect(address),
    )
    .await
    {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(SyncError::Io(e)),
        Err(_) => Err(SyncError::Io(std::io::ErrorKind::TimedOut.into())),
    }
}

/// A Node that was paired through a Relay has no address to connect to. Status and sync
/// through a Relay aren't built yet, and the app says so instead of trying anything else.
pub(crate) fn relay_only() -> SyncError {
    SyncError::Relay(
        "This Node is reached through a Relay. Status and sync through a Relay aren't in \
         this version of Almend yet."
            .into(),
    )
}

pub(crate) async fn connect_member(
    keys: &DeviceKeys,
    link: &NodeLink,
) -> Result<Channel<TcpStream>, SyncError> {
    let Some(address) = &link.address else {
        return Err(relay_only());
    };
    let stream = open(address).await?;
    tokio::time::timeout(
        Duration::from_secs(CONNECT_SECS),
        transport::connect(stream, keys, &link.node.keys.ed25519),
    )
    .await
    .unwrap_or(Err(SyncError::Io(std::io::ErrorKind::TimedOut.into())))
}

async fn ask(ch: &mut Channel<TcpStream>, message: &Message) -> Result<Message, SyncError> {
    ch.send(message).await?;
    tokio::time::timeout(Duration::from_secs(CONNECT_SECS), ch.recv())
        .await
        .unwrap_or(Err(SyncError::Io(std::io::ErrorKind::TimedOut.into())))
}

fn paired_view(link: &NodeLink) -> PairedNode {
    PairedNode {
        name: link.node.name.clone(),
        // What to show: the Node's address, or the Relay it was paired through.
        address: link
            .address
            .clone()
            .or_else(|| link.relay_url.clone())
            .unwrap_or_default(),
        paired_at: link.paired_at,
        last_reached_at: link.last_reached_at,
    }
}

/// What `overview` found in the pairing record.
enum Unreadable {
    Nothing,
    Link(Box<(DeviceKeys, NodeLink)>),
    /// A record exists but can't be read; its `paired_at`.
    Damaged(i64),
}

/// The Node's status and devices, asked now.
pub async fn overview(state: &std::sync::Arc<AppState>) -> IpcResult<NodeOverview> {
    let st = state.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || -> IpcResult<_> {
        let db = st.db()?;
        match link::get(&db) {
            Ok(None) => Ok(Unreadable::Nothing),
            Ok(Some(link)) => {
                drop(db);
                Ok(Unreadable::Link(Box::new((keys(&st)?, link))))
            }
            // A record is there but can't be read: shown as paired, with the way to clear it.
            Err(SyncError::UnknownDevice) => {
                tracing::warn!("this computer's pairing record can't be read");
                Ok(Unreadable::Damaged(
                    link_recorded_at(&db).ok().flatten().unwrap_or_default(),
                ))
            }
            Err(e) => Err(IpcError::new("node", e.to_string())),
        }
    })
    .await
    .map_err(|e| IpcError::new("node", e.to_string()))?;
    let (keys, link) = match loaded {
        Ok(Unreadable::Link(found)) => *found,
        Ok(Unreadable::Damaged(paired_at)) => {
            return Ok(NodeOverview {
                this_computer: device_name(),
                paired: Some(PairedNode {
                    name: "Your Node".into(),
                    address: String::new(),
                    paired_at,
                    last_reached_at: None,
                }),
                online: false,
                status: None,
                devices: Vec::new(),
                problem: Some(
                    "This computer's record of its Node can't be read. Choose Forget this Node \
                     to clear it."
                        .into(),
                ),
                sync: state.node().sync.status(),
            });
        }
        Ok(Unreadable::Nothing) => {
            return Ok(NodeOverview {
                this_computer: device_name(),
                paired: None,
                online: false,
                status: None,
                devices: Vec::new(),
                problem: None,
                sync: state.node().sync.status(),
            });
        }
        Err(e) => return Err(e),
    };
    let mut view = NodeOverview {
        this_computer: device_name(),
        paired: Some(paired_view(&link)),
        online: false,
        status: None,
        devices: Vec::new(),
        problem: None,
        sync: state.node().sync.status(),
    };
    let Some(address) = link.address.clone() else {
        view.problem = Some(connect_problem("", &relay_only()).message);
        return Ok(view);
    };
    let mut ch = match connect_member(&keys, &link).await {
        Ok(ch) => ch,
        Err(e @ (SyncError::NodeKeyMismatch | SyncError::VersionMismatch(_))) => {
            view.problem = Some(connect_problem(&address, &e).message);
            return Ok(view);
        }
        Err(_) => return Ok(view),
    };
    match (
        ask(&mut ch, &Message::StatusRequest).await,
        ask(&mut ch, &Message::DevicesRequest).await,
    ) {
        (Ok(Message::Status(status)), Ok(Message::Devices { devices })) => {
            let _ = ch.close().await;
            let name = status.name.clone();
            let db_state = state.clone();
            // Best kept, not essential: the last-reached time and the Node's current name.
            if let Err(e) = tauri::async_runtime::spawn_blocking(move || {
                db_state.db().map_err(|e| e.message).and_then(|db| {
                    link::reached(&db, &name, dn_store::now_ms()).map_err(|e| e.to_string())
                })
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
            {
                tracing::warn!("couldn't record that the Node answered: {e}");
            }
            view.online = true;
            if let Some(p) = view.paired.as_mut() {
                p.name = status.name.clone();
            }
            view.status = Some(status);
            view.devices = devices;
        }
        // The Node says why it refuses this computer (it was removed).
        (Ok(Message::Refused { reason }), _) => {
            view.problem = Some(format!(
                "Your Node refused this computer: {reason}. Forget the Node here, then pair \
                 again."
            ));
        }
        // The Node closed right after the handshake: it most likely removed this device.
        (Err(SyncError::Io(_)), _) => {
            view.problem = Some(
                "Your Node closed the connection; it may have removed this device. If so, \
                 forget it here, then pair again."
                    .into(),
            );
        }
        _ => {
            view.problem = Some("Your Node sent an answer this app doesn't understand.".into());
        }
    }
    Ok(view)
}

/// A computer that holds the Node role can't also pair with a Node: two Nodes would each think
/// they hold the role for the group. Checked when a pairing starts and again just before it
/// is recorded.
fn refuse_while_node(state: &AppState) -> IpcResult<()> {
    if crate::node_role::is_active(state) {
        return Err(IpcError::new(
            "node_role_active",
            "This computer is your Node, so it can't also pair with another Node. Nothing was \
             changed. To make another computer your Node, choose Move the Node.",
        ));
    }
    Ok(())
}

/// Starts joining the Node in `link`: returns the check numbers to compare.
pub async fn join_begin(
    state: &std::sync::Arc<AppState>,
    node: &NodeState,
    link_text: &str,
) -> IpcResult<JoinStarted> {
    use std::sync::atomic::Ordering;
    refuse_while_node(state)?;
    let cancels_at_start = node.cancels.load(Ordering::SeqCst);
    // A new join replaces any older one: an older join still waiting stops now.
    *node.active.lock().await = None;
    let now = (dn_store::now_ms() / 1000) as u64;
    let link = PairingLink::parse(link_text, now).map_err(|e| link_problem(&e))?;
    let st = state.clone();
    let keys = tauri::async_runtime::spawn_blocking(move || -> IpcResult<DeviceKeys> {
        // Any record counts, readable or not: a damaged one is cleared by Forget this Node.
        if link_recorded_at(&*st.db()?)
            .map_err(|e| IpcError::new("node", e.to_string()))?
            .is_some()
        {
            return Err(IpcError::new(
                "node_already_paired",
                "This computer is already paired with a Node. Unpair it first.",
            ));
        }
        keys(&st)
    })
    .await
    .map_err(|e| IpcError::new("node", e.to_string()))??;
    let mut pending = node.pending.lock().await;
    if let Some(old) = pending.take() {
        old.cancel().await;
    }
    let id = node.next_join.fetch_add(1, Ordering::SeqCst);
    // A link with the Node's own address pairs directly; one without it, through its Relay.
    let started = match (link.address.clone(), link.relay.clone()) {
        (Some(address), _) => begin_direct(id, keys, link, address).await?,
        (None, Some(route)) => {
            let relay = HttpRelay::new(&route.url).map_err(|e| link_problem(&e))?;
            begin_relay(id, keys, link, route.url, relay).await?
        }
        (None, None) => {
            return Err(link_problem(&SyncError::BadLink("it has no address")));
        }
    };
    let (join, numbers) = started;
    // A cancel (or Delete all) that came while this was being set up wins.
    if node.cancels.load(Ordering::SeqCst) != cancels_at_start {
        join.cancel().await;
        return Err(join_stopped());
    }
    *pending = Some(join);
    *node.active.lock().await = Some(id);
    Ok(numbers)
}

async fn begin_direct(
    id: u64,
    keys: DeviceKeys,
    link: PairingLink,
    address: String,
) -> IpcResult<(PendingJoin, JoinStarted)> {
    let stream = open(&address)
        .await
        .map_err(|e| connect_problem(&address, &e))?;
    let join = tokio::time::timeout(
        Duration::from_secs(CONNECT_SECS),
        transport::join(stream, &keys, &link, &device_name(), DeviceKind::Desktop),
    )
    .await
    .unwrap_or(Err(SyncError::Io(std::io::ErrorKind::TimedOut.into())))
    .map_err(|e| connect_problem(&address, &e))?;
    let started = JoinStarted {
        numbers: join.numbers.groups(),
        address: address.clone(),
    };
    Ok((
        PendingJoin::Direct(Box::new(DirectJoin {
            id,
            join,
            link,
            address,
        })),
        started,
    ))
}

async fn begin_relay(
    id: u64,
    keys: DeviceKeys,
    link: PairingLink,
    url: String,
    relay: HttpRelay,
) -> IpcResult<(PendingJoin, JoinStarted)> {
    let now = (dn_store::now_ms() / 1000) as u64;
    let pending = join_through_relay(
        &relay,
        &keys,
        &link,
        &device_name(),
        DeviceKind::Desktop,
        now,
    )
    .await
    .map_err(|e| connect_problem(&url, &e))?;
    let started = JoinStarted {
        numbers: pending.numbers.groups(),
        address: url.clone(),
    };
    Ok((
        PendingJoin::Relay(Box::new(RelayJoin {
            id,
            started: now,
            pending,
            relay,
            keys,
            link,
            url,
        })),
        started,
    ))
}

impl PendingJoin {
    /// Stops the join; nothing is added.
    async fn cancel(self) {
        match self {
            PendingJoin::Direct(d) => {
                let _ = d.join.cancel().await;
            }
            PendingJoin::Relay(r) => {
                let _ = r.pending.cancel(&r.relay).await;
            }
        }
    }
}

/// How often the Relay is asked whether the Node has answered.
const RELAY_POLL: Duration = if cfg!(test) {
    Duration::from_millis(100)
} else {
    Duration::from_secs(2)
};
/// The pairing code works for 10 minutes; a little longer is allowed for the Node's answer
/// to arrive after the last minute.
const RELAY_SLACK_SECS: u64 = 60;

/// Waits for the person to confirm on the Node (no time limit: they may be reading the
/// numbers), then records the Node.
pub async fn join_wait(
    state: &std::sync::Arc<AppState>,
    node: &NodeState,
) -> IpcResult<NodeOverview> {
    let Some(pending) = node.pending.lock().await.take() else {
        return Err(IpcError::new("node_no_join", "No pairing is waiting."));
    };
    let (id, node_keys, address, relay_url) = match pending {
        PendingJoin::Direct(d) => {
            let DirectJoin {
                id,
                join,
                link,
                address,
            } = *d;
            // Dropping the wait closes the connection, which the Node takes as a no.
            let answered = tokio::select! {
                r = join.answer() => Some(r),
                () = cancelled(node, id) => None,
            };
            let ch = answered
                .ok_or_else(join_stopped)?
                .map_err(|e| connect_problem(&address, &e))?;
            let _ = ch.close().await;
            (id, link.node, Some(address), link.relay.map(|r| r.url))
        }
        PendingJoin::Relay(r) => {
            let RelayJoin {
                id,
                started,
                pending,
                relay,
                keys,
                link,
                url,
            } = *r;
            // The Node answers when the person confirms there. The wait ends a little
            // after the code's ten minutes, counted on this device's clock.
            let give_up = started
                .saturating_add(OFFER_TTL_SECS)
                .saturating_add(RELAY_SLACK_SECS);
            loop {
                if !is_active(node, id).await {
                    let _ = pending.cancel(&relay).await;
                    return Err(join_stopped());
                }
                match pending.answer(&relay, &keys).await {
                    Ok(Some(())) => break,
                    Ok(None) => {
                        if (dn_store::now_ms() / 1000) as u64 >= give_up {
                            let _ = pending.cancel(&relay).await;
                            return Err(IpcError::new(
                                "node_link",
                                "The Node didn't answer in time. Run dn node pair --relay \
                                 again for a new link.",
                            ));
                        }
                        tokio::select! {
                            () = tokio::time::sleep(RELAY_POLL) => {}
                            () = cancelled(node, id) => {}
                        }
                    }
                    Err(e) => return Err(connect_problem(&url, &e)),
                }
            }
            (id, link.node, None, Some(url))
        }
    };
    // Recorded only if nobody cancelled meanwhile; the lock keeps a cancel from landing
    // between this check and the record.
    let mut active = node.active.lock().await;
    if *active != Some(id) {
        return Err(join_stopped());
    }
    let st = state.clone();
    let saved = tauri::async_runtime::spawn_blocking(move || -> IpcResult<()> {
        refuse_while_node(&st)?;
        link::save(
            &*st.db()?,
            &node_keys,
            "Your Node",
            link::Reach {
                address: address.as_deref(),
                relay_url: relay_url.as_deref(),
            },
            dn_store::now_ms(),
        )
        .map_err(|e| IpcError::new("node", e.to_string()))?;
        // Paired already: a failure here doesn't undo that. The first sync settles versions
        // again (and refuses to send if this device keeps them while the group can't).
        if let Err(e) = crate::node_sync::versions_when_paired(&*st.db()?) {
            tracing::warn!("couldn't settle message versions after pairing: {e}");
        }
        Ok(())
    })
    .await
    .map_err(|e| IpcError::new("node", e.to_string()));
    let saved = saved.and_then(|r| r);
    if saved.is_ok() {
        // Paired: sync starts (the first round seeds what's already here). Started while
        // `active` is still held, so a Delete all waiting on it finds the task and stops it.
        crate::node_sync::start(state);
        crate::node_activity_run::resume(state);
    }
    *active = None;
    drop(active);
    saved?;
    overview(state).await
}

fn join_stopped() -> IpcError {
    IpcError::new(
        "node_join_stopped",
        "Pairing stopped. Nothing was added on this computer.",
    )
}

async fn is_active(node: &NodeState, id: u64) -> bool {
    *node.active.lock().await == Some(id)
}

/// Ends when the join `id` is no longer the one that may be recorded.
async fn cancelled(node: &NodeState, id: u64) {
    while is_active(node, id).await {
        tokio::time::sleep(CANCEL_CHECK).await;
    }
}

/// How quickly a cancel reaches a join that is waiting.
const CANCEL_CHECK: Duration = Duration::from_millis(100);

/// "Sync now" in Settings › Devices.
pub async fn sync_now(state: &std::sync::Arc<AppState>) -> IpcResult<NodeOverview> {
    crate::node_sync::sync_now(state);
    overview(state).await
}

/// "They don't match" or Cancel: stops the join; nothing is added.
pub async fn join_cancel(node: &NodeState) {
    // A join still being set up sees the count change; one already waiting sees `active`
    // cleared and stops; one in between is closed here.
    node.cancels
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    *node.active.lock().await = None;
    if let Some(p) = node.pending.lock().await.take() {
        p.cancel().await;
    }
}

/// This computer's keys, the paired Node's link and a connection to it as a member. The
/// errors are the ones the screens show (`node_not_paired`, `node_unreachable`, …).
pub(crate) async fn member_channel(
    state: &std::sync::Arc<AppState>,
) -> IpcResult<(DeviceKeys, NodeLink, Channel<TcpStream>)> {
    let st = state.clone();
    let (keys, link) = tauri::async_runtime::spawn_blocking(move || -> IpcResult<_> {
        let link = link::get(&*st.db()?)
            .map_err(|e| IpcError::new("node", e.to_string()))?
            .ok_or_else(|| {
                IpcError::new("node_not_paired", "This computer isn't paired with a Node.")
            })?;
        Ok((keys(&st)?, link))
    })
    .await
    .map_err(|e| IpcError::new("node", e.to_string()))??;
    let address = link.address.clone().unwrap_or_default();
    let ch = connect_member(&keys, &link)
        .await
        .map_err(|e| connect_problem(&address, &e))?;
    Ok((keys, link, ch))
}

/// What a failure on an open connection says: the Node's words or why it couldn't be used.
pub(crate) fn channel_problem(link: &NodeLink, e: &SyncError) -> IpcError {
    match e {
        SyncError::Refused(reason) => IpcError::new("node_refused", reason.clone()),
        SyncError::NodeTooOld { .. } => IpcError::new(
            "node_version",
            "Your Node is too old to manage its add-ons from here. Update it.",
        ),
        _ => connect_problem(link.address.as_deref().unwrap_or_default(), e),
    }
}

async fn member_request(
    state: &std::sync::Arc<AppState>,
    message: Message,
) -> IpcResult<(DeviceKeys, Message)> {
    let (keys, link, mut ch) = member_channel(state).await?;
    let address = link.address.clone().unwrap_or_default();
    let reply = ask(&mut ch, &message)
        .await
        .map_err(|e| connect_problem(&address, &e))?;
    let _ = ch.close().await;
    Ok((keys, reply))
}

/// Removes another device from the Node. It can't connect or sync again.
pub async fn remove_device(state: &std::sync::Arc<AppState>, id: &str) -> IpcResult<NodeOverview> {
    match member_request(state, Message::RemoveDevice { id: id.to_owned() })
        .await?
        .1
    {
        Message::Done => overview(state).await,
        Message::Refused { reason } => Err(IpcError::new("node_refused", reason)),
        _ => Err(IpcError::new(
            "node",
            "Your Node sent an answer this app doesn't understand.",
        )),
    }
}

/// What Settings › Devices says after Forget or Unpair when some of the group keys may remain
/// in the system's password store (wording approved in docs/design/design-system.md §6). The
/// names of the apps that show them go in only where this build can tell: not on Linux,
/// where the Secret Service app differs by desktop.
fn keys_may_remain() -> String {
    let apps = if cfg!(any(target_os = "macos", target_os = "windows")) {
        " (Keychain Access on a Mac, Credential Manager on Windows)"
    } else {
        ""
    };
    format!(
        "This computer forgot the Node, but some of the keys it kept for it may remain in \
         your system's password store, because their record was damaged. Nothing uses them \
         any more. To remove them, delete the Almend items whose names start with \
         \u{201c}device/group.\u{201d}{apps}."
    )
}

/// `view` with the keychain note as its problem when `all_keys` is false.
fn with_keys_note(mut view: NodeOverview, all_keys: bool) -> NodeOverview {
    if !all_keys {
        view.problem = Some(keys_may_remain());
    }
    view
}

/// Forgets the Node on this computer only, for a Node that is gone or has already removed
/// this computer. The Node keeps listing this computer until it's removed there; the
/// confirmation says so.
pub async fn forget(state: &std::sync::Arc<AppState>) -> IpcResult<NodeOverview> {
    join_cancel(state.node()).await;
    crate::node_sync::stop_and_wait(state).await;
    crate::node_activity_run::stop_and_wait(state).await;
    let st = state.clone();
    let all_keys = tauri::async_runtime::spawn_blocking(move || -> IpcResult<bool> {
        let all_keys = crate::node_sync::leave(&st).map_err(|e| IpcError::new("node_sync", e))?;
        // The link first: a run that slips through finds no Node.
        link::forget(&*st.db()?).map_err(|e| IpcError::new("node", e.to_string()))?;
        crate::node_activity_run::forget(&st).map_err(|e| IpcError::new("activity", e))?;
        Ok(all_keys)
    })
    .await
    .map_err(|e| IpcError::new("node", e.to_string()))
    .and_then(|r| r);
    let all_keys = crate::node_activity_run::resume_on_error(state, all_keys)?;
    Ok(with_keys_note(overview(state).await?, all_keys))
}

/// Unpairs this computer: the Node removes it, then this computer forgets the Node. If the
/// Node can't be reached, nothing changes and the error says so.
pub async fn unpair(state: &std::sync::Arc<AppState>) -> IpcResult<NodeOverview> {
    let st = state.clone();
    let me = tauri::async_runtime::spawn_blocking(move || keys(&st).map(|k| k.id()))
        .await
        .map_err(|e| IpcError::new("node", e.to_string()))??;
    match member_request(state, Message::RemoveDevice { id: me.to_hex() })
        .await?
        .1
    {
        Message::Done => {}
        Message::Refused { reason } => return Err(IpcError::new("node_refused", reason)),
        _ => {
            return Err(IpcError::new(
                "node",
                "Your Node sent an answer this app doesn't understand.",
            ));
        }
    }
    crate::node_sync::stop_and_wait(state).await;
    crate::node_activity_run::stop_and_wait(state).await;
    let st = state.clone();
    let all_keys = tauri::async_runtime::spawn_blocking(move || -> IpcResult<bool> {
        let all_keys = crate::node_sync::leave(&st).map_err(|e| IpcError::new("node_sync", e))?;
        // The link first: a run that slips through finds no Node.
        link::forget(&*st.db()?).map_err(|e| IpcError::new("node", e.to_string()))?;
        crate::node_activity_run::forget(&st).map_err(|e| IpcError::new("activity", e))?;
        Ok(all_keys)
    })
    .await
    .map_err(|e| IpcError::new("node", e.to_string()))
    .and_then(|r| r);
    let all_keys = crate::node_activity_run::resume_on_error(state, all_keys)?;
    Ok(with_keys_note(overview(state).await?, all_keys))
}

/// When the pairing record was made (unix milliseconds), if there is one, **whether or not it
/// can be read**: `link::get` fails on a record whose Node's device entry is gone or whose id is
/// damaged, and the caller still has to know a record is there to clear or refuse on it.
fn link_recorded_at(conn: &rusqlite::Connection) -> dn_sync::Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT paired_at FROM sync_node_link WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_store::MigrationSet;
    use dn_sync_engine::node_pairing::PairingOffer;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    /// A minimal Node: the first connection pairs (answering `confirm`), later ones answer
    /// the status and the device list. Returns the pairing link.
    async fn fake_node(confirm: bool) -> (String, tokio::task::JoinHandle<()>) {
        fake_node_after(confirm, Duration::ZERO).await
    }

    /// A Node whose person answers `confirm` after `wait`.
    async fn fake_node_after(
        confirm: bool,
        wait: Duration,
    ) -> (String, tokio::task::JoinHandle<()>) {
        fake_node_slow(confirm, Duration::ZERO, wait).await
    }

    /// A Node that takes `greet` before it answers the connection, then has its person
    /// answer `confirm` after `wait`.
    async fn fake_node_slow(
        confirm: bool,
        greet: Duration,
        wait: Duration,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let keys = Arc::new(DeviceKeys::generate().unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let mut offer =
            PairingOffer::new(&addr, keys.public(), (dn_store::now_ms() / 1000) as u64).unwrap();
        let link = offer.link().to_url().to_string();
        let db = Arc::new(Mutex::new(
            dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap(),
        ));
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(greet).await;
            let Ok(mut ch) = dn_sync_engine::node_pairing::accept(stream, &keys).await else {
                return;
            };
            let now = || (dn_store::now_ms() / 1000) as u64;
            let Ok(req) =
                dn_sync_engine::node_pairing::read_join(&db, &mut ch, &mut offer, now).await
            else {
                return;
            };
            tokio::time::sleep(wait).await;
            // After a cancel the device has gone, so this may fail; that's the point.
            let _ = dn_sync_engine::node_pairing::finish_join(&db, &mut ch, &req, None, confirm, 2)
                .await;
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let Ok(mut ch) = dn_sync_engine::node_pairing::accept(stream, &keys).await else {
                    continue;
                };
                while let Ok(m) = ch.recv().await {
                    let reply = match m {
                        Message::StatusRequest => Message::Status(NodeStatus {
                            name: "Home server".into(),
                            version: "1.4.0".into(),
                            secret_store: "systemd_credential".into(),
                            secret_store_label: "Encrypted file, key from a systemd credential"
                                .into(),
                            protected_at_rest: true,
                            devices: 2,
                            reachable_from_outside: Some(false),
                            licence: None,
                        }),
                        Message::DevicesRequest => Message::Devices {
                            devices: Vec::new(),
                        },
                        _ => Message::Done,
                    };
                    if ch.send(&reply).await.is_err() {
                        break;
                    }
                }
            }
        });
        (link, task)
    }

    fn state() -> Arc<AppState> {
        crate::test_host::in_memory()
    }

    fn pair_with(st: &AppState, name: &str) {
        let node = DeviceKeys::generate().unwrap().public();
        link::save(
            &st.db().unwrap(),
            &node,
            name,
            link::Reach {
                address: Some("127.0.0.1:9"),
                relay_url: None,
            },
            5,
        )
        .unwrap();
    }

    /// Forgetting the Node stops the schedule and takes what was copied from it (its rows and
    /// its cursor); this computer's own rows stay.
    #[tokio::test(flavor = "multi_thread")]
    async fn forgetting_the_node_removes_the_activity_copied_from_it() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-forget-{}", dn_core::Id::new()));
        let st = crate::test_host::open_for_tests(&dir.join("db.sqlite3"));
        pair_with(&st, "Home desktop");
        let exec = st.executor().cloned().unwrap();
        let now = dn_store::now_ms();
        let row = |id: i64| dn_tools::activity::Row {
            id,
            at_ms: now - 5,
            capability_id: "mcp.s.t".into(),
            title: "t".into(),
            server_id: "s".into(),
            risk: "Read".into(),
            who_kind: "addon".into(),
            who_id: Some("a".into()),
            who_name: Some("Brief".into()),
            job_name: None,
            approval: None,
            via_device: None,
            result: "done".into(),
            reason: None,
            arguments: None,
            fingerprint: None,
            origins: None,
        };
        assert_eq!(exec.import_node_activity("node-a", &[row(1)]).unwrap(), 1);
        // This computer's own row.
        exec.with_activity_connection(|c| {
            dn_tools::activity::record(
                c,
                &dn_tools::activity::NewEntry {
                    capability_id: "mcp.s.local".into(),
                    title: "Local".into(),
                    server_id: "s".into(),
                    risk: Some(dn_core::capability::RiskTier::Read),
                    who: dn_tools::activity::Who::Chat { id: None },
                    approval: None,
                    outcome: dn_tools::activity::Outcome::Done,
                    reason: None,
                    arguments: serde_json::json!({}),
                    origins: Default::default(),
                    via_device: None,
                    ledger_key: None,
                    output: None,
                },
                now,
                None,
            )
            .unwrap();
        });
        let count = |exec: &dn_tools::Executor| {
            exec.activity_list(&dn_tools::activity::Filter::default(), 10)
                .unwrap()
        };
        assert_eq!(count(&exec).len(), 2);
        crate::node_activity_run::start(&st);
        forget(&st).await.unwrap();
        assert!(
            !st.node().activity.scheduled(),
            "forgetting ends the schedule"
        );
        let left = count(&exec);
        assert_eq!(left.len(), 1, "only this computer's row stays");
        assert_eq!(left[0].title, "Local");
        assert_eq!(
            exec.node_activity_state("node-a").unwrap().0,
            0,
            "and its cursor"
        );
        assert!(link::get(&st.db().unwrap()).unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A stale record (its Node's device entry is gone) or a forged one (a made-up id) is
    /// shown as paired with the way to clear it, refuses a new pairing, and "Forget this
    /// Node" clears it, so activation and pairing are open again.
    #[tokio::test(flavor = "multi_thread")]
    async fn forget_this_node_clears_a_stale_or_forged_record() {
        let (new_link, _node) = fake_node(true).await;
        for damage in [
            "DELETE FROM sync_devices",
            "UPDATE sync_node_link SET node_id = 'not a device id'",
        ] {
            let st = state();
            pair_with(&st, "Home desktop");
            // The group this device joined: its chain, and its key in the secret store.
            let node_keys = DeviceKeys::generate().unwrap();
            let group = dn_sync_engine::membership::NodeChain::create(&node_keys, "Home").unwrap();
            dn_sync_engine::membership::save(&st.db().unwrap(), group.chain()).unwrap();
            dn_sync_engine::membership::store_key(
                &**st.secret_store(),
                &group.chain().group(),
                group.key(),
            )
            .unwrap();
            let key_kept = || {
                dn_sync_engine::membership::load_key(
                    &**st.secret_store(),
                    &group.chain().group(),
                    0,
                )
                .unwrap()
                .is_some()
            };
            assert!(key_kept());
            st.db().unwrap().execute(damage, []).unwrap();
            let view = overview(&st).await.unwrap();
            assert!(view.paired.is_some(), "{damage}");
            assert!(
                view.problem
                    .as_deref()
                    .unwrap()
                    .contains("Forget this Node"),
                "{damage}"
            );
            let e = join_begin(&st, st.node(), &new_link).await.unwrap_err();
            assert_eq!(e.code, "node_already_paired", "{damage}: {}", e.message);
            // The refusal on activation is the same state.
            assert!(crate::node_role::refuse_if_paired(&st.db().unwrap()).is_err());
            let view = forget(&st).await.unwrap();
            assert!(view.paired.is_none(), "{damage}");
            assert_eq!(view.problem, None, "{damage}: every key was found");
            assert!(!key_kept(), "{damage}: the group key stays in the keychain");
            assert_eq!(link_recorded_at(&st.db().unwrap()).unwrap(), None);
            crate::node_role::refuse_if_paired(&st.db().unwrap()).unwrap();
        }
    }

    /// When the stored chain can't be read, Forget finishes and says some keys may remain.
    #[tokio::test(flavor = "multi_thread")]
    async fn forgetting_with_a_damaged_chain_says_keys_may_remain() {
        for damage in [
            "UPDATE sync_membership SET bytes = x'00' WHERE n = 0",
            "UPDATE sync_membership SET bytes = 'text' WHERE n = 0",
        ] {
            let st = state();
            pair_with(&st, "Home desktop");
            let node_keys = DeviceKeys::generate().unwrap();
            let group = dn_sync_engine::membership::NodeChain::create(&node_keys, "Home").unwrap();
            dn_sync_engine::membership::save(&st.db().unwrap(), group.chain()).unwrap();
            st.db().unwrap().execute(damage, []).unwrap();
            // The record is unreadable too, so Forget takes the path without the Node's key.
            st.db()
                .unwrap()
                .execute("DELETE FROM sync_devices", [])
                .unwrap();
            let view = forget(&st).await.unwrap();
            assert!(view.paired.is_none(), "{damage}");
            let note = view.problem.expect(damage);
            assert!(
                note.contains("may remain in your system's password store")
                    && note.contains("device/group."),
                "{note}"
            );
            assert_eq!(link_recorded_at(&st.db().unwrap()).unwrap(), None);
        }
    }

    /// Forgetting a readable record still clears what sync kept, as before.
    #[tokio::test(flavor = "multi_thread")]
    async fn forgetting_a_readable_record_works_as_before() {
        let st = state();
        pair_with(&st, "Home desktop");
        let view = forget(&st).await.unwrap();
        assert!(view.paired.is_none());
        assert_eq!(link_recorded_at(&st.db().unwrap()).unwrap(), None);
    }

    /// A computer that holds the Node role doesn't pair with a Node: not at the start, and not
    /// when the pairing would be recorded either.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_computer_that_is_the_node_does_not_pair_with_another() {
        let dir = std::env::temp_dir().join(format!(
            "almend-node-role-pair-{}-{}",
            std::process::id(),
            dn_store::now_ms()
        ));
        let st = crate::test_host::open_for_tests(&dir.join("db.sqlite3"));
        refuse_while_node(&st).unwrap();
        let node_dir = dir.join("node");
        std::fs::create_dir_all(&node_dir).unwrap();
        std::fs::write(dn_node::config::NodeConfig::path(&node_dir), "{}").unwrap();
        let e = refuse_while_node(&st).unwrap_err();
        assert_eq!(e.code, "node_role_active");
        for part in ["Nothing was changed", "Move the Node"] {
            assert!(e.message.contains(part), "{part}: {}", e.message);
        }
        let e = join_begin(&st, st.node(), "almend://pair?v=2")
            .await
            .unwrap_err();
        assert_eq!(e.code, "node_role_active");
        assert_eq!(link_recorded_at(&st.db().unwrap()).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn joining_shows_numbers_then_records_the_node_and_reads_its_status() {
        let (link, _node) = fake_node(true).await;
        let st = state();
        let started = join_begin(&st, st.node(), &link).await.unwrap();
        assert_eq!(started.numbers.iter().map(String::len).sum::<usize>(), 12);
        let view = join_wait(&st, st.node()).await.unwrap();
        let paired = view.paired.unwrap();
        assert!(view.online, "{:?}", view.problem);
        assert_eq!(paired.name, "Home server", "renamed from the Node's status");
        assert_eq!(view.status.unwrap().secret_store, "systemd_credential");
        // Already paired: a second join is refused.
        assert_eq!(
            join_begin(&st, st.node(), &link).await.unwrap_err().code,
            "node_already_paired"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_declined_join_records_nothing() {
        let (link, _node) = fake_node(false).await;
        let st = state();
        join_begin(&st, st.node(), &link).await.unwrap();
        assert_eq!(
            join_wait(&st, st.node()).await.unwrap_err().code,
            "node_declined"
        );
        assert!(overview(&st).await.unwrap().paired.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn bad_and_expired_links_say_what_to_do() {
        let st = state();
        let e = join_begin(&st, st.node(), "https://example.com")
            .await
            .unwrap_err();
        assert_eq!(e.code, "node_link");
        let keys = DeviceKeys::generate().unwrap();
        let old = PairingOffer::new("nas:7443", keys.public(), 1).unwrap();
        let e = join_begin(&st, st.node(), &old.link().to_url())
            .await
            .unwrap_err();
        assert!(e.message.contains("dn node pair"), "{}", e.message);
    }

    async fn local_relay() -> HttpRelay {
        use dn_relay::limits::Limits;
        use dn_relay::server::{AppState as RelayState, serve};
        let mut conn = dn_store::Connection::open_in_memory().unwrap();
        dn_store::run_migrations(&mut conn, &[dn_relay::migration_set()]).unwrap();
        let clock = || (dn_store::now_ms() / 1000) as u64;
        let relay_state = RelayState::new(conn, Limits::default(), false, Box::new(clock)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(serve(listener, relay_state, std::future::pending()));
        HttpRelay::new(&url).unwrap()
    }

    /// A Node on a rented server with no address of its own: the app joins through the
    /// Relay in the link, compares the numbers, waits for the person's yes on the Node and
    /// records the Node by its Relay, with no direct address.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_relay_only_link_pairs_through_the_relay_and_says_what_is_not_there_yet() {
        use dn_sync_engine::relay_pair::{PersonAnswer, RelayOffer};
        let relay = local_relay().await;
        let node = DeviceKeys::generate().unwrap();
        let node_db = Mutex::new(
            dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap(),
        );
        let t = (dn_store::now_ms() / 1000) as u64;
        let mut offer =
            RelayOffer::open(&relay, "https://relay.example.net", None, node.public(), t)
                .await
                .unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), t).unwrap();
        assert_eq!(link.address, None);

        let st = state();
        let me = keys(&st).unwrap();
        let (pending, started) = begin_relay(
            1,
            me,
            link,
            "https://relay.example.net".into(),
            relay.clone(),
        )
        .await
        .unwrap();
        assert_eq!(started.numbers.iter().map(String::len).sum::<usize>(), 12);
        *st.node().pending.lock().await = Some(pending);
        *st.node().active.lock().await = Some(1);
        let waiting = {
            let st = st.clone();
            tokio::spawn(async move { join_wait(&st, st.node()).await })
        };
        // The Node's side: the request arrives, the person says yes.
        let join = loop {
            if let Some(j) = offer
                .read_join(&relay, &node_db, &node, || {
                    (dn_store::now_ms() / 1000) as u64
                })
                .await
                .unwrap()
            {
                break j;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(join.request.numbers.groups(), started.numbers);
        offer
            .finish_join(
                &relay,
                &node_db,
                &node,
                &join,
                PersonAnswer::Confirmed { by: None },
                dn_store::now_ms(),
            )
            .await
            .unwrap();
        let view = waiting.await.unwrap().unwrap();
        let paired = view.paired.unwrap();
        // Recorded by the Relay it was paired through, with nothing to connect to directly.
        assert_eq!(paired.address, "https://relay.example.net");
        let saved = link::get(&st.db().unwrap()).unwrap().unwrap();
        assert_eq!(saved.address, None);
        assert_eq!(
            saved.relay_url.as_deref(),
            Some("https://relay.example.net")
        );
        // Said plainly, not tried at some other address: no status or sync yet.
        assert!(!view.online);
        let problem = view.problem.unwrap();
        assert!(problem.contains("Relay"), "{problem}");
        // Sync didn't start, so it has no failures to report.
        assert_eq!((view.sync.failures, view.sync.last_synced_at), (0, None));
    }

    /// "They don't match" while the app waits for the Node, and the Node then says yes:
    /// nothing is recorded (the direct route).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancel_while_waiting_beats_a_later_yes_on_the_direct_route() {
        let (link, _node) = fake_node_after(true, Duration::from_millis(600)).await;
        let st = state();
        join_begin(&st, st.node(), &link).await.unwrap();
        let waiting = {
            let st = st.clone();
            tokio::spawn(async move { join_wait(&st, st.node()).await })
        };
        tokio::time::sleep(Duration::from_millis(150)).await;
        join_cancel(st.node()).await;
        let e = waiting.await.unwrap().unwrap_err();
        assert_eq!(e.code, "node_join_stopped");
        // The Node's yes comes after; still nothing here.
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(link::get(&st.db().unwrap()).unwrap().is_none());
    }

    /// A cancel (or Delete all) while the join is still reaching the Node isn't lost: the
    /// join that then comes up is closed, and a later yes records nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancel_while_the_join_is_being_set_up_is_not_lost() {
        let (link, _node) =
            fake_node_slow(true, Duration::from_millis(400), Duration::from_millis(100)).await;
        let st = state();
        let begin = {
            let st = st.clone();
            tokio::spawn(async move { join_begin(&st, st.node(), &link).await })
        };
        tokio::time::sleep(Duration::from_millis(150)).await;
        join_cancel(st.node()).await;
        let r = begin.await.unwrap();
        assert_eq!(r.unwrap_err().code, "node_join_stopped");
        assert_eq!(
            join_wait(&st, st.node()).await.unwrap_err().code,
            "node_no_join"
        );
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(link::get(&st.db().unwrap()).unwrap().is_none());
    }

    /// Sets up a Node that pairs through `relay`, and this app waiting for its answer.
    async fn relay_join_waiting(
        relay: &HttpRelay,
    ) -> (
        Arc<AppState>,
        dn_sync_engine::relay_pair::RelayOffer,
        DeviceKeys,
        Mutex<dn_store::Connection>,
        tokio::task::JoinHandle<IpcResult<NodeOverview>>,
    ) {
        use dn_sync_engine::relay_pair::RelayOffer;
        let node = DeviceKeys::generate().unwrap();
        let node_db = Mutex::new(
            dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap(),
        );
        let t = (dn_store::now_ms() / 1000) as u64;
        let offer = RelayOffer::open(relay, "https://relay.example.net", None, node.public(), t)
            .await
            .unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), t).unwrap();
        let st = state();
        let me = keys(&st).unwrap();
        let (pending, _) = begin_relay(
            7,
            me,
            link,
            "https://relay.example.net".into(),
            relay.clone(),
        )
        .await
        .unwrap();
        *st.node().pending.lock().await = Some(pending);
        *st.node().active.lock().await = Some(7);
        let waiting = {
            let st = st.clone();
            tokio::spawn(async move { join_wait(&st, st.node()).await })
        };
        (st, offer, node, node_db, waiting)
    }

    /// The Node's side: reads the request and says yes. Fails quietly once the app has
    /// closed its reply mailbox.
    async fn node_says_yes(
        relay: &HttpRelay,
        offer: &mut dn_sync_engine::relay_pair::RelayOffer,
        node: &DeviceKeys,
        node_db: &Mutex<dn_store::Connection>,
    ) {
        use dn_sync_engine::relay_pair::PersonAnswer;
        let join = loop {
            if let Some(j) = offer
                .read_join(relay, node_db, node, || (dn_store::now_ms() / 1000) as u64)
                .await
                .unwrap()
            {
                break j;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let _ = offer
            .finish_join(
                relay,
                node_db,
                node,
                &join,
                PersonAnswer::Confirmed { by: None },
                dn_store::now_ms(),
            )
            .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancel_while_waiting_beats_a_later_yes_through_the_relay() {
        let relay = local_relay().await;
        let (st, mut offer, node, node_db, waiting) = relay_join_waiting(&relay).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        join_cancel(st.node()).await;
        let e = waiting.await.unwrap().unwrap_err();
        assert_eq!(e.code, "node_join_stopped");
        node_says_yes(&relay, &mut offer, &node, &node_db).await;
        assert!(link::get(&st.db().unwrap()).unwrap().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_while_waiting_records_nothing_after() {
        let relay = local_relay().await;
        let (st, mut offer, node, node_db, waiting) = relay_join_waiting(&relay).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        crate::test_host::delete_all(&st).await;
        assert_eq!(
            waiting.await.unwrap().unwrap_err().code,
            "node_join_stopped"
        );
        node_says_yes(&relay, &mut offer, &node, &node_db).await;
        assert!(link::get(&st.db().unwrap()).unwrap().is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_relay_only_link_with_a_bad_relay_address_is_refused() {
        let st = state();
        let keys = DeviceKeys::generate().unwrap();
        let b64 = dn_sync::b64::encode;
        let expires = dn_store::now_ms() / 1000 + 600;
        // `http://` can't be in a link at all.
        let link = format!(
            "almend://pair?v=2&r=http://relay.example.net&m={}&n={}&s={}&e={expires}",
            b64(&[3; 32]),
            b64(&keys.public().to_bytes()),
            b64(&[1; 16]),
        );
        let e = join_begin(&st, st.node(), &link).await.unwrap_err();
        assert_eq!(e.code, "node_link");
        assert!(overview(&st).await.unwrap().paired.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_node_that_does_not_answer_is_offline_not_an_error() {
        let st = state();
        let node = DeviceKeys::generate().unwrap().public();
        link::save(
            &st.db().unwrap(),
            &node,
            "Home server",
            link::Reach {
                address: Some("127.0.0.1:9"),
                relay_url: None,
            },
            5,
        )
        .unwrap();
        let view = overview(&st).await.unwrap();
        assert!(!view.online);
        assert!(view.problem.is_none());
        assert_eq!(view.paired.unwrap().last_reached_at, Some(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_node_paired_is_an_empty_overview() {
        let view = overview(&state()).await.unwrap();
        assert!(view.paired.is_none() && !view.online && view.devices.is_empty());
    }

    /// The Devices page names this computer when the device list is empty: nothing paired, or
    /// the Node not answering.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_overview_names_this_computer_whether_or_not_the_node_answers() {
        let st = state();
        let name = overview(&st).await.unwrap().this_computer;
        assert!(!name.is_empty() && name == device_name());
        let node = DeviceKeys::generate().unwrap().public();
        link::save(
            &st.db().unwrap(),
            &node,
            "Home server",
            link::Reach {
                address: Some("127.0.0.1:9"),
                relay_url: None,
            },
            5,
        )
        .unwrap();
        let view = overview(&st).await.unwrap();
        assert!(!view.online && view.devices.is_empty());
        assert_eq!(view.this_computer, device_name());
    }
}
