// SPDX-License-Identifier: Elastic-2.0
//! The Node's local control channel and pairing from the Node (`dn node pair`, ADR-0014 §2).
//!
//! **The channel:** `dn node run` listens on `<data folder>/control.sock`, a Unix socket
//! made owner-only inside the owner-only data folder. It also refuses a client whose user
//! isn't the folder's owner. Windows has no channel yet (#261).
//!
//! **Pairing:**
//! 1. `dn node pair` asks for an offer. The Node makes a one-time code (10 minutes) and
//!    returns the link to show.
//! 2. When a device connects with that code, the Node checks its proof and sends the check
//!    numbers to `dn node pair`. The person compares them with the device's screen and
//!    answers.
//! 3. Only "yes" adds the device. Closing `dn node pair`, Ctrl-C, or the code expiring
//!    ends the pairing, and nothing is added.
//!
//! **Devices** (#309): `dn node devices` lists the paired devices, and
//! `dn node remove-device <id>` removes one, with the same rules as a removal from a paired
//! device: its key is refused for good, and the group key rotates.
//!
//! **Rotating the records key** (`dn node rotate-records-key`, #335): the Node makes a new
//! key for its synced records, re-seals them in batches, reporting how many are left, then
//! deletes the old key and vacuums its database ([`dn_sync_engine::at_rest`]).
//!
//! One pairing at a time. Messages are JSON, one per line, at most [`MAX_LINE`] bytes.

use dn_sync::devices::DeviceKind;
use dn_sync::pairing::CheckNumbers;
use dn_sync_engine::node_pairing::PairingOffer;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc, oneshot};

pub const SOCKET_FILE: &str = "control.sock";
pub const MAX_LINE: usize = 64 * 1024;
/// What `dn node pair` is told when its code ran out (or stopped working after wrong tries).
pub const CODE_EXPIRED: &str = "the code expired; run dn node pair again for a new one";

/// From `dn node pair` to the Node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Start pairing; devices will connect to `address` (`host:port`).
    Pair { address: String },
    /// Start pairing through the Relay at `relay` (https), for a device that can't reach
    /// this Node directly; `address` is the optional direct address as well.
    PairRelay {
        relay: String,
        address: Option<String>,
    },
    /// The person's answer to the check numbers.
    Confirm { accepted: bool },
    /// List the paired devices (`dn node devices`).
    Devices,
    /// Remove a paired device (`dn node remove-device`).
    RemoveDevice { id: String },
    /// Rotate the key the synced records are sealed with.
    RotateRecordsKey,
    /// Check and keep a licence file (`dn node licence add`, #377).
    AddLicence { text: String },
    /// Refresh the licence from the licence service now (`dn node licence refresh`).
    RefreshLicence,
}

/// One paired device, as `dn node devices` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRow {
    pub id: String,
    pub name: String,
    /// `desktop`, `node` or `phone`.
    pub kind: String,
    /// Unix milliseconds.
    pub last_synced_at: Option<i64>,
}

/// What the control channel needs from the running Node besides pairing.
pub trait NodeOps: Send + Sync {
    fn devices(&self) -> Result<Vec<DeviceRow>, String>;
    /// Removes the device with this id (hex); returns its name.
    fn remove(&self, id: &str) -> Result<String, String>;
    /// What pairing through a Relay needs: this Node's keys and database.
    fn node_keys(&self) -> std::sync::Arc<dn_sync::identity::DeviceKeys>;
    fn node_db(&self) -> std::sync::Arc<std::sync::Mutex<dn_store::Connection>>;
    /// Adds a device that was just paired to the group (it gets every epoch's key), or
    /// takes it off the device list again and says why.
    fn add_to_group(&self, device: &dn_sync::devices::Device) -> Result<(), String>;
    /// Checks and keeps a licence file; returns what to tell the person.
    fn add_licence(&self, text: &str) -> Result<String, String>;
    /// Why pairing is refused right now (the licence), if it is.
    fn pairing_refused(&self) -> Option<String>;
    /// The devices paired and the licence's limits, for whether one more fits.
    fn pairing_room(&self) -> Result<crate::device_limits::Room, String>;
    /// Asks the licence loop to refresh the licence now.
    fn refresh_licence(&self);
    /// Takes a device whose pairing failed after it was listed off the list again, and drops
    /// any consent it signed, as a removal does.
    fn undo_pairing(&self, id: dn_sync::DeviceId);
}

/// What `dn node pair` says for [`Reply::PairingOpen`].
pub const PAIRING_OPEN: &str = "a pairing is already open; finish or close it first";

/// From the Node to `dn node pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    /// The code to show: the link (also the QR payload) and when it expires (Unix seconds).
    Offer {
        link: dn_sync::LinkText,
        expires_at: u64,
    },
    /// A pairing is already open here, so none was started (shown as [`PAIRING_OPEN`]).
    PairingOpen,
    /// A device proved it has the code; compare the numbers.
    Joining {
        name: String,
        kind: String,
        numbers: String,
    },
    Paired {
        name: String,
    },
    Declined,
    /// The licence has no room for the device, so none was added.
    LimitReached(crate::device_limits::Full),
    Devices {
        devices: Vec<DeviceRow>,
    },
    Removed {
        name: String,
    },
    /// A rotation's progress: records and conflicts still under the old key.
    Resealing {
        key: u32,
        left: u64,
    },
    /// The rotation is done: everything is sealed with `key`, and the old keys are gone.
    Rotated {
        key: u32,
    },
    /// A licence was checked and kept.
    LicenceAdded {
        message: String,
    },
    /// The licence loop was asked to refresh.
    RefreshAsked,
    Error {
        message: String,
    },
}

/// What a rotation needs from the running Node.
#[derive(Clone)]
pub struct Records {
    pub db: Arc<std::sync::Mutex<dn_store::Connection>>,
    pub records: Arc<dn_sync_engine::at_rest::NodeRecords>,
    pub secrets: Arc<dyn dn_secrets::SecretStore>,
}

/// Records and conflicts re-sealed per transaction, so devices aren't kept waiting long.
pub const RESEAL_BATCH: usize = 500;

/// Why a device wasn't added, when it is the licence's room or the licence itself: the
/// person is told which, as a typed answer rather than a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The licence has no room for the device.
    Full(crate::device_limits::Full),
    /// Anything else, as a sentence (including a licence whose limits can't be read).
    Other(String),
}

impl Failure {
    /// What the person's screen gets.
    pub fn reply(self) -> Reply {
        match self {
            Self::Full(full) => Reply::LimitReached(full),
            Self::Other(message) => Reply::Error { message },
        }
    }
}

/// A device that proved it has the code, waiting for the person's answer.
pub struct Joining {
    pub name: String,
    pub kind: DeviceKind,
    pub numbers: CheckNumbers,
    /// Set when the licence has no room for this device: the person is told, not asked.
    pub refused: Option<Failure>,
    /// The person's answer.
    pub answer: oneshot::Sender<bool>,
    /// How it ended: the device's name, or why it failed.
    pub result: oneshot::Receiver<Result<String, Failure>>,
}

/// The pairing that is open, shared between the control session and device connections.
pub struct OpenPairing {
    /// Tells this pairing from a later one, so an offer is only ever put back into the
    /// pairing it was taken from.
    pub id: u64,
    /// Taken by the device connection that is checking a proof; put back on a wrong proof.
    pub offer: Option<PairingOffer>,
    pub joining: mpsc::Sender<Joining>,
}

pub type PairingState = Arc<Mutex<Option<OpenPairing>>>;

static NEXT_PAIRING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_pairing_id() -> u64 {
    NEXT_PAIRING.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Desktop => "desktop",
        DeviceKind::Node => "node",
        DeviceKind::Phone => "phone",
    }
}

#[cfg(unix)]
pub(crate) use unix::session_io;
#[cfg(unix)]
pub use unix::{
    PairEvent, PairSession, bind, client_pair, client_pair_relay, client_request, client_rotate,
    pair_session, serve,
};

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::now_secs;
    use dn_sync::identity::PublicIdentity;
    use dn_sync::relay_pair::PairingRelay;
    use std::path::Path;
    use std::time::Duration;

    /// How often `dn node pair --relay` looks in the pairing mailbox.
    const RELAY_POLL: Duration = if cfg!(test) {
        Duration::from_millis(100)
    } else {
        Duration::from_secs(2)
    };
    use tokio::io::{
        AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
    };
    use tokio::net::{UnixListener, UnixStream};

    async fn read_line<T: for<'de> Deserialize<'de>>(
        reader: &mut BufReader<impl AsyncRead + Unpin>,
    ) -> Result<Option<T>, String> {
        let mut line = String::new();
        let n = (&mut *reader)
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)
            .await
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(None);
        }
        if n > MAX_LINE {
            return Err("control message too large".into());
        }
        serde_json::from_str(line.trim_end())
            .map(Some)
            .map_err(|_| "unreadable control message".into())
    }

    async fn write_line<W: AsyncWrite + Unpin, T: Serialize>(
        writer: &mut W,
        message: &T,
    ) -> Result<(), String> {
        let mut text = serde_json::to_string(message).map_err(|e| e.to_string())?;
        text.push('\n');
        writer
            .write_all(text.as_bytes())
            .await
            .map_err(|e| e.to_string())
    }

    /// Binds the control socket, replacing a stale one left by a crash.
    pub fn bind(data_dir: &Path) -> Result<UnixListener, String> {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let path = data_dir.join(SOCKET_FILE);
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket() {
                return Err(format!(
                    "{} exists and isn't a socket; remove it",
                    path.display()
                ));
            }
            std::fs::remove_file(&path)
                .map_err(|e| format!("couldn't remove the old {}: {e}", path.display()))?;
        }
        let listener = UnixListener::bind(&path)
            .map_err(|e| format!("couldn't open the control socket {}: {e}", path.display()))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("couldn't protect {}: {e}", path.display()))?;
        Ok(listener)
    }

    fn owner_uid(data_dir: &Path) -> Result<u32, String> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(data_dir)
            .map(|m| m.uid())
            .map_err(|e| format!("couldn't read {}: {e}", data_dir.display()))
    }

    /// Accepts control clients until the listener is dropped.
    pub async fn serve(
        listener: UnixListener,
        data_dir: std::path::PathBuf,
        node: PublicIdentity,
        pairing: PairingState,
        ops: std::sync::Arc<dyn NodeOps>,
        records: Records,
    ) {
        let Ok(owner) = owner_uid(&data_dir) else {
            eprintln!("dn node: control channel off: can't read the data folder's owner");
            return;
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            match stream.peer_cred() {
                Ok(cred) if cred.uid() == owner => {}
                _ => {
                    eprintln!("dn node: refused a control client that isn't the Node's user");
                    continue;
                }
            }
            let (node, pairing, ops, records) =
                (node, pairing.clone(), ops.clone(), records.clone());
            tokio::spawn(async move {
                if let Err(e) = session(stream, node, pairing, &*ops, records).await {
                    eprintln!("dn node: control: {e}");
                }
            });
        }
    }

    /// The reply for a code nobody could use: nothing the licence allows fits (each kind of
    /// device is at its limit), or the limits can't be read, which refuses too. `None` when a
    /// device could still be added.
    fn no_room(ops: &dyn NodeOps) -> Option<Reply> {
        match ops.pairing_room() {
            Ok(room) => room.nothing_fits().map(Reply::LimitReached),
            Err(message) => Some(Reply::Error { message }),
        }
    }

    fn licence_refusal(why: &str) -> Reply {
        Reply::Error {
            message: format!(
                "This Node can't pair devices: {why}. Add a licence with \
                 `dn node licence add --data-dir <dir> <file>`. {}.",
                crate::licence::GET_ONE
            ),
        }
    }

    async fn session(
        stream: UnixStream,
        node: PublicIdentity,
        pairing: PairingState,
        ops: &dyn NodeOps,
        records: Records,
    ) -> Result<(), String> {
        let (read, write) = stream.into_split();
        session_io(read, write, node, pairing, ops, records).await
    }

    /// One control session over any pair of byte streams: the Node's socket, or the pipe a
    /// desktop's pairing runs over (`app_pairing`).
    pub(crate) async fn session_io<X: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        read: X,
        mut write: W,
        node: PublicIdentity,
        pairing: PairingState,
        ops: &dyn NodeOps,
        records: Records,
    ) -> Result<(), String> {
        let mut reader = BufReader::new(read);
        let address = match read_line::<Request>(&mut reader).await? {
            Some(Request::Pair { address }) => {
                if let Some(why) = ops.pairing_refused() {
                    return write_line(&mut write, &licence_refusal(&why)).await;
                }
                if let Some(reply) = no_room(ops) {
                    return write_line(&mut write, &reply).await;
                }
                address
            }
            Some(Request::PairRelay { relay, address }) => {
                if let Some(why) = ops.pairing_refused() {
                    return write_line(&mut write, &licence_refusal(&why)).await;
                }
                if let Some(reply) = no_room(ops) {
                    return write_line(&mut write, &reply).await;
                }
                return relay_session(&mut reader, &mut write, pairing, ops, relay, address).await;
            }
            Some(Request::AddLicence { text }) => {
                let reply = match ops.add_licence(&text) {
                    Ok(message) => Reply::LicenceAdded { message },
                    Err(message) => Reply::Error { message },
                };
                return write_line(&mut write, &reply).await;
            }
            Some(Request::RefreshLicence) => {
                ops.refresh_licence();
                return write_line(&mut write, &Reply::RefreshAsked).await;
            }
            Some(Request::Devices) => {
                let reply = match ops.devices() {
                    Ok(devices) => Reply::Devices { devices },
                    Err(message) => Reply::Error { message },
                };
                return write_line(&mut write, &reply).await;
            }
            Some(Request::RemoveDevice { id }) => {
                let reply = match ops.remove(&id) {
                    Ok(name) => Reply::Removed { name },
                    Err(message) => Reply::Error { message },
                };
                return write_line(&mut write, &reply).await;
            }
            Some(Request::RotateRecordsKey) => {
                let reply = match rotate(&records, &mut write).await {
                    Ok(key) => Reply::Rotated { key },
                    Err(message) => Reply::Error { message },
                };
                return write_line(&mut write, &reply).await;
            }
            _ => {
                return write_line(
                    &mut write,
                    &Reply::Error {
                        message: "expected a request".into(),
                    },
                )
                .await;
            }
        };
        let (tx, mut rx) = mpsc::channel(1);
        let expires_at = {
            let mut slot = pairing.lock().await;
            if slot.is_some() {
                return write_line(&mut write, &Reply::PairingOpen).await;
            }
            let offer = match PairingOffer::new(&address, node, now_secs() as u64) {
                Ok(o) => o,
                Err(e) => {
                    return write_line(
                        &mut write,
                        &Reply::Error {
                            message: e.to_string(),
                        },
                    )
                    .await;
                }
            };
            let link = dn_sync::LinkText::new(offer.link().to_url().to_string());
            let expires_at = offer.link().expires_at;
            *slot = Some(OpenPairing {
                id: next_pairing_id(),
                offer: Some(offer),
                joining: tx,
            });
            if let Err(e) = write_line(&mut write, &Reply::Offer { link, expires_at }).await {
                // `dn node pair` went away before seeing the code: close it again.
                *slot = None;
                return Err(e);
            }
            expires_at
        };
        let result = pair_once(&mut reader, &mut write, &mut rx, expires_at).await;
        // However it ended, the code is gone.
        *pairing.lock().await = None;
        result
    }

    /// `dn node pair --relay`: the pairing mailbox lives on the Relay, so no device needs to
    /// reach this Node's address. Same shape as [`pair_once`]: a link, the check numbers,
    /// the person's yes or no.
    async fn relay_session<X: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        reader: &mut BufReader<X>,
        write: &mut W,
        pairing: PairingState,
        ops: &dyn NodeOps,
        relay_url: String,
        address: Option<String>,
    ) -> Result<(), String> {
        let error = |message: String| Reply::Error { message };
        // The link carries this address to the device, so it must be one a link may carry.
        if !dn_sync::pairing::valid_relay_url(&relay_url) {
            return write_line(
                write,
                &error(
                    "The Relay must be an https address, such as https://relay.example.org".into(),
                ),
            )
            .await;
        }
        let relay = match dn_relay::client::HttpRelay::new(&relay_url) {
            Ok(r) => r,
            Err(e) => return write_line(write, &error(e.to_string())).await,
        };
        {
            let mut slot = pairing.lock().await;
            if slot.is_some() {
                return write_line(write, &Reply::PairingOpen).await;
            }
            // Holds the place only: a device on the direct port finds no offer to answer.
            let (joining, _unused) = mpsc::channel(1);
            *slot = Some(OpenPairing {
                id: next_pairing_id(),
                offer: None,
                joining,
            });
        }
        let result = relay_pair_once(reader, write, ops, &relay, &relay_url, address).await;
        *pairing.lock().await = None;
        result
    }

    async fn relay_pair_once<X: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        reader: &mut BufReader<X>,
        write: &mut W,
        ops: &dyn NodeOps,
        relay: &impl PairingRelay,
        relay_url: &str,
        address: Option<String>,
    ) -> Result<(), String> {
        use dn_sync::SyncError;
        use dn_sync::devices::DeviceList;
        use dn_sync_engine::relay_pair::{PersonAnswer, RelayOffer};
        let (keys, db) = (ops.node_keys(), ops.node_db());
        let now = || now_secs() as u64;
        let mut offer = match RelayOffer::open(
            relay,
            relay_url,
            address.as_deref(),
            keys.public(),
            now(),
        )
        .await
        {
            Ok(o) => o,
            Err(e) => {
                return write_line(
                    write,
                    &Reply::Error {
                        message: e.to_string(),
                    },
                )
                .await;
            }
        };
        write_line(
            write,
            &Reply::Offer {
                link: dn_sync::LinkText::new(offer.link().to_url().to_string()),
                expires_at: offer.link().expires_at,
            },
        )
        .await?;
        let join = loop {
            tokio::select! {
                _ = tokio::time::sleep(RELAY_POLL) => {}
                _ = read_line::<Request>(reader) => {
                    // The person closed `dn node pair`. The mailbox ends with the code.
                    return Ok(());
                }
            }
            match offer.read_join(relay, &db, &keys, now).await {
                Ok(None) => {}
                Ok(Some(join)) => break join,
                Err(SyncError::OfferClosed) => {
                    return write_line(
                        write,
                        &Reply::Error {
                            message: CODE_EXPIRED.into(),
                        },
                    )
                    .await;
                }
                Err(e) => {
                    return write_line(
                        write,
                        &Reply::Error {
                            message: e.to_string(),
                        },
                    )
                    .await;
                }
            }
        };
        let class = crate::device_limits::Class::of(join.request.kind);
        let room = |ops: &dyn NodeOps| match ops.pairing_room() {
            Ok(room) => room.check(class).map_err(Failure::Full),
            Err(message) => Err(Failure::Other(message)),
        };
        if let Err(failure) = room(ops) {
            let reply = failure.reply();
            // Nothing to compare: the device is told no, and the person why.
            let _ = offer
                .finish_join(
                    relay,
                    &db,
                    &keys,
                    &join,
                    PersonAnswer::Declined,
                    dn_store::now_ms(),
                )
                .await;
            return write_line(write, &reply).await;
        }
        write_line(
            write,
            &Reply::Joining {
                name: join.request.name.clone(),
                kind: kind_name(join.request.kind).into(),
                numbers: join.request.numbers.to_string(),
            },
        )
        .await?;
        // No time limit: the person is comparing the numbers.
        let accepted = matches!(
            read_line::<Request>(reader).await,
            Ok(Some(Request::Confirm { accepted: true }))
        );
        // Checked again where the device is added: another pairing may have filled the room
        // while the person compared the numbers.
        let recheck = if accepted { room(ops).err() } else { None };
        let accepted = accepted && recheck.is_none();
        let answer = if accepted {
            PersonAnswer::Confirmed { by: None }
        } else {
            PersonAnswer::Declined
        };
        let reply = match offer
            .finish_join(relay, &db, &keys, &join, answer, dn_store::now_ms())
            .await
        {
            Ok(Some(device)) => match ops.add_to_group(&device) {
                Ok(()) => Reply::Paired { name: device.name },
                Err(message) => Reply::Error { message },
            },
            Ok(None) => recheck.map_or(Reply::Declined, Failure::reply),
            Err(e) => {
                // The device is added to the list before the answer is delivered. If the
                // Relay failed meanwhile, the person was told the pairing failed, so the
                // list must say so too: the same rollback as a failed group add.
                let identity = &join.request.identity;
                let lock = || db.lock().unwrap_or_else(|p| p.into_inner());
                let added = DeviceList::by_signing_key(&lock(), &identity.ed25519);
                if let Ok(Some(d)) = added
                    && d.is_member()
                {
                    ops.undo_pairing(d.id);
                }
                Reply::Error {
                    message: e.to_string(),
                }
            }
        };
        write_line(write, &reply).await
    }

    /// Rotates the records key, a batch at a time, reporting progress. The database is let
    /// go between batches, so devices keep syncing.
    async fn rotate<W: AsyncWrite + Unpin>(r: &Records, write: &mut W) -> Result<u32, String> {
        let lock = || r.db.lock().unwrap_or_else(|p| p.into_inner());
        let keys = r.records.keys();
        let started = keys
            .rotate(&lock(), &*r.secrets)
            .map_err(|e| format!("couldn't start the rotation: {e}"))?;
        let mut left = started.left;
        loop {
            write_line(
                write,
                &Reply::Resealing {
                    key: started.current,
                    left,
                },
            )
            .await?;
            if left == 0 {
                break;
            }
            left = keys
                .reseal_batch(&lock(), RESEAL_BATCH)
                .map_err(|e| format!("re-sealing stopped: {e}. Run it again to go on"))?;
            tokio::task::yield_now().await;
        }
        // Another rotation may have left something under the old key in between.
        if !keys
            .finish(&lock(), &*r.secrets)
            .map_err(|e| format!("couldn't remove the old key: {e}. Run it again to go on"))?
        {
            return Err("something is still sealed with the old key; run it again".into());
        }
        Ok(keys.current())
    }

    async fn pair_once<X: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
        reader: &mut BufReader<X>,
        write: &mut W,
        rx: &mut mpsc::Receiver<Joining>,
        expires_at: u64,
    ) -> Result<(), String> {
        let left = expires_at.saturating_sub(now_secs() as u64);
        let joining = tokio::select! {
            j = rx.recv() => j.ok_or("the pairing closed")?,
            _ = tokio::time::sleep(Duration::from_secs(left)) => {
                return write_line(write, &Reply::Error {
                    message: CODE_EXPIRED.into(),
                }).await;
            }
            closed = read_line::<Request>(reader) => {
                // The person closed `dn node pair` (or sent something unexpected).
                let _ = closed;
                return Ok(());
            }
        };
        if let Some(failure) = joining.refused {
            // Nothing to compare: the device is told no, and the person why.
            let _ = joining.answer.send(false);
            return write_line(write, &failure.reply()).await;
        }
        write_line(
            write,
            &Reply::Joining {
                name: joining.name.clone(),
                kind: kind_name(joining.kind).into(),
                numbers: joining.numbers.to_string(),
            },
        )
        .await?;
        // No time limit: the person is comparing the numbers.
        let accepted = matches!(
            read_line::<Request>(reader).await,
            Ok(Some(Request::Confirm { accepted: true }))
        );
        let _ = joining.answer.send(accepted);
        let reply = match joining.result.await {
            Ok(Ok(name)) => Reply::Paired { name },
            Ok(Err(failure)) if accepted => failure.reply(),
            _ => Reply::Declined,
        };
        write_line(write, &reply).await
    }

    /// One request and its reply, for `dn node devices` and `dn node remove-device`.
    pub async fn client_request(data_dir: &Path, request: &Request) -> Result<Reply, String> {
        let path = data_dir.join(SOCKET_FILE);
        let stream = UnixStream::connect(&path).await.map_err(|e| {
            format!(
                "couldn't reach the running Node at {}: {e}. Is `dn node run` running?",
                path.display()
            )
        })?;
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);
        write_line(&mut write, request).await?;
        match read_line::<Reply>(&mut reader).await? {
            Some(Reply::Error { message }) => Err(message),
            Some(Reply::PairingOpen) => Err(PAIRING_OPEN.into()),
            Some(reply) => Ok(reply),
            None => Err("the Node closed the connection".into()),
        }
    }

    /// `dn node rotate-records-key`: asks the running Node to rotate, showing progress.
    /// Returns the new key's number.
    pub async fn client_rotate(data_dir: &Path, mut show: impl FnMut(&str)) -> Result<u32, String> {
        let path = data_dir.join(SOCKET_FILE);
        let stream = UnixStream::connect(&path).await.map_err(|e| {
            format!(
                "couldn't reach the running Node at {}: {e}. Is `dn node run` running?",
                path.display()
            )
        })?;
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);
        write_line(&mut write, &Request::RotateRecordsKey).await?;
        loop {
            match read_line::<Reply>(&mut reader)
                .await?
                .ok_or("the Node closed the connection before the rotation finished; run it again to go on")?
            {
                Reply::Resealing { key, left } => {
                    show(&format!("Re-sealing with key {key}: {left} left"));
                }
                Reply::Rotated { key } => return Ok(key),
                Reply::Error { message } => return Err(message),
                _ => return Err("the Node sent an unexpected reply".into()),
            }
        }
    }

    /// `dn node pair`: asks the running Node for a code, shows it, and asks the person to
    /// compare the numbers.
    pub async fn client_pair(
        data_dir: &Path,
        address: String,
        ask: impl FnMut(&str, &str, &str) -> bool,
        show: impl FnMut(&str),
    ) -> Result<String, String> {
        client_pair_request(data_dir, Request::Pair { address }, ask, show).await
    }

    /// `dn node pair --relay <url>`: the same, through a Relay.
    pub async fn client_pair_relay(
        data_dir: &Path,
        relay: String,
        address: Option<String>,
        ask: impl FnMut(&str, &str, &str) -> bool,
        show: impl FnMut(&str),
    ) -> Result<String, String> {
        client_pair_request(data_dir, Request::PairRelay { relay, address }, ask, show).await
    }

    async fn client_pair_request(
        data_dir: &Path,
        request: Request,
        mut ask: impl FnMut(&str, &str, &str) -> bool,
        mut show: impl FnMut(&str),
    ) -> Result<String, String> {
        let path = data_dir.join(SOCKET_FILE);
        let stream = UnixStream::connect(&path).await.map_err(|e| {
            format!(
                "couldn't reach the running Node at {}: {e}. Is `dn node run` running?",
                path.display()
            )
        })?;
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);
        write_line(&mut write, &request).await?;
        loop {
            let reply = read_line::<Reply>(&mut reader)
                .await?
                .ok_or("the Node closed the pairing")?;
            match reply {
                Reply::Offer { link, expires_at } => {
                    let minutes = expires_at.saturating_sub(now_secs() as u64).div_ceil(60);
                    show(&format!(
                        "Open this link on the device you're pairing, or paste it there. \
                         It works once, for {minutes} minutes:\n\n  {}\n\nWaiting for the device…",
                        link.as_str()
                    ));
                }
                Reply::Joining {
                    name,
                    kind,
                    numbers,
                } => {
                    let accepted = ask(&name, &kind, &numbers);
                    write_line(&mut write, &Request::Confirm { accepted }).await?;
                }
                Reply::Paired { name } => return Ok(name),
                Reply::Declined => {
                    return Err("Pairing stopped. Nothing was added.".into());
                }
                Reply::Error { message } => return Err(message),
                Reply::PairingOpen => return Err(PAIRING_OPEN.into()),
                Reply::LimitReached(full) => return Err(full.message()),
                Reply::Devices { .. }
                | Reply::Removed { .. }
                | Reply::Resealing { .. }
                | Reply::Rotated { .. }
                | Reply::LicenceAdded { .. }
                | Reply::RefreshAsked => {
                    return Err("the Node sent an unexpected reply".into());
                }
            }
        }
    }

    /// What a pairing opened with [`pair_session`] reports, in order. The last event ends it.
    #[derive(Clone, PartialEq, Eq)]
    pub enum PairEvent {
        /// The code to show, and when it runs out (Unix seconds).
        Offer { link: String, expires_at: u64 },
        /// A device proved it has the code: compare the numbers and [`PairSession::answer`].
        Joining {
            name: String,
            kind: String,
            numbers: String,
        },
        /// The device was added.
        Paired { name: String },
        /// The pairing was declined, by the person or on the numbers, and nothing was added.
        Declined,
        /// A pairing is already open on the Node (another app window or `dn node pair`), so
        /// none was started.
        Busy,
        /// The licence has no room for the device, so none was added.
        Full(crate::device_limits::Full),
        /// It ended without adding a device, for another reason.
        Ended { reason: String },
    }

    /// `Debug` hides the link: it is a live one-time secret.
    impl std::fmt::Debug for PairEvent {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::Offer { expires_at, .. } => f
                    .debug_struct("Offer")
                    .field("link", &"***")
                    .field("expires_at", expires_at)
                    .finish(),
                Self::Joining { name, kind, .. } => f
                    .debug_struct("Joining")
                    .field("name", name)
                    .field("kind", kind)
                    .finish(),
                Self::Paired { name } => f.debug_struct("Paired").field("name", name).finish(),
                Self::Declined => f.write_str("Declined"),
                Self::Busy => f.write_str("Busy"),
                Self::Full(full) => f.debug_tuple("Full").field(full).finish(),
                Self::Ended { reason } => f.debug_struct("Ended").field("reason", reason).finish(),
            }
        }
    }

    /// One pairing on the running Node, driven by an app: `dn node pair` as events out and
    /// answers in. Dropping it closes the pairing, and the code stops working.
    pub struct PairSession {
        pub events: tokio::sync::mpsc::Receiver<PairEvent>,
        answers: tokio::sync::mpsc::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
    }

    impl PairSession {
        /// "They match" (`true`) or "They don't match" (`false`) for the numbers shown.
        pub async fn answer(&self, accepted: bool) {
            let _ = self.answers.send(accepted).await;
        }
    }

    impl Drop for PairSession {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    /// Opens a pairing on the Node running in `data_dir`; devices connect to `address`
    /// (`host:port`).
    pub fn pair_session(data_dir: &Path, address: String) -> PairSession {
        let (events_tx, events) = tokio::sync::mpsc::channel(8);
        let (answers, mut answers_rx) = tokio::sync::mpsc::channel(1);
        let path = data_dir.join(SOCKET_FILE);
        let task = tokio::spawn(async move {
            let ended = |reason: String| PairEvent::Ended { reason };
            let stream = match UnixStream::connect(&path).await {
                Ok(s) => s,
                Err(e) => {
                    let _ = events_tx
                        .send(ended(format!("couldn't reach the Node: {e}")))
                        .await;
                    return;
                }
            };
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            if let Err(e) = write_line(&mut write, &Request::Pair { address }).await {
                let _ = events_tx.send(ended(e)).await;
                return;
            }
            loop {
                let next = tokio::select! {
                    reply = read_line::<Reply>(&mut reader) => reply,
                    Some(accepted) = answers_rx.recv() => {
                        if let Err(e) = write_line(&mut write, &Request::Confirm { accepted }).await {
                            let _ = events_tx.send(ended(e)).await;
                            return;
                        }
                        continue;
                    }
                };
                let event = match next {
                    Ok(Some(Reply::Offer { link, expires_at })) => PairEvent::Offer {
                        link: link.as_str().to_owned(),
                        expires_at,
                    },
                    Ok(Some(Reply::Joining {
                        name,
                        kind,
                        numbers,
                    })) => PairEvent::Joining {
                        name,
                        kind,
                        numbers,
                    },
                    Ok(Some(Reply::Paired { name })) => PairEvent::Paired { name },
                    Ok(Some(Reply::Declined)) => PairEvent::Declined,
                    Ok(Some(Reply::Error { message })) => ended(message),
                    Ok(Some(Reply::PairingOpen)) => PairEvent::Busy,
                    Ok(Some(Reply::LimitReached(full))) => PairEvent::Full(full),
                    Ok(Some(_)) => ended("the Node sent an unexpected reply".into()),
                    Ok(None) => ended("the Node closed the pairing".into()),
                    Err(e) => ended(e),
                };
                let last = matches!(
                    event,
                    PairEvent::Paired { .. }
                        | PairEvent::Declined
                        | PairEvent::Busy
                        | PairEvent::Full(_)
                        | PairEvent::Ended { .. }
                );
                if events_tx.send(event).await.is_err() || last {
                    return;
                }
            }
        });
        PairSession {
            events,
            answers,
            task,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The code `dn node pair` shows is a live one-time secret: a `{:?}` of the reply
        /// (a log line, a panic) doesn't show it, and on the line it is the plain string.
        #[test]
        fn the_offer_reply_hides_its_link_from_debug() {
            let reply = Reply::Offer {
                link: dn_sync::LinkText::new("almend://pair?v=1&s=SECRETSECRET"),
                expires_at: 7,
            };
            let shown = format!("{reply:?}");
            assert!(!shown.contains("SECRETSECRET"), "{shown}");
            let line = serde_json::to_string(&reply).unwrap();
            assert!(line.contains("almend://pair?v=1&s=SECRETSECRET"), "{line}");
            assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), reply);
        }
        use dn_relay::client::HttpRelay;
        use dn_relay::limits::Limits;
        use dn_relay::server::{AppState, serve as serve_relay};
        use dn_store::MigrationSet;
        use dn_sync::devices::{Device, DeviceList};
        use dn_sync::identity::DeviceKeys;
        use dn_sync::pairing::PairingLink;
        use dn_sync_engine::relay_pair::join_through_relay;
        use std::sync::Mutex as StdMutex;

        /// Only what pairing through a Relay uses.
        struct Fake {
            keys: Arc<DeviceKeys>,
            db: Arc<StdMutex<dn_store::Connection>>,
            added: StdMutex<Vec<String>>,
            /// Devices the pairing flow took off the list again, through `undo_pairing` (the
            /// Node's own drops the consents they signed too).
            undone: StdMutex<Vec<dn_sync::DeviceId>>,
            /// What the licence allows, as (computers, phones); none names no limit.
            limits: Option<(u32, u32)>,
        }

        impl NodeOps for Fake {
            fn devices(&self) -> Result<Vec<DeviceRow>, String> {
                Ok(vec![])
            }
            fn remove(&self, _: &str) -> Result<String, String> {
                Err("not in this test".into())
            }
            fn node_keys(&self) -> Arc<DeviceKeys> {
                self.keys.clone()
            }
            fn node_db(&self) -> Arc<StdMutex<dn_store::Connection>> {
                self.db.clone()
            }
            fn add_to_group(&self, device: &Device) -> Result<(), String> {
                self.added.lock().unwrap().push(device.name.clone());
                Ok(())
            }
            fn refresh_licence(&self) {}
            fn add_licence(&self, _: &str) -> Result<String, String> {
                Err("not in this test".into())
            }
            fn pairing_refused(&self) -> Option<String> {
                None
            }
            fn pairing_room(&self) -> Result<crate::device_limits::Room, String> {
                let members = DeviceList::members(&self.db.lock().unwrap()).unwrap();
                Ok(crate::device_limits::Room {
                    counts: crate::device_limits::Counts::of(members.iter().map(|d| d.kind)),
                    limits: self
                        .limits
                        .map(|(computers, phones)| crate::device_limits::Limits {
                            computers,
                            phones,
                        }),
                })
            }
            fn undo_pairing(&self, id: dn_sync::DeviceId) {
                self.undone.lock().unwrap().push(id);
                let _ = DeviceList::remove(&self.db.lock().unwrap(), id, dn_store::now_ms());
            }
        }

        async fn relay() -> HttpRelay {
            let mut conn = dn_store::Connection::open_in_memory().unwrap();
            dn_store::run_migrations(&mut conn, &[dn_relay::migration_set()]).unwrap();
            let clock = || now_secs() as u64;
            let state = AppState::new(conn, Limits::default(), false, Box::new(clock)).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(serve_relay(listener, state, std::future::pending()));
            HttpRelay::new(&url).unwrap()
        }

        /// Runs the Node's side of `dn node pair --relay` against a real Relay server, with
        /// the person answering `answer`, and a phone joining through the link it shows.
        async fn run(
            answer: bool,
        ) -> (
            Reply,
            Option<Result<Option<()>, String>>,
            Vec<String>,
            usize,
        ) {
            run_with(answer, None).await
        }

        /// [`run`] under a licence that allows `limits` (computers, phones).
        async fn run_with(
            answer: bool,
            limits: Option<(u32, u32)>,
        ) -> (
            Reply,
            Option<Result<Option<()>, String>>,
            Vec<String>,
            usize,
        ) {
            let relay = relay().await;
            let node = Arc::new(DeviceKeys::generate().unwrap());
            let phone = DeviceKeys::generate().unwrap();
            let db = Arc::new(StdMutex::new(
                dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())])
                    .unwrap(),
            ));
            let ops = Fake {
                keys: node,
                db: db.clone(),
                added: StdMutex::new(vec![]),
                undone: StdMutex::new(vec![]),
                limits,
            };
            let (cli, server) = UnixStream::pair().unwrap();
            let (sr, mut sw) = server.into_split();
            let mut sreader = BufReader::new(sr);
            let (cr, mut cw) = cli.into_split();
            let mut creader = BufReader::new(cr);

            let node_side = relay_pair_once(
                &mut sreader,
                &mut sw,
                &ops,
                &relay,
                "https://relay.example.net",
                None,
            );
            let cli_side = async {
                let Some(Reply::Offer { link, .. }) = read_line(&mut creader).await.unwrap() else {
                    panic!("an offer first");
                };
                // The Node has no address: the link has none either.
                let link = PairingLink::parse(link.as_str(), now_secs() as u64).unwrap();
                assert_eq!(link.address, None);
                let pending = join_through_relay(
                    &relay,
                    &phone,
                    &link,
                    "iPhone",
                    DeviceKind::Phone,
                    now_secs() as u64,
                )
                .await
                .unwrap();
                let first = read_line(&mut creader).await.unwrap();
                if let Some(refused @ Reply::LimitReached(_)) = first {
                    // Refused before the numbers: the device is told no.
                    let device_saw = pending
                        .answer(&relay, &phone)
                        .await
                        .map_err(|e| e.to_string());
                    return (refused, device_saw);
                }
                let Some(Reply::Joining {
                    name,
                    kind,
                    numbers,
                }) = first
                else {
                    panic!("the check numbers");
                };
                assert_eq!((name.as_str(), kind.as_str()), ("iPhone", "phone"));
                assert_eq!(numbers, pending.numbers.to_string());
                write_line(&mut cw, &Request::Confirm { accepted: answer })
                    .await
                    .unwrap();
                let last = read_line::<Reply>(&mut creader).await.unwrap().unwrap();
                let device_saw = pending
                    .answer(&relay, &phone)
                    .await
                    .map_err(|e| e.to_string());
                (last, device_saw)
            };
            let (done, (last, device_saw)) = tokio::join!(node_side, cli_side);
            done.unwrap();
            let members = DeviceList::members(&db.lock().unwrap()).unwrap().len();
            let added = ops.added.lock().unwrap().clone();
            (last, Some(device_saw), added, members)
        }

        #[tokio::test]
        async fn dn_node_pair_relay_adds_the_device_after_a_yes() {
            let (last, device, added, members) = run(true).await;
            assert_eq!(
                last,
                Reply::Paired {
                    name: "iPhone".into()
                }
            );
            assert_eq!(device, Some(Ok(Some(()))));
            assert_eq!(added, vec!["iPhone".to_owned()]);
            // The Node itself isn't in this test's list; the phone is.
            assert_eq!(members, 1);
        }

        /// The Node's side of the Relay, but the answer can't be delivered.
        struct NoAnswer<'a>(&'a HttpRelay);

        impl PairingRelay for NoAnswer<'_> {
            async fn create(&self, keys: &DeviceKeys, expires_at: u64) -> dn_sync::Result<()> {
                self.0.create(keys, expires_at).await
            }
            async fn deliver(
                &self,
                _: dn_sync::pairing::MailboxId,
                _: &[u8],
            ) -> dn_sync::Result<()> {
                Err(dn_sync::SyncError::Relay("The Relay is gone.".into()))
            }
            async fn fetch(&self, owner: &DeviceKeys) -> dn_sync::Result<Option<Vec<u8>>> {
                self.0.fetch(owner).await
            }
            async fn close(&self, owner: &DeviceKeys) -> dn_sync::Result<()> {
                self.0.close(owner).await
            }
        }

        /// The person said yes, but the Relay failed before the device was told: the list
        /// must not keep a device the person was told wasn't paired.
        #[tokio::test]
        async fn dn_node_pair_relay_removes_the_device_when_the_answer_cannot_be_delivered() {
            let relay = relay().await;
            let node = Arc::new(DeviceKeys::generate().unwrap());
            let phone = DeviceKeys::generate().unwrap();
            let db = Arc::new(StdMutex::new(
                dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())])
                    .unwrap(),
            ));
            let ops = Fake {
                keys: node,
                db: db.clone(),
                added: StdMutex::new(vec![]),
                undone: StdMutex::new(vec![]),
                limits: None,
            };
            let (cli, server) = UnixStream::pair().unwrap();
            let (sr, mut sw) = server.into_split();
            let mut sreader = BufReader::new(sr);
            let (cr, mut cw) = cli.into_split();
            let mut creader = BufReader::new(cr);
            let node_relay = NoAnswer(&relay);
            let node_side = relay_pair_once(
                &mut sreader,
                &mut sw,
                &ops,
                &node_relay,
                "https://relay.example.net",
                None,
            );
            let cli_side = async {
                let Some(Reply::Offer { link, .. }) = read_line(&mut creader).await.unwrap() else {
                    panic!("an offer first");
                };
                let link = PairingLink::parse(link.as_str(), now_secs() as u64).unwrap();
                join_through_relay(
                    &relay,
                    &phone,
                    &link,
                    "iPhone",
                    DeviceKind::Phone,
                    now_secs() as u64,
                )
                .await
                .unwrap();
                let Some(Reply::Joining { .. }) = read_line(&mut creader).await.unwrap() else {
                    panic!("the check numbers");
                };
                write_line(&mut cw, &Request::Confirm { accepted: true })
                    .await
                    .unwrap();
                read_line::<Reply>(&mut creader).await.unwrap().unwrap()
            };
            let (done, last) = tokio::join!(node_side, cli_side);
            done.unwrap();
            assert!(matches!(last, Reply::Error { .. }), "{last:?}");
            assert!(ops.added.lock().unwrap().is_empty());
            assert_eq!(DeviceList::members(&db.lock().unwrap()).unwrap().len(), 0);
            // Through the Node's cleanup, so a consent the device signed goes with it.
            assert_eq!(*ops.undone.lock().unwrap(), vec![phone.id()]);
        }

        /// A pairing through a Relay the licence has no room for is refused before the numbers
        /// are shown: the device is told no, nothing is added, and the person is told why.
        #[tokio::test]
        async fn dn_node_pair_relay_refuses_a_kind_the_licence_has_no_room_for() {
            // Room for one computer (the Node) and no phones: a phone has no room.
            let (last, device, added, members) = run_with(true, Some((2, 0))).await;
            let Reply::LimitReached(full) = last else {
                panic!("{last:?}");
            };
            assert_eq!(full.class, crate::device_limits::Class::Phone);
            assert_eq!((full.limits.computers, full.limits.phones), (2, 0));
            assert!(!matches!(device, Some(Ok(Some(())))), "{device:?}");
            assert!(added.is_empty());
            assert_eq!(members, 0);
            // Room for a phone: it pairs.
            let (last, _, added, members) = run_with(true, Some((1, 1))).await;
            assert!(matches!(last, Reply::Paired { .. }), "{last:?}");
            assert_eq!((added.len(), members), (1, 1));
        }

        #[tokio::test]
        async fn dn_node_pair_relay_adds_nothing_after_a_no() {
            let (last, device, added, members) = run(false).await;
            assert_eq!(last, Reply::Declined);
            assert!(
                matches!(device, Some(Ok(None)) | Some(Err(_))),
                "{device:?}"
            );
            assert!(added.is_empty());
            assert_eq!(members, 0);
        }
    }
}
