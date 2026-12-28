//! dn-sync: device identity, pairing and (later) sync between a user's devices and their
//! Almend Node (ADR-0014, design note `docs/design/dn-sync.md`).
//!
//! This first part has no network code:
//! - [`identity`]: this device's long-term key pairs, kept in the secret store.
//! - [`pairing`]: the pairing link (QR code payload), the one-time secret, the proof that a
//!   joining device knows it, and the check numbers both sides show.
//! - [`devices`]: the device list of a group, stored in `sync_devices`.
//! - [`hlc`], [`change`], [`envelope`], [`inbox`]: sync step 1 (design note §14): the clock,
//!   change numbers and vectors, signed and sealed envelopes, and the inbox that applies
//!   changes in causal order.
//! - [`transport`]: the paired channel (TLS 1.3, each side pinning the other's key), its
//!   version handshake, and pairing over it.
//! - [`membership`], [`group`]: the Node-signed membership chain and the group key (step 2).
//! - [`records`]: synced records, conflicts and tombstones (step 3).
//! - [`session`]: a sync round between a device and its Node on the direct route (step 4).
//! - [`snapshot`]: snapshots and compaction, so a new device doesn't replay the whole
//!   history (#294).
//! - [`space`]: shared spaces (ADR-0035): the space chain, its steward, space identities
//!   and the space key.
//! - [`signed`]: the envelope every signed message to a Node shares (ADR-0014 §6a), signed
//!   on the sending device and verified on the Node, its nonce table, and the transaction
//!   that applies one.

pub mod at_rest;
pub mod b64;
pub mod change;
pub mod devices;
pub mod envelope;
pub mod group;
pub mod held_answer;
pub mod hlc;
pub mod identity;
pub mod inbox;
pub mod link;
pub mod membership;
pub mod node_call;
pub mod node_kinds;
pub mod pairing;
pub mod pause;
pub mod records;
pub mod relay_pair;
pub mod seal;
pub mod session;
pub mod signed;
pub mod snapshot;
pub mod space;
pub mod transport;
pub mod versions;

pub use devices::{Device, DeviceKind, DeviceList};
pub use identity::{DeviceId, DeviceKeys, PublicIdentity};
pub use pairing::{CheckNumbers, LinkText, PairingLink, PairingOffer};

/// Schema migrations for this crate (tables prefixed `sync_`). `dn-store` runs them.
pub fn migrations() -> &'static [&'static str] {
    &[
        devices::MIGRATION_DEVICES,
        inbox::MIGRATION,
        devices::MIGRATION_NODE_LINK,
        membership::MIGRATION,
        records::MIGRATION,
        session::MIGRATION,
        at_rest::MIGRATION,
        snapshot::MIGRATION,
        devices::MIGRATION_NODE_LINK_RELAY,
        signed::MIGRATION,
        pause::MIGRATION,
        node_call::MIGRATION,
        records::MIGRATION_REMOVALS,
        versions::MIGRATION,
        versions::MIGRATION_SHOWN,
        space::MIGRATION,
        space::request::MIGRATION,
        space::removal::MIGRATION,
        space::marks::MIGRATION,
        space::standby::MIGRATION,
        space::takeover::MIGRATION,
    ]
}

/// What can go wrong in this crate. No variant carries key material.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("the secret store failed: {0}")]
    Secrets(#[from] dn_secrets::SecretError),
    #[error("this device's stored keys are damaged ({0}); they were not replaced")]
    DamagedKeys(&'static str),
    #[error("the crypto library failed ({0})")]
    Crypto(&'static str),
    #[error("this isn't a valid pairing link: {0}")]
    BadLink(&'static str),
    #[error("this pairing link is for a newer version of Almend; update this app")]
    NewerLinkVersion,
    #[error("this pairing code has expired or was already used")]
    OfferClosed,
    #[error("the device at that address isn't the Node from the pairing link")]
    NodeKeyMismatch,
    #[error("this device couldn't prove it has the pairing code")]
    WrongProof,
    #[error("signature check failed")]
    BadSignature,
    #[error("device name must be 1 to 64 characters with no control characters")]
    BadName,
    #[error("that device is already in the list")]
    AlreadyPaired,
    #[error("that device isn't in the list")]
    UnknownDevice,
    #[error("that device was removed and can't be paired again with the same keys")]
    Removed,
    #[error("the connection failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("the secure connection failed: {0}")]
    Tls(String),
    #[error("the other device broke the protocol: {0}")]
    Protocol(&'static str),
    #[error("{0}")]
    VersionMismatch(VersionMismatch),
    #[error("the Node didn't accept this device")]
    Declined,
    #[error(
        "the membership chain has two different entries at one place; stop and check the Node's key"
    )]
    ForkedChain,
    #[error("this space's chain wasn't started by the steward the invitation named")]
    StewardMismatch,
    /// The steward and the backup owner both wrote the same place in a space chain: not a
    /// fork, a race the takeover rules settle (ADR-0035 Amendment A1.4).
    #[error("the steward and the backup owner both wrote one place in the space chain")]
    StewardRace,
    #[error("device {0} sent two different changes under one number")]
    Equivocation(DeviceId),
    #[error("the Node refused the sync: {0}")]
    Refused(String),
    /// This device keeps message versions and its group can't yet: it sends nothing until the
    /// named device is updated or removed (dn-sync.md §6.3.1).
    #[error("Update {0}, or remove it, first.")]
    VersionsHeld(String),
    /// The Node's protocol minor is below the one a request needs; nothing was sent.
    #[error(
        "the Node runs an older version (protocol {major}.{minor}). Update it to manage its \
         add-ons"
    )]
    NodeTooOld { major: u16, minor: u16 },
    /// A Relay refused a request or couldn't be reached; its own sentence, shown as is.
    #[error("{0}")]
    Relay(String),
    #[error("the local store refused a synced record: {0}")]
    Store(String),
    #[error("not yet: {0}; the next sync tries again")]
    NotYet(&'static str),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
}

/// Protocol majors that differ. The message names the side to update (ADR-0014 §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionMismatch {
    pub ours: u16,
    pub theirs: u16,
}

impl std::fmt::Display for VersionMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let side = if self.theirs > self.ours {
            "Update this app to sync"
        } else {
            "Update the other device to sync"
        };
        write!(
            f,
            "the other device speaks sync version {} and this one {}. {side}",
            self.theirs, self.ours
        )
    }
}

pub type Result<T> = std::result::Result<T, SyncError>;
