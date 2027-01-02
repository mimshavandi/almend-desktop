//! The paired channel between a device and its Node (ADR-0014 §2, §4, §8).
//!
//! - **TLS 1.3 only** (rustls with the aws-lc-rs provider), with **raw public keys**
//!   (RFC 7250) instead of certificates: each side presents its Ed25519 device key, and
//!   each side checks the other's key against the one it already knows. No certificate
//!   authority, no host names, no session resumption.
//!   - A device connecting to its Node **pins** the Node's key: from the pairing link
//!     while pairing, from the device list after that. Any other key fails the handshake
//!     with [`SyncError::NodeKeyMismatch`]. That's also why a proxy that terminates TLS
//!     breaks pairing on purpose (§4): it can't present the Node's key.
//!   - The Node accepts any Ed25519 key in the handshake, then decides who it is: a
//!     paired device, or a device that's pairing with a code. A removed device is refused
//!     either way. (The Node's side is in the commercial sync engine.)
//! - **Version handshake:** the first frames are a `hello` each way with the protocol's
//!   major and minor version. A different major refuses to sync, and the message names
//!   the side to update ([`SyncError::VersionMismatch`]). No partial sync.
//! - **Frames:** a 4-byte big-endian length, then a JSON message, at most
//!   [`MAX_FRAME`] bytes.
//! - **Channel binding:** both sides derive 32 bytes from the TLS exporter (RFC 8446
//!   §7.5). The pairing proof covers them, so a proof can't be used on another connection.
//!
//! Time limits on unauthenticated peers belong to the Node runtime, which knows when no
//! person is waiting on a prompt.

use crate::devices::DeviceKind;
use crate::identity::DeviceKeys;
use crate::pairing::{CheckNumbers, LinkText, PairingLink, join_proof};
use crate::{Result, SyncError, VersionMismatch, b64};
use ::aws_lc_rs::digest::{SHA256, digest};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs};
use rustls::pki_types::{
    CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime,
};
use rustls::sign::CertifiedKey;
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::{TlsConnector, TlsStream};

/// Name of the protocol in the `hello` frame and in ALPN.
pub const PROTOCOL: &str = "almend-node";
/// The name builds made before the rename use. Offered after [`PROTOCOL`] and answered in kind,
/// so a device and a Node on either side of the rename still sync.
pub const PROTOCOL_LEGACY: &str = "demios-node";
/// Protocol major version: a different major refuses to sync.
pub const PROTOCOL_MAJOR: u16 = 1;
/// Protocol minor version: newer minors only add optional fields and messages a peer sends
/// only to a peer of that minor or later.
/// - 1: `SyncStart.applied`, `SyncState.floor` and the snapshot messages (#294).
/// - 2: the add-on messages (`AddonsRequest`, `AddonConsent` and their answers, ADR-0014
///   §6a), and a message a peer can't read is answered `Refused` with the protocol
///   version, the channel kept open.
/// - 3: the call mailbox (ADR-0016 Amendment C, #759).
/// - 4: `SetPaused` and its answers, and `jobs_paused` on `Addons` (ADR-0014 §6a, pause-all).
/// - 6: the Connect server messages (`ConnectServersRequest`, `ConnectServer`,
///   `ConnectRemove` and their answers; design note "Connect on the Node").
/// - 7: the Node's own sign-in for a Connect server (`ConnectSigninStart`,
///   `ConnectCallback` and their answers).
/// - 5: `HeldAnswer` and its answers (`dn-held-answer v1`, design note "Connect on the
///   Node" §3a), and `HeldItem.origins`.
/// - 8: a redaction of a message the peer already holds is applied by the Node and by
///   devices (ADR-0022); an older peer skips it.
/// - 9: the Node's activity rows (`ActivityRequest`, `Activity`, `ActivityDrop`,
///   `ActivityDropped`; #940).
/// - 10: message versions (`docs/design/dn-sync.md` §6.3.1): `MessageRow.parent_id`,
///   `SyncState.minors` and `versions_on`, and `SyncStart.versions_on`. Once every member is
///   at 10 the Node switches versions on, and refuses a device below 10 from then on.
/// - 11: a paired desktop opens a pairing on the Node and answers its check numbers
///   (`PairStart`, `PairStatus`, `PairAnswer`, `PairCancel` and their answers; ADR-0014 §2:
///   the device that started the pairing confirms).
pub const PROTOCOL_MINOR: u16 = 11;
/// What [`Channel::recv`] reports for a frame that isn't a message this side knows.
pub const UNREADABLE: &str = "unreadable message";
/// Largest frame accepted, in bytes.
pub const MAX_FRAME: usize = 64 * 1024;
/// Largest frame once the other side is a checked member and the channel carries sync
/// (envelopes up to 1 MiB, base64, a few per frame).
pub const MAX_SYNC_FRAME: usize = 4 * 1024 * 1024;
const EXPORTER_LABEL: &[u8] = b"EXPORTER-almend-node-channel";
const EXPORTER_LABEL_LEGACY: &[u8] = b"EXPORTER-demios-node-channel";
/// DER prefix of an Ed25519 SubjectPublicKeyInfo (RFC 8410), followed by the 32 key bytes.
const ED25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

/// The DER SubjectPublicKeyInfo of an Ed25519 key, as TLS raw public keys carry it.
pub fn ed25519_spki(key: &[u8; 32]) -> Vec<u8> {
    let mut der = ED25519_SPKI_PREFIX.to_vec();
    der.extend_from_slice(key);
    der
}

/// The Ed25519 key in a raw public key certificate, or `None` for any other certificate. It
/// only reads the key: it proves nothing about who holds it (see [`verify_ed25519`]).
pub fn ed25519_from_spki(der: &[u8]) -> Option<[u8; 32]> {
    der.strip_prefix(&ED25519_SPKI_PREFIX)?.try_into().ok()
}

/// The crypto provider every sync TLS config uses.
pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

/// A rustls error as a [`SyncError`].
pub fn tls_error(e: rustls::Error) -> SyncError {
    SyncError::Tls(e.to_string())
}

/// This device's signing key as a raw public key certificate, for its side of the handshake.
pub fn certified_key(keys: &DeviceKeys, provider: &CryptoProvider) -> Result<Arc<CertifiedKey>> {
    let pkcs8 = keys.signing_pkcs8()?;
    let der = PrivatePkcs8KeyDer::from(pkcs8.to_vec());
    let signing = provider
        .key_provider
        .load_private_key(der.into())
        .map_err(tls_error)?;
    let spki = ed25519_spki(&keys.public().ed25519);
    Ok(Arc::new(CertifiedKey::new(
        vec![CertificateDer::from(spki)],
        signing,
    )))
}

/// Checks the peer's handshake signature against the Ed25519 key in its certificate. A TLS
/// verifier must call this; without it the peer hasn't shown it holds the key.
pub fn verify_ed25519(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
    algs: &WebPkiSupportedAlgorithms,
) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
    if dss.scheme != SignatureScheme::ED25519 {
        return Err(rustls::Error::PeerIncompatible(
            rustls::PeerIncompatible::NoSignatureSchemesInCommon,
        ));
    }
    rustls::crypto::verify_tls13_signature_with_raw_key(
        message,
        &SubjectPublicKeyInfoDer::from(cert.as_ref()),
        dss,
        algs,
    )
}

/// Client side: accepts only the pinned Ed25519 key.
#[derive(Debug)]
pub struct PinnedServer {
    expected: Vec<u8>,
    algs: WebPkiSupportedAlgorithms,
    mismatch: AtomicBool,
}

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if intermediates.is_empty() && end_entity.as_ref() == self.expected.as_slice() {
            Ok(ServerCertVerified::assertion())
        } else {
            self.mismatch.store(true, Ordering::SeqCst);
            Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(
            rustls::PeerIncompatible::Tls13RequiredForQuic,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_ed25519(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// The joining device's TLS config: it accepts only the server key `pinned` and offers this
/// device's key. A [`Channel`] opened on it can trust its peer key.
pub fn client_config(
    keys: &DeviceKeys,
    pinned: &[u8; 32],
) -> Result<(ClientConfig, Arc<PinnedServer>)> {
    client_config_offering(keys, pinned, &[PROTOCOL, PROTOCOL_LEGACY])
}

/// [`client_config`], offering only the protocol names in `protocols`.
pub fn client_config_offering(
    keys: &DeviceKeys,
    pinned: &[u8; 32],
    protocols: &[&str],
) -> Result<(ClientConfig, Arc<PinnedServer>)> {
    let provider = provider();
    let verifier = Arc::new(PinnedServer {
        expected: ed25519_spki(pinned),
        algs: provider.signature_verification_algorithms,
        mismatch: AtomicBool::new(false),
    });
    let key = certified_key(keys, &provider)?;
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(tls_error)?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_client_cert_resolver(Arc::new(
            rustls::client::AlwaysResolvesClientRawPublicKeys::new(key),
        ));
    config.alpn_protocols = protocols.iter().map(|p| p.as_bytes().to_vec()).collect();
    config.enable_sni = false;
    config.resumption = rustls::client::Resumption::disabled();
    Ok((config, verifier))
}

/// A message on the channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Hello {
        protocol: String,
        major: u16,
        minor: u16,
    },
    /// A pairing device's keys and proof. Its Ed25519 key is the one it presented in TLS.
    Join {
        x25519: String,
        name: String,
        kind: String,
        proof: String,
    },
    JoinAnswer {
        accepted: bool,
    },
    /// A paired device asks for the Node's status (Settings › Node).
    StatusRequest,
    /// The Node's status, as every client shows it.
    Status(NodeStatus),
    /// A paired device asks for the device list (Settings › Node).
    DevicesRequest,
    /// The current members, the Node included.
    Devices {
        devices: Vec<DeviceInfo>,
    },
    /// A paired device removes a device (itself included, to unpair). The Node can't be
    /// removed this way.
    RemoveDevice {
        id: String,
    },
    /// A paired device asks for the held calls waiting for a person (ADR-0014 §6;
    /// read-only for now, ADR-0019).
    HeldRequest,
    /// The held calls waiting, oldest first.
    Held {
        items: Vec<HeldItem>,
    },
    /// A current member asks for the Node's activity rows with an id above `after`, oldest
    /// first (minor 9). Read-only.
    ActivityRequest {
        after: i64,
        limit: u32,
    },
    /// A page of the Node's activity rows, as stored (already redacted: no secret, and a
    /// Sensitive call's fingerprint only). `more` is true when rows past the page remain.
    Activity {
        rows: Vec<NodeActivityRow>,
        more: bool,
        /// The Node's clock, so a desktop can tell when it is far off (0: not sent).
        #[serde(default)]
        now_ms: i64,
    },
    /// A current member asks the Node to delete its activity rows up to the Delete, which
    /// was `age_ms` ago by the desktop's clock (minor 9): Delete activity on a desktop. The
    /// Node cuts at its own now minus that age, so the clocks needn't agree; rows it wrote
    /// after stay.
    ActivityDrop {
        age_ms: i64,
    },
    /// The rows were deleted.
    ActivityDropped {
        removed: u64,
        /// The highest id among the Node's own rows it dropped (0: none): the desktop
        /// passes them by id.
        up_to_id: i64,
    },
    /// A current member asks for the Node's Connect servers (minor 6). Read-only.
    ConnectServersRequest,
    /// The Node's Connect servers, by id.
    ConnectServers {
        servers: Vec<NodeConnectServer>,
    },
    /// A desktop's signed `dn-connect-server v1` (minor 6): `message` is the signed bytes and
    /// `signature` its Ed25519 signature, both base64url.
    ConnectServer {
        message: String,
        signature: String,
    },
    /// A desktop's signed `dn-connect-remove v1` (minor 6), in the same form.
    ConnectRemove {
        message: String,
        signature: String,
    },
    /// A desktop's signed `dn-connect-signin v1` (minor 7): the Node starts its own sign-in
    /// for a server and answers `ConnectSigninStarted` or `ConnectRefused`.
    ConnectSigninStart {
        message: String,
        signature: String,
    },
    /// The Node started a sign-in: its id (32 hex digits) and the authorization address,
    /// signed by the Node (`dn_connect::signin::AuthUrl`), both base64url.
    ConnectSigninStarted {
        signin_id: String,
        url_message: String,
        url_signature: String,
    },
    /// A desktop's signed `dn-connect-callback v1` with the callback address sealed to the
    /// Node (minor 7): `enc` and `ciphertext` are base64url. Answered `ConnectApplied` once
    /// the Node holds the tokens, or `ConnectRefused`.
    ConnectCallback {
        message: String,
        signature: String,
        enc: String,
        ciphertext: String,
    },
    /// The message was applied: the server, and its new revision (none after a removal).
    ConnectApplied {
        server: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
        /// Something the person should do themselves, in one sentence (a removal whose
        /// service has no way to cancel the sign-in).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
    },
    /// The message was refused and nothing changed. `reason` is a code, or `unavailable`;
    /// `detail` is one plain sentence, absent for `unavailable`.
    ConnectRefused {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// A desktop's signed answer to one held call (minor 5, `dn-held-answer v1`): `message`
    /// is the signed bytes and `signature` its Ed25519 signature, both base64url.
    HeldAnswer {
        message: String,
        signature: String,
    },
    /// The answer was applied: the call is now `approved` or `denied`.
    HeldAnswered {
        state: String,
    },
    /// The answer was refused and nothing changed. `reason` is a code; `detail` is one plain
    /// sentence, absent for `unavailable`.
    HeldAnswerRefused {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// A desktop asks the Node to open a pairing (minor 11, ADR-0014 §2): devices connect to
    /// `address`, or through the Relay `relay` (https), with `address` as the optional direct
    /// address. Answered `PairOffer` or `PairRefused`.
    PairStart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// The pairing is open: the link (also the QR payload) and when it expires (Unix seconds).
    PairOffer {
        link: LinkText,
        expires_at: u64,
    },
    /// The device that opened the pairing asks where it stands. Answered `PairProgress`.
    PairStatus,
    /// The device that opened the pairing answers the check numbers it was shown. `attempt`
    /// and `numbers` are the ones from [`PairProgress::Joining`]: the Node acts only on an
    /// answer for the exact attempt and numbers it is waiting on, so a stale or replayed
    /// answer can't confirm another one. Answered `PairProgress`.
    PairAnswer {
        accepted: bool,
        attempt: String,
        numbers: String,
    },
    /// The device that opened the pairing closes it. Answered `Done`.
    PairCancel,
    /// Where the pairing stands.
    PairProgress(PairProgress),
    /// The pairing wasn't opened. `reason` is a code (`busy`, `licence`, `kind`,
    /// `unavailable`); `detail` is one plain sentence, absent for `unavailable`.
    PairRefused {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// The request was done.
    Done,
    /// A device starts a sync round: how much of the membership chain it has, and what it
    /// has applied (author id hex -> seq).
    SyncStart {
        chain_len: u64,
        vector: std::collections::BTreeMap<String, u64>,
        /// What the device has applied, for compaction (minor 1).
        #[serde(default)]
        applied: std::collections::BTreeMap<String, u64>,
        /// The device has seen message versions on in this group (minor 10): a Node restored
        /// from a backup records it before it admits anyone else.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        versions_on: bool,
    },
    /// The Node's answer: the chain entries the device lacks, and what the Node has applied.
    SyncState {
        entries: Vec<ChainEntry>,
        vector: std::collections::BTreeMap<String, u64>,
        /// Envelopes at or below this are no longer in the Node's log: a device that lacks
        /// any of them asks for a snapshot (minor 1).
        #[serde(default)]
        floor: std::collections::BTreeMap<String, u64>,
        /// The protocol minor of each current member, by device id; 0 for one not seen since
        /// it updated (minor 10).
        #[serde(default)]
        minors: std::collections::BTreeMap<String, u16>,
        /// Message versions are on for the group (minor 10).
        #[serde(default)]
        versions_on: bool,
    },
    /// A device asks for the Node's current snapshot (minor 1).
    SnapshotRequest,
    /// The snapshot the Node has ready: the vector it covers and its sealed size.
    Snapshot {
        vector: std::collections::BTreeMap<String, u64>,
        size: u64,
    },
    /// A device asks for the sealed snapshot's bytes from `offset`.
    SnapshotPull {
        vector: std::collections::BTreeMap<String, u64>,
        offset: u64,
    },
    /// Up to 1 MiB of the sealed snapshot (base64); `more` when another pull gets more.
    SnapshotChunk {
        data: String,
        more: bool,
    },
    /// Envelopes (base64) for the Node to keep and apply.
    Push {
        envelopes: Vec<String>,
    },
    /// How many were new to the Node.
    Pushed {
        stored: u32,
    },
    /// A device asks for envelopes after its vector.
    Pull {
        vector: std::collections::BTreeMap<String, u64>,
    },
    /// Envelopes (base64) the device lacks; `more` when another `Pull` gets more.
    Envelopes {
        envelopes: Vec<String>,
        more: bool,
    },
    /// The request was refused; the reason is shown as plain text.
    Refused {
        reason: String,
    },
    /// A current member asks for the Node's add-ons (minor 2, ADR-0014 §6a). Read-only.
    AddonsRequest,
    /// The Node's add-ons, one per add-on in its build.
    Addons {
        /// The Node's name.
        node: String,
        protocol_minor: u16,
        addons: Vec<NodeAddon>,
        /// Whether background jobs are paused (minor 4), and who paused them and when (Unix ms).
        #[serde(default)]
        jobs_paused: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paused_by: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paused_at: Option<i64>,
    },
    /// A desktop's signed pause or resume of every background job (minor 4): `message` is the
    /// signed bytes and `signature` its Ed25519 signature, both base64url.
    SetPaused {
        message: String,
        signature: String,
    },
    /// The pause message was applied: the state now in force.
    SetPausedApplied {
        paused: bool,
        /// Who set the state now in force (their name, if still a member) and when (Unix ms).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signer_name: Option<String>,
        at: i64,
    },
    /// The pause message was refused and nothing changed (`reason` is a code, as for a consent).
    SetPausedRefused {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// A desktop's signed consent for one add-on (minor 2): `message` is the signed bytes
    /// and `signature` its Ed25519 signature, both base64url.
    AddonConsent {
        message: String,
        signature: String,
    },
    /// The consent was applied: the add-on as now in force.
    AddonConsentApplied {
        addon: Box<NodeAddon>,
    },
    /// The consent was refused and nothing changed. `reason` is a code (ADR-0014 §6a, or
    /// `unavailable`: the Node couldn't check it now, try again); `detail` is one plain
    /// sentence naming what didn't match, and is absent for `unavailable`.
    AddonConsentRefused {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
}

/// Where a pairing that a desktop opened on the Node stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PairProgress {
    /// No pairing of this device is open (it ended, or was never opened).
    None,
    /// The code is out; no device has used it yet.
    Waiting { expires_at: u64 },
    /// A device proved it has the code: compare the numbers (three groups of four digits)
    /// and answer.
    Joining {
        name: String,
        kind: String,
        numbers: String,
        /// Names this joining device's attempt; an answer must carry it with the numbers.
        attempt: String,
    },
    /// The device was added to the group.
    Paired { name: String },
    /// The numbers didn't match, or the person said no. Nothing was added.
    Declined,
    /// The code ran out before a device used it.
    Expired,
    /// Too many wrong tries: the code stopped working.
    Locked,
    /// It failed after the numbers were answered, or the Node couldn't go on.
    Failed { message: String },
    /// The licence has no room for the device: nothing was added. `kind` is what was refused
    /// (`computer` or `phone`); the Node counts as one of the computers.
    Full {
        kind: String,
        computers: u32,
        max_computers: u32,
        phones: u32,
        max_phones: u32,
    },
    /// A state this version doesn't know (a newer Node sent it). Whoever reads it says the
    /// device needs an update; it is never sent.
    #[serde(other)]
    Unknown,
}

/// One add-on of a Node's build, as a paired device lists it (ADR-0014 §6a). Never its
/// settings, memory, secrets, runs, logs, or the consent's signed bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAddon {
    pub id: String,
    /// Shown as plain text.
    pub name: String,
    pub version: String,
    pub api_major: u32,
    /// Lowercase hex.
    pub manifest_sha256: String,
    /// Each request as the manifest declares it.
    pub permissions: Vec<NodeRequest>,
    /// As the consent in force says; `false` when there's none.
    pub enabled: bool,
    /// The allowed permissions in force, each for a request the running manifest makes.
    pub allowed: Vec<NodeAllowed>,
    /// The services whose content it may read (`mcp:<server>`).
    pub origins: Vec<String>,
    /// The consent in force, if any.
    pub consent: Option<NodeConsent>,
    /// The nonce of the last consent applied (hex), for `replaces`; `None` if never.
    pub last_nonce: Option<String>,
    /// The `request_sha256` of each request the consent in force didn't decide.
    pub needs_consent: Vec<String>,
    /// Why it isn't running, in plain words; `None` while it runs.
    pub not_running: Option<String>,
}

/// One permission request of an add-on's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRequest {
    /// The permission, as the signed message names it (e.g. `chats_read`).
    pub permission: String,
    /// Lowercase hex.
    pub request_sha256: String,
    /// The request as the manifest serialises it, with the tools or hosts it names.
    pub request: serde_json::Value,
}

/// An allowed permission and its scope, in the signed form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAllowed {
    pub request_sha256: String,
    pub scope: serde_json::Value,
}

/// Who gave the consent in force, and for what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeConsent {
    /// The signer's device id (hex).
    pub signer: String,
    /// Its name in the device list, if it's listed.
    pub signer_name: Option<String>,
    /// Unix milliseconds, on the signer's clock.
    pub signed_at: i64,
    pub version: String,
    pub manifest_sha256: String,
    pub nonce: String,
    /// Whether it passes the Node's checks now (a current desktop signed it, for this
    /// Node). One that doesn't grants nothing.
    pub holds: bool,
}

/// One of the Node's activity rows on the wire (#940). `id` is the Node's row id: the cursor
/// a desktop asks the next page with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeActivityRow {
    pub id: i64,
    /// Unix milliseconds, the Node's clock.
    pub at_ms: i64,
    pub capability_id: String,
    pub title: String,
    pub server_id: String,
    pub risk: String,
    pub who_kind: String,
    pub who_id: Option<String>,
    pub who_name: Option<String>,
    pub job_name: Option<String>,
    pub approval: Option<String>,
    /// The device that answered a held call (its name when it answered).
    #[serde(default)]
    pub via_device: Option<String>,
    pub result: String,
    pub reason: Option<String>,
    pub arguments: Option<String>,
    pub fingerprint: Option<String>,
    /// The origins of a service with a data rule, as stored.
    #[serde(default)]
    pub origins: Option<String>,
}

/// A Connect server on the Node, as a device shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeConnectServer {
    /// The catalogue entry's id.
    pub server: String,
    /// The serial of the catalogue it came from.
    pub serial: u64,
    pub client_id: Option<String>,
    /// Tools the person turned off.
    pub tools_off: Vec<String>,
    /// The desktop that signed it (id, hex) and when (Unix ms, its clock).
    pub signer: String,
    pub signed_at: i64,
    /// The revision a change must name in `replaces` (hex).
    pub revision: String,
    /// Unix milliseconds, the Node's clock.
    pub applied_at: i64,
    /// Whether the Node holds a sign-in to the service. A Node that doesn't say (an older
    /// build) reads as not signed in.
    #[serde(default)]
    pub signed_in: bool,
}

/// A held call as a paired device shows it: everything the review needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldItem {
    pub id: String,
    /// The add-on's id.
    pub plugin: String,
    /// The job's name.
    pub job: String,
    /// The capability id, e.g. `plugin.brief.send_mail`.
    pub tool: String,
    /// What the call does, in plain words (shown as plain text, never markup).
    pub summary: String,
    /// The exact arguments, as stored (JSON text).
    pub arguments: String,
    pub arguments_sha256: String,
    /// Where the arguments' content came from (origin ids, sorted): part of what an answer
    /// covers ([`call_sha256`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<String>,
    /// Unix seconds, as the Node's job clock keeps them.
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

impl HeldItem {
    /// What a desktop signs to answer this call: the hash of the call exactly as it was
    /// received, its `arguments` string untouched (not parsed and written again), so it is
    /// the hash the Node computes from its own row ([`call_sha256`]).
    pub fn call_sha256(&self) -> [u8; 32] {
        call_sha256(&self.id, &self.tool, &self.arguments, &self.origins)
    }
}

/// One membership chain entry on the wire (base64).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainEntry {
    pub bytes: String,
    pub signature: String,
}

/// One device in the list a client shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// The device id (hex).
    pub id: String,
    pub name: String,
    /// `desktop`, `node` or `phone`.
    pub kind: String,
    /// Unix milliseconds.
    pub last_synced_at: Option<i64>,
    /// The device that asked.
    pub this_device: bool,
}

/// What a Node reports about itself (ADR-0014 §7, §8): its version, the secret store in
/// use, and how many devices are paired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeStatus {
    pub name: String,
    pub version: String,
    /// Stable id of the store, e.g. `systemd_credential` or `insecure_plaintext`.
    pub secret_store: String,
    /// What the status screen says, e.g. "Encrypted file, key from a systemd credential".
    pub secret_store_label: String,
    /// `false` for a plaintext store: every client shows a warning.
    pub protected_at_rest: bool,
    pub devices: u32,
    /// `true` when the person chose to accept connections from outside the local network
    /// (ADR-0014 §4a); every client says so. `None` from older Nodes, which don't report
    /// it: clients then don't show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reachable_from_outside: Option<bool>,
    /// The Node's licence (ADR-0014 §9a). `None` from older Nodes, which don't check one:
    /// clients then don't show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<dn_licence::Status>,
}

/// An open, authenticated channel whose versions match.
pub struct Channel<S> {
    tls: TlsStream<S>,
    max_frame: usize,
    peer: [u8; 32],
    binding: [u8; 32],
    peer_minor: u16,
    /// The protocol name both sides agreed in ALPN: [`PROTOCOL`] or [`PROTOCOL_LEGACY`].
    protocol: &'static str,
}

impl<S> std::fmt::Debug for Channel<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Channel")
            .field("peer", &b64::encode(&self.peer))
            .field("peer_minor", &self.peer_minor)
            .finish_non_exhaustive()
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Channel<S> {
    /// Wraps a finished TLS connection, taking the peer's key from its certificate and the
    /// channel binding from the session.
    ///
    /// **The peer key is only as good as the TLS config that made `tls`.** Open a channel
    /// only on a connection whose config checked the peer's key: [`client_config`] pinning
    /// the expected key, or the Node's acceptor, which checks the client's signature. A
    /// config that accepts any certificate makes the key here unauthenticated.
    pub fn open(tls: TlsStream<S>) -> Result<Self> {
        let peer = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|certs| certs.first())
            .and_then(|c| ed25519_from_spki(c.as_ref()))
            .ok_or(SyncError::Protocol("no peer key"))?;
        let negotiated = match &tls {
            TlsStream::Client(s) => s.get_ref().1.alpn_protocol(),
            TlsStream::Server(s) => s.get_ref().1.alpn_protocol(),
        };
        let (protocol, label) = match negotiated {
            Some(p) if p == PROTOCOL.as_bytes() => (PROTOCOL, EXPORTER_LABEL),
            Some(p) if p == PROTOCOL_LEGACY.as_bytes() => (PROTOCOL_LEGACY, EXPORTER_LABEL_LEGACY),
            _ => return Err(SyncError::Protocol("not an Almend Node connection")),
        };
        let mut binding = [0u8; 32];
        match &tls {
            TlsStream::Client(s) => s
                .get_ref()
                .1
                .export_keying_material(&mut binding, label, None),
            TlsStream::Server(s) => s
                .get_ref()
                .1
                .export_keying_material(&mut binding, label, None),
        }
        .map_err(tls_error)?;
        Ok(Self {
            tls,
            max_frame: MAX_FRAME,
            peer,
            binding,
            peer_minor: 0,
            protocol,
        })
    }

    /// The other side's Ed25519 key, as checked in the TLS handshake.
    pub fn peer_signing_key(&self) -> &[u8; 32] {
        &self.peer
    }

    /// The protocol name both sides agreed in ALPN: [`PROTOCOL`] or [`PROTOCOL_LEGACY`].
    pub fn protocol(&self) -> &'static str {
        self.protocol
    }

    /// The channel binding (TLS exporter), the same on both sides of one connection.
    pub fn binding(&self) -> &[u8; 32] {
        &self.binding
    }

    /// Allows sync-sized frames ([`MAX_SYNC_FRAME`]). Call it only once the other side is
    /// a checked member (the Node once it has checked the device, a device after
    /// [`connect`]).
    pub fn allow_sync_frames(&mut self) {
        self.max_frame = MAX_SYNC_FRAME;
    }

    /// The other side's protocol minor version.
    pub fn peer_minor(&self) -> u16 {
        self.peer_minor
    }

    pub async fn send(&mut self, message: &Message) -> Result<()> {
        let body = serde_json::to_vec(message).map_err(|_| SyncError::Protocol("encode"))?;
        self.send_frame(&body).await
    }

    /// Sends `body` as one frame, as is. [`send`](Self::send) uses it; on its own it's for
    /// tests of how a peer answers a message it can't read.
    pub async fn send_frame(&mut self, body: &[u8]) -> Result<()> {
        if body.len() > self.max_frame {
            return Err(SyncError::Protocol("frame too large"));
        }
        let len = u32::try_from(body.len()).map_err(|_| SyncError::Protocol("frame too large"))?;
        self.tls.write_all(&len.to_be_bytes()).await?;
        self.tls.write_all(body).await?;
        self.tls.flush().await?;
        Ok(())
    }

    /// The next message. A whole frame that isn't a message this side knows is
    /// `SyncError::Protocol(UNREADABLE)`, and the channel stays in step: the caller may
    /// answer the commercial sync engine's `unreadable_refusal` and go on.
    pub async fn recv(&mut self) -> Result<Message> {
        let mut len = [0u8; 4];
        self.tls.read_exact(&mut len).await?;
        let len = u32::from_be_bytes(len) as usize;
        if len > self.max_frame {
            return Err(SyncError::Protocol("frame too large"));
        }
        let mut body = vec![0u8; len];
        self.tls.read_exact(&mut body).await?;
        serde_json::from_slice(&body).map_err(|_| SyncError::Protocol(UNREADABLE))
    }

    /// This side's version handshake message.
    pub fn hello(&self) -> Message {
        Message::Hello {
            protocol: self.protocol.to_owned(),
            major: PROTOCOL_MAJOR,
            minor: PROTOCOL_MINOR,
        }
    }

    /// Checks the peer's version handshake and records its minor version.
    pub fn check_hello(&mut self, message: Message) -> Result<()> {
        let Message::Hello {
            protocol,
            major,
            minor,
        } = message
        else {
            return Err(SyncError::Protocol("expected hello"));
        };
        if protocol != self.protocol {
            return Err(SyncError::Protocol("not an Almend Node connection"));
        }
        if major != PROTOCOL_MAJOR {
            return Err(SyncError::VersionMismatch(VersionMismatch {
                ours: PROTOCOL_MAJOR,
                theirs: major,
            }));
        }
        self.peer_minor = minor;
        Ok(())
    }

    /// Shuts the TLS session down cleanly.
    pub async fn close(mut self) -> Result<()> {
        self.tls.shutdown().await?;
        Ok(())
    }
}

/// Connects to a Node whose Ed25519 key is `node_key`, and exchanges versions.
pub async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    keys: &DeviceKeys,
    node_key: &[u8; 32],
) -> Result<Channel<S>> {
    let (config, verifier) = client_config(keys, node_key)?;
    let name = ServerName::try_from(PROTOCOL).map_err(|_| SyncError::Protocol("server name"))?;
    let tls = match TlsConnector::from(Arc::new(config)).connect(name, io).await {
        Ok(tls) => tls,
        Err(_) if verifier.mismatch.load(Ordering::SeqCst) => {
            return Err(SyncError::NodeKeyMismatch);
        }
        Err(e) => return Err(SyncError::Tls(e.to_string())),
    };
    let mut channel = Channel::open(TlsStream::Client(tls))?;
    let ours = channel.hello();
    channel.send(&ours).await?;
    let reply = channel.recv().await?;
    channel.check_hello(reply)?;
    Ok(channel)
}

pub fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Desktop => "desktop",
        DeviceKind::Node => "node",
        DeviceKind::Phone => "phone",
    }
}

/// The joining device's side, after [`join`]: show the numbers, then wait for the Node.
pub struct JoinPending<S> {
    channel: Channel<S>,
    pub numbers: CheckNumbers,
}

impl<S: AsyncRead + AsyncWrite + Unpin> JoinPending<S> {
    /// Waits for the person to confirm on the Node. No time limit: they may be reading the
    /// numbers. The pairing code's own expiry still applies on the Node.
    pub async fn answer(mut self) -> Result<Channel<S>> {
        match self.channel.recv().await? {
            Message::JoinAnswer { accepted: true } => Ok(self.channel),
            Message::JoinAnswer { accepted: false } => Err(SyncError::Declined),
            _ => Err(SyncError::Protocol("expected the Node's answer")),
        }
    }

    /// Stops pairing (the numbers didn't match).
    pub async fn cancel(self) -> Result<()> {
        self.channel.close().await
    }
}

/// Pairs this device with the Node in `link`: connects pinned to the Node's key, proves
/// it has the code on this connection, and returns the numbers to compare.
pub async fn join<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    keys: &DeviceKeys,
    link: &PairingLink,
    name: &str,
    kind: DeviceKind,
) -> Result<JoinPending<S>> {
    if kind == DeviceKind::Node {
        return Err(SyncError::Protocol("a Node doesn't join another Node"));
    }
    let mut channel = connect(io, keys, &link.node.ed25519).await?;
    let proof = join_proof(link, &keys.public(), channel.binding());
    channel
        .send(&Message::Join {
            x25519: b64::encode(&keys.public().x25519),
            name: name.to_owned(),
            kind: kind_name(kind).to_owned(),
            proof: b64::encode(&proof),
        })
        .await?;
    Ok(JoinPending {
        channel,
        numbers: CheckNumbers::new(&link.node, &keys.public()),
    })
}

/// SHA-256 of a held call as a person is shown it: its id, the capability, the exact
/// arguments text and the origins of their content (sorted, each once). Each part is length
/// prefixed, so no two calls frame to the same bytes.
pub fn call_sha256(approval: &str, tool: &str, arguments: &str, origins: &[String]) -> [u8; 32] {
    let mut origins: Vec<&str> = origins.iter().map(String::as_str).collect();
    origins.sort_unstable();
    origins.dedup();
    let mut bytes = b"dn-held-call v1".to_vec();
    let mut part = |text: &str| {
        bytes.extend(u32::try_from(text.len()).unwrap_or(u32::MAX).to_be_bytes());
        bytes.extend(text.as_bytes());
    };
    part(approval);
    part(tool);
    part(arguments);
    for o in origins {
        part(o);
    }
    let mut h = [0u8; 32];
    h.copy_from_slice(digest(&SHA256, &bytes).as_ref());
    h
}

#[cfg(test)]
mod tests {
    /// A state a newer Node adds reads as `Unknown`, not as a parse failure, so an older app
    /// can say it needs an update.
    #[test]
    fn a_pairing_state_from_a_newer_node_reads_as_unknown() {
        let now: super::PairProgress =
            serde_json::from_str(r#"{"state":"from_the_future","extra":1}"#).unwrap();
        assert_eq!(now, super::PairProgress::Unknown);
        let known: super::PairProgress = serde_json::from_str(r#"{"state":"declined"}"#).unwrap();
        assert_eq!(known, super::PairProgress::Declined);
    }

    use super::*;

    #[test]
    fn the_pairing_messages_keep_their_wire_shape() {
        let start = Message::PairStart {
            address: Some("192.168.1.20:7443".into()),
            relay: None,
        };
        let text = serde_json::to_string(&start).unwrap();
        assert_eq!(
            text,
            r#"{"type":"pair_start","address":"192.168.1.20:7443"}"#
        );
        assert_eq!(serde_json::from_str::<Message>(&text).unwrap(), start);
        let joining = Message::PairProgress(PairProgress::Joining {
            name: "Phone".into(),
            kind: "phone".into(),
            numbers: "4821 0937 5512".into(),
            attempt: "a1".into(),
        });
        let text = serde_json::to_string(&joining).unwrap();
        assert_eq!(
            text,
            r#"{"type":"pair_progress","state":"joining","name":"Phone","kind":"phone","numbers":"4821 0937 5512","attempt":"a1"}"#
        );
        assert_eq!(serde_json::from_str::<Message>(&text).unwrap(), joining);
        assert_eq!(
            serde_json::to_string(&Message::PairProgress(PairProgress::None)).unwrap(),
            r#"{"type":"pair_progress","state":"none"}"#
        );
        assert_eq!(
            serde_json::to_string(&Message::PairAnswer {
                accepted: true,
                attempt: "a1".into(),
                numbers: "4821 0937 5512".into(),
            })
            .unwrap(),
            r#"{"type":"pair_answer","accepted":true,"attempt":"a1","numbers":"4821 0937 5512"}"#
        );
    }

    #[test]
    fn the_activity_messages_keep_their_wire_shape() {
        let req = Message::ActivityRequest {
            after: 7,
            limit: 25,
        };
        let text = serde_json::to_string(&req).unwrap();
        assert_eq!(text, r#"{"type":"activity_request","after":7,"limit":25}"#);
        assert_eq!(serde_json::from_str::<Message>(&text).unwrap(), req);
        let dropped = Message::ActivityDropped {
            removed: 3,
            up_to_id: 8,
        };
        let text = serde_json::to_string(&dropped).unwrap();
        assert_eq!(
            text,
            r#"{"type":"activity_dropped","removed":3,"up_to_id":8}"#
        );
        assert_eq!(
            serde_json::to_string(&Message::ActivityDrop { age_ms: 9 }).unwrap(),
            r#"{"type":"activity_drop","age_ms":9}"#
        );
        // An older minor-9 Node's reply has no clock: it reads as 0, which the desktop skips.
        let old: Message =
            serde_json::from_str(r#"{"type":"activity","rows":[],"more":false}"#).unwrap();
        assert_eq!(
            old,
            Message::Activity {
                rows: Vec::new(),
                more: false,
                now_ms: 0
            }
        );
        // A row from a Node that doesn't know `via_device` or `origins` still reads.
        let row: NodeActivityRow = serde_json::from_str(
            r#"{"id":1,"at_ms":2,"capability_id":"c","title":"t","server_id":"s","risk":"Read","who_kind":"chat","who_id":null,"who_name":null,"job_name":null,"approval":null,"result":"done","reason":null,"arguments":null,"fingerprint":null}"#,
        )
        .unwrap();
        assert_eq!((row.via_device, row.origins), (None, None));
    }

    #[test]
    fn spki_round_trips_and_rejects_other_keys() {
        let key = [5u8; 32];
        assert_eq!(ed25519_from_spki(&ed25519_spki(&key)), Some(key));
        let mut other = ed25519_spki(&key);
        other[8] = 0x71; // Ed448
        assert_eq!(ed25519_from_spki(&other), None);
        assert_eq!(ed25519_from_spki(&ed25519_spki(&key)[..40]), None);
    }
}
