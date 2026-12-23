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
//!   - The Node accepts any Ed25519 key in the handshake, then decides who it is:
//!     [`authorize_member`] for a paired device, or [`read_join`] for a device that's
//!     pairing with a code. A removed device is refused either way.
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

use crate::devices::{Device, DeviceKind, DeviceList};
use crate::identity::{DeviceKeys, PublicIdentity};
use crate::pairing::{CheckNumbers, LinkText, PairingLink, PairingOffer, join_proof};
use crate::{Result, SyncError, VersionMismatch, b64};
use rusqlite::Connection;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms, aws_lc_rs};
use rustls::pki_types::{
    CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime,
};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, ServerConfig,
    SignatureScheme,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::{TlsAcceptor, TlsConnector, TlsStream};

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
/// The first minor that applies a removal sent after the message: a device sends its earlier
/// removals again once the Node it talks to is at this minor or later.
pub const REMOVAL_MINOR: u16 = 8;
/// The first minor with `SetPaused`: a desktop sends it only to a Node at this minor or later.
pub const PAUSE_MINOR: u16 = 4;
/// The first minor with the add-on messages: a device sends them only to a Node at this
/// minor or later ([`request_addons`], [`send_addon_consent`]).
pub const ADDONS_MINOR: u16 = 2;
/// The first minor with `HeldAnswer`: a device sends it only to a Node at this minor or
/// later ([`send_held_answer`]).
pub const HELD_ANSWER_MINOR: u16 = 5;
/// The first minor with the Connect server messages ([`request_connect_servers`],
/// [`send_connect_server`], [`send_connect_remove`]).
pub const CONNECT_MINOR: u16 = 6;
/// The first minor with the Node's sign-in messages ([`send_connect_signin`],
/// [`send_connect_callback`]).
pub const CONNECT_SIGNIN_MINOR: u16 = 7;
/// The first minor with the activity messages ([`request_activity`],
/// [`send_activity_drop`]).
pub const ACTIVITY_MINOR: u16 = 9;
/// The first minor with the pairing messages ([`send_pair_start`], [`request_pair_progress`],
/// [`send_pair_answer`], [`send_pair_cancel`]).
pub const PAIR_MINOR: u16 = 11;
/// Most rows one `Activity` page carries, and the most bytes of them (a frame is
/// [`MAX_FRAME`] until sync is allowed).
pub const ACTIVITY_PAGE_ROWS: usize = 25;
pub const ACTIVITY_PAGE_BYTES: usize = 48 * 1024;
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

fn ed25519_from_spki(der: &[u8]) -> Option<[u8; 32]> {
    der.strip_prefix(&ED25519_SPKI_PREFIX)?.try_into().ok()
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

fn tls_error(e: rustls::Error) -> SyncError {
    SyncError::Tls(e.to_string())
}

fn certified_key(keys: &DeviceKeys, provider: &CryptoProvider) -> Result<Arc<CertifiedKey>> {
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

fn verify_ed25519(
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
struct PinnedServer {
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

/// Node side: requires a client key, accepts any well-formed Ed25519 key, and leaves the
/// decision (member, pairing, refused) to [`authorize_member`] and [`read_join`].
#[derive(Debug)]
struct AnyEd25519Client {
    algs: WebPkiSupportedAlgorithms,
}

impl ClientCertVerifier for AnyEd25519Client {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        if intermediates.is_empty() && ed25519_from_spki(end_entity.as_ref()).is_some() {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::BadEncoding,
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

fn client_config(
    keys: &DeviceKeys,
    pinned: &[u8; 32],
) -> Result<(ClientConfig, Arc<PinnedServer>)> {
    client_config_offering(keys, pinned, &[PROTOCOL, PROTOCOL_LEGACY])
}

fn client_config_offering(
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

fn server_config(keys: &DeviceKeys) -> Result<ServerConfig> {
    let provider = provider();
    let verifier = Arc::new(AnyEd25519Client {
        algs: provider.signature_verification_algorithms,
    });
    let key = certified_key(keys, &provider)?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(tls_error)?
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(Arc::new(
            rustls::server::AlwaysResolvesServerRawPublicKeys::new(key),
        ));
    config.alpn_protocols = vec![
        PROTOCOL.as_bytes().to_vec(),
        PROTOCOL_LEGACY.as_bytes().to_vec(),
    ];
    config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok(config)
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
    /// [`UNAVAILABLE`]); `detail` is one plain sentence, absent for `unavailable`.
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
}

/// The refusal code for a pairing another one is open for.
pub const PAIR_BUSY: &str = "busy";
/// The refusal code for a pairing the licence doesn't allow.
pub const PAIR_LICENCE: &str = "licence";
/// The refusal code for a pairing a device of this kind may not open.
pub const PAIR_KIND: &str = "kind";

/// The refusal code for a consent the Node couldn't check now; the same request may work
/// later. The cause stays in the Node's log.
pub const UNAVAILABLE: &str = "unavailable";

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

/// What the Node answered a consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsentAnswer {
    /// Applied: the add-on as now in force.
    Applied(Box<NodeAddon>),
    /// Refused, nothing changed: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

impl ConsentAnswer {
    /// Whether the same consent may work if sent again later (the Node was unavailable).
    pub fn retryable(&self) -> bool {
        matches!(self, Self::Refused { reason, .. } if reason == UNAVAILABLE)
    }
}

fn addons_supported<S>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor < ADDONS_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    Ok(())
}

/// The Node's answer to an add-ons request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAddonList {
    pub node: String,
    pub protocol_minor: u16,
    pub addons: Vec<NodeAddon>,
    /// Whether background jobs are paused (a Node below minor 4 reports `false`), and the
    /// device (hex id) and time (Unix ms) of the pause message that set it, if any.
    pub jobs_paused: bool,
    pub paused_by: Option<String>,
    pub paused_at: Option<i64>,
}

/// A device asks the Node on `channel` for its add-ons: its name, its protocol minor and
/// the list. A Node below [`ADDONS_MINOR`] is never asked: [`SyncError::NodeTooOld`].
pub async fn request_addons<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<(String, u16, Vec<NodeAddon>)> {
    let l = request_addon_list(channel).await?;
    Ok((l.node, l.protocol_minor, l.addons))
}

/// [`request_addons`], with the pause state too.
pub async fn request_addon_list<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<NodeAddonList> {
    addons_supported(channel)?;
    channel.send(&Message::AddonsRequest).await?;
    match channel.recv().await? {
        Message::Addons {
            node,
            protocol_minor,
            addons,
            jobs_paused,
            paused_by,
            paused_at,
        } => Ok(NodeAddonList {
            node,
            protocol_minor,
            addons,
            jobs_paused,
            paused_by,
            paused_at,
        }),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's add-ons")),
    }
}

/// A desktop sends a signed consent to the Node on `channel` and returns its answer. Sent
/// once: nothing is queued or sent again. A Node below [`ADDONS_MINOR`] is never sent it.
pub async fn send_addon_consent<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<ConsentAnswer> {
    addons_supported(channel)?;
    channel
        .send(&Message::AddonConsent {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::AddonConsentApplied { addon } => Ok(ConsentAnswer::Applied(addon)),
        Message::AddonConsentRefused { reason, detail } => {
            Ok(ConsentAnswer::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a consent",
        )),
    }
}

/// What the Node answered a held call's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldAnswerOutcome {
    /// Applied: the call's new state, `approved` or `denied`.
    Applied(String),
    /// Refused, nothing changed: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

/// A desktop sends a signed answer to a held call to the Node on `channel` and returns its
/// answer. Sent once: nothing is queued or sent again. A Node below [`HELD_ANSWER_MINOR`] is
/// never sent it.
pub async fn send_held_answer<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<HeldAnswerOutcome> {
    if channel.peer_minor < HELD_ANSWER_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    channel
        .send(&Message::HeldAnswer {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::HeldAnswered { state } => Ok(HeldAnswerOutcome::Applied(state)),
        Message::HeldAnswerRefused { reason, detail } => {
            Ok(HeldAnswerOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a held call's answer",
        )),
    }
}

/// The state a pause message left in force, as the Node answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseApplied {
    pub paused: bool,
    pub signer_name: Option<String>,
    pub at: i64,
}

/// A desktop sends a signed pause or resume to the Node on `channel`. Sent once, never
/// queued. A Node below [`PAUSE_MINOR`] is never sent it: [`SyncError::NodeTooOld`].
/// `Ok(Ok(applied))` is the state now in force and who set it; `Ok(Err((reason, detail)))` a refusal.
pub async fn send_set_paused<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<std::result::Result<PauseApplied, (String, Option<String>)>> {
    if channel.peer_minor < PAUSE_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    channel
        .send(&Message::SetPaused {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::SetPausedApplied {
            paused,
            signer_name,
            at,
        } => Ok(Ok(PauseApplied {
            paused,
            signer_name,
            at,
        })),
        Message::SetPausedRefused { reason, detail } => Ok(Err((reason, detail))),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's answer to a pause")),
    }
}

/// What a peer at minor 2 or later answers a message it can't read, naming its own version;
/// the channel stays open.
pub fn unreadable_refusal() -> Message {
    Message::Refused {
        reason: format!(
            "this device speaks protocol {PROTOCOL_MAJOR}.{PROTOCOL_MINOR} and can't read that \
             message; update it to use it"
        ),
    }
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

/// What the Node answered a Connect server message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectOutcome {
    /// Applied: the server, and its new revision (none after a removal).
    Applied {
        server: String,
        revision: Option<String>,
        warning: Option<String>,
    },
    /// Refused, nothing changed: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

fn connect_supported<S>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor < CONNECT_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    Ok(())
}

/// What the Node answered a sign-in start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SigninStartOutcome {
    Started {
        signin_id: String,
        url_message: Vec<u8>,
        url_signature: Vec<u8>,
    },
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

fn signin_supported<S>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor < CONNECT_SIGNIN_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    Ok(())
}

/// A desktop sends a signed `dn-connect-signin v1`: the Node starts its own sign-in. A Node
/// below [`CONNECT_SIGNIN_MINOR`] is never asked.
pub async fn send_connect_signin<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<SigninStartOutcome> {
    signin_supported(channel)?;
    channel
        .send(&Message::ConnectSigninStart {
            message: b64::encode(message),
            signature: b64::encode(signature),
        })
        .await?;
    match channel.recv().await? {
        Message::ConnectSigninStarted {
            signin_id,
            url_message,
            url_signature,
        } => Ok(SigninStartOutcome::Started {
            signin_id,
            url_message: b64::decode(&url_message)
                .ok_or(SyncError::Protocol("the sign-in address isn't base64url"))?,
            url_signature: b64::decode(&url_signature)
                .ok_or(SyncError::Protocol("the sign-in address isn't base64url"))?,
        }),
        Message::ConnectRefused { reason, detail } => {
            Ok(SigninStartOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a sign-in start",
        )),
    }
}

/// A desktop sends the signed callback and the callback address sealed to the Node.
pub async fn send_connect_callback<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
    enc: &[u8],
    ciphertext: &[u8],
) -> Result<ConnectOutcome> {
    signin_supported(channel)?;
    channel
        .send(&Message::ConnectCallback {
            message: b64::encode(message),
            signature: b64::encode(signature),
            enc: b64::encode(enc),
            ciphertext: b64::encode(ciphertext),
        })
        .await?;
    match channel.recv().await? {
        Message::ConnectApplied {
            server,
            revision,
            warning,
        } => Ok(ConnectOutcome::Applied {
            server,
            revision,
            warning,
        }),
        Message::ConnectRefused { reason, detail } => {
            Ok(ConnectOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a callback",
        )),
    }
}

/// A device asks the Node on `channel` for its Connect servers. A Node below
/// [`CONNECT_MINOR`] is never asked: [`SyncError::NodeTooOld`].
pub async fn request_connect_servers<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<Vec<NodeConnectServer>> {
    connect_supported(channel)?;
    channel.send(&Message::ConnectServersRequest).await?;
    match channel.recv().await? {
        Message::ConnectServers { servers } => Ok(servers),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's Connect servers")),
    }
}

fn activity_supported<S>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor < ACTIVITY_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    Ok(())
}

/// A device asks the Node on `channel` for activity rows with an id above `after`. A Node
/// below [`ACTIVITY_MINOR`] is never asked: [`SyncError::NodeTooOld`]. The rows, whether more
/// remain, and the Node's clock (0: not sent).
pub async fn request_activity<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    after: i64,
    limit: u32,
) -> Result<(Vec<NodeActivityRow>, bool, i64)> {
    activity_supported(channel)?;
    channel
        .send(&Message::ActivityRequest { after, limit })
        .await?;
    match channel.recv().await? {
        Message::Activity { rows, more, now_ms } => Ok((rows, more, now_ms)),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected the Node's activity rows")),
    }
}

/// A device asks the Node to delete its activity rows up to a Delete made `age_ms` ago. How
/// many it deleted, and the highest row id among them.
pub async fn send_activity_drop<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    age_ms: i64,
) -> Result<(u64, i64)> {
    activity_supported(channel)?;
    channel.send(&Message::ActivityDrop { age_ms }).await?;
    match channel.recv().await? {
        Message::ActivityDropped { removed, up_to_id } => Ok((removed, up_to_id)),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to an activity drop",
        )),
    }
}

/// What the Node answered a pairing start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairStartOutcome {
    Offer {
        link: LinkText,
        expires_at: u64,
    },
    /// Refused, nothing opened: the code, and the sentence (none for [`UNAVAILABLE`]).
    Refused {
        reason: String,
        detail: Option<String>,
    },
}

fn pair_supported<S>(channel: &Channel<S>) -> Result<()> {
    if channel.peer_minor < PAIR_MINOR {
        return Err(SyncError::NodeTooOld {
            major: PROTOCOL_MAJOR,
            minor: channel.peer_minor,
        });
    }
    Ok(())
}

/// A desktop asks the Node to open a pairing. A Node below [`PAIR_MINOR`] is never asked.
pub async fn send_pair_start<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    address: Option<String>,
    relay: Option<String>,
) -> Result<PairStartOutcome> {
    pair_supported(channel)?;
    channel.send(&Message::PairStart { address, relay }).await?;
    match channel.recv().await? {
        Message::PairOffer { link, expires_at } => Ok(PairStartOutcome::Offer { link, expires_at }),
        Message::PairRefused { reason, detail } => Ok(PairStartOutcome::Refused { reason, detail }),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a pairing start",
        )),
    }
}

async fn pair_progress_answer<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<PairProgress> {
    match channel.recv().await? {
        Message::PairProgress(p) => Ok(p),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol("expected where the pairing stands")),
    }
}

/// The desktop that opened the pairing asks where it stands.
pub async fn request_pair_progress<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<PairProgress> {
    pair_supported(channel)?;
    channel.send(&Message::PairStatus).await?;
    pair_progress_answer(channel).await
}

/// The desktop that opened the pairing answers the check numbers it was shown: `attempt` and
/// `numbers` are the ones the Node reported in [`PairProgress::Joining`]. An answer for any
/// other attempt or numbers is ignored by the Node, which returns where the pairing stands.
pub async fn send_pair_answer<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    accepted: bool,
    attempt: &str,
    numbers: &str,
) -> Result<PairProgress> {
    pair_supported(channel)?;
    channel
        .send(&Message::PairAnswer {
            accepted,
            attempt: attempt.to_owned(),
            numbers: numbers.to_owned(),
        })
        .await?;
    pair_progress_answer(channel).await
}

/// The desktop that opened the pairing closes it.
pub async fn send_pair_cancel<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<()> {
    pair_supported(channel)?;
    channel.send(&Message::PairCancel).await?;
    match channel.recv().await? {
        Message::Done => Ok(()),
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a pairing cancel",
        )),
    }
}

async fn send_connect<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    request: Message,
) -> Result<ConnectOutcome> {
    connect_supported(channel)?;
    channel.send(&request).await?;
    match channel.recv().await? {
        Message::ConnectApplied {
            server,
            revision,
            warning,
        } => Ok(ConnectOutcome::Applied {
            server,
            revision,
            warning,
        }),
        Message::ConnectRefused { reason, detail } => {
            Ok(ConnectOutcome::Refused { reason, detail })
        }
        Message::Refused { reason } => Err(SyncError::Refused(reason)),
        _ => Err(SyncError::Protocol(
            "expected the Node's answer to a Connect message",
        )),
    }
}

/// A desktop sends a signed `dn-connect-server v1` to the Node on `channel`. Sent once:
/// nothing is queued or sent again.
pub async fn send_connect_server<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<ConnectOutcome> {
    send_connect(
        channel,
        Message::ConnectServer {
            message: b64::encode(message),
            signature: b64::encode(signature),
        },
    )
    .await
}

/// A desktop sends a signed `dn-connect-remove v1`, in the same way.
pub async fn send_connect_remove<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    message: &[u8],
    signature: &[u8],
) -> Result<ConnectOutcome> {
    send_connect(
        channel,
        Message::ConnectRemove {
            message: b64::encode(message),
            signature: b64::encode(signature),
        },
    )
    .await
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
    /// covers ([`crate::held_answer::call_sha256`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<String>,
    /// Unix seconds, as the Node's job clock keeps them.
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

impl HeldItem {
    /// What a desktop signs to answer this call: the hash of the call exactly as it was
    /// received, its `arguments` string untouched (not parsed and written again), so it is
    /// the hash the Node computes from its own row ([`crate::held_answer::call_sha256`]).
    pub fn call_sha256(&self) -> [u8; 32] {
        crate::held_answer::call_sha256(&self.id, &self.tool, &self.arguments, &self.origins)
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
    fn open(tls: TlsStream<S>) -> Result<Self> {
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

    /// The channel binding (TLS exporter), the same on both sides of one connection.
    pub fn binding(&self) -> &[u8; 32] {
        &self.binding
    }

    /// Allows sync-sized frames ([`MAX_SYNC_FRAME`]). Call it only once the other side is
    /// a checked member (the Node after [`authorize_member`], a device after [`connect`]).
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
    /// answer [`unreadable_refusal`] and go on.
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

    fn hello(&self) -> Message {
        Message::Hello {
            protocol: self.protocol.to_owned(),
            major: PROTOCOL_MAJOR,
            minor: PROTOCOL_MINOR,
        }
    }

    fn check_hello(&mut self, message: Message) -> Result<()> {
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

/// Accepts a device's connection on the Node, and exchanges versions. The device is not
/// trusted yet: call [`authorize_member`], or [`read_join`] while pairing.
pub async fn accept<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    keys: &DeviceKeys,
) -> Result<Channel<S>> {
    let config = server_config(keys)?;
    let tls = TlsAcceptor::from(Arc::new(config))
        .accept(io)
        .await
        .map_err(|e| SyncError::Tls(e.to_string()))?;
    let mut channel = Channel::open(TlsStream::Server(tls))?;
    let hello = channel.recv().await?;
    // Always answer with our version first, so the other side can say which to update.
    let ours = channel.hello();
    channel.send(&ours).await?;
    channel.check_hello(hello)?;
    Ok(channel)
}

/// The paired device on the other end, or an error if it isn't a current member.
pub fn authorize_member<S>(conn: &Connection, channel: &Channel<S>) -> Result<Device> {
    let device =
        DeviceList::by_signing_key(conn, &channel.peer)?.ok_or(SyncError::UnknownDevice)?;
    if !device.is_member() {
        return Err(SyncError::Removed);
    }
    Ok(device)
}

/// A pairing device's request, checked against the offer. The person confirms the
/// [`numbers`](Self::numbers) before [`finish_join`] adds the device.
#[derive(Debug)]
pub struct JoinRequest {
    pub identity: PublicIdentity,
    pub name: String,
    pub kind: DeviceKind,
    pub numbers: CheckNumbers,
}

fn parse_kind(kind: &str) -> Option<DeviceKind> {
    Some(match kind {
        "desktop" => DeviceKind::Desktop,
        "phone" => DeviceKind::Phone,
        _ => return None,
    })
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

fn lock_db(db: &Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|p| p.into_inner())
}

/// On the Node: reads a pairing request and checks it against the offer. A wrong or late
/// proof, or a device that was removed, gets a refusal and an error. The database is
/// locked only for the device-list lookup, never across a network wait.
pub async fn read_join<S: AsyncRead + AsyncWrite + Unpin>(
    db: &Mutex<Connection>,
    channel: &mut Channel<S>,
    offer: &mut PairingOffer,
    now: impl Fn() -> u64,
) -> Result<JoinRequest> {
    let result = check_join(db, channel, offer, now).await;
    if result.is_err() {
        // Best effort: the error itself is what's reported.
        let _ = channel.send(&Message::JoinAnswer { accepted: false }).await;
    }
    result
}

async fn check_join<S: AsyncRead + AsyncWrite + Unpin>(
    db: &Mutex<Connection>,
    channel: &mut Channel<S>,
    offer: &mut PairingOffer,
    now: impl Fn() -> u64,
) -> Result<JoinRequest> {
    let Message::Join {
        x25519,
        name,
        kind,
        proof,
    } = channel.recv().await?
    else {
        return Err(SyncError::Protocol("expected a pairing request"));
    };
    crate::versions::admit(&lock_db(db), channel.peer_minor)?;
    let existing = DeviceList::by_signing_key(&lock_db(db), &channel.peer)?;
    if let Some(existing) = existing {
        return Err(if existing.is_member() {
            SyncError::AlreadyPaired
        } else {
            SyncError::Removed
        });
    }
    let x25519 = b64::decode_array::<32>(&x25519).ok_or(SyncError::Protocol("bad key"))?;
    let kind = parse_kind(&kind).ok_or(SyncError::Protocol("bad device kind"))?;
    let proof = b64::decode_array::<32>(&proof).ok_or(SyncError::Protocol("bad proof"))?;
    let identity = PublicIdentity {
        ed25519: channel.peer,
        x25519,
    };
    // The name is shown to the person before the device is added: same rules as the list.
    let name = crate::devices::clean_name(&name)?;
    // The time the request arrived, not when the Node started waiting for it.
    let numbers = offer.accept(&identity, &proof, &channel.binding, now())?;
    Ok(JoinRequest {
        identity,
        name,
        kind,
        numbers,
    })
}

/// On the Node, after the person answered: adds the device if they confirmed the numbers,
/// and tells the joining device either way.
pub async fn finish_join<S: AsyncRead + AsyncWrite + Unpin>(
    db: &Mutex<Connection>,
    channel: &mut Channel<S>,
    request: &JoinRequest,
    confirmed_by: Option<crate::DeviceId>,
    confirmed: bool,
    now_ms: i64,
) -> Result<Option<Device>> {
    if !confirmed {
        channel
            .send(&Message::JoinAnswer { accepted: false })
            .await?;
        return Ok(None);
    }
    // Added with the minor it spoke in, under one lock: until it syncs at 10 or later, it
    // keeps message versions off for the group (dn-sync.md §6.3.1).
    let added = {
        let conn = lock_db(db);
        crate::versions::admit(&conn, channel.peer_minor).and_then(|()| {
            let d = DeviceList::add(
                &conn,
                &request.identity,
                &request.name,
                request.kind,
                confirmed_by,
                now_ms,
            )?;
            crate::versions::record_minor(&conn, d.id, channel.peer_minor, now_ms.max(0) as u64)?;
            Ok(d)
        })
    };
    channel
        .send(&Message::JoinAnswer {
            accepted: added.is_ok(),
        })
        .await?;
    added.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_store::MigrationSet;
    use tokio::io::{DuplexStream, duplex};

    const NOW: u64 = 1_800_000_000;

    fn db() -> Connection {
        dn_store::open_in_memory(&[MigrationSet::new("sync", crate::migrations())]).unwrap()
    }

    fn pipe() -> (DuplexStream, DuplexStream) {
        duplex(256 * 1024)
    }

    /// The pairing link is a live one-time secret: no `{:?}` of a message or an outcome that
    /// holds it (a log line, a panic, an error) shows it, and on the wire it is the plain string.
    #[test]
    fn a_pairing_link_is_hidden_from_debug_and_plain_on_the_wire() {
        let secret = "almend://pair?v=1&a=192.168.1.20:7443&s=SECRETSECRET";
        let message = Message::PairOffer {
            link: LinkText::new(secret),
            expires_at: NOW,
        };
        let outcome = PairStartOutcome::Offer {
            link: LinkText::new(secret),
            expires_at: NOW,
        };
        for shown in [format!("{message:?}"), format!("{outcome:?}")] {
            assert!(
                !shown.contains("SECRETSECRET") && !shown.contains("almend://"),
                "{shown}"
            );
            assert!(shown.contains(&NOW.to_string()), "{shown}");
        }
        let wire = serde_json::to_string(&message).unwrap();
        assert!(wire.contains(&format!("\"link\":\"{secret}\"")), "{wire}");
        assert_eq!(serde_json::from_str::<Message>(&wire).unwrap(), message);
    }

    #[tokio::test]
    async fn a_device_pairs_over_the_channel_and_then_connects_as_a_member() {
        let db = Mutex::new(db());
        let conn_guard = || db.lock().unwrap();
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let mut offer = PairingOffer::new("nas:7443", node.public(), NOW).unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), NOW).unwrap();

        let (a, b) = pipe();
        let node_side = async {
            let mut ch = accept(b, &node).await.unwrap();
            assert!(matches!(
                authorize_member(&conn_guard(), &ch),
                Err(SyncError::UnknownDevice)
            ));
            let req = read_join(&db, &mut ch, &mut offer, || NOW + 5)
                .await
                .unwrap();
            let device = finish_join(&db, &mut ch, &req, None, true, 1)
                .await
                .unwrap()
                .unwrap();
            (req.numbers, device)
        };
        let joiner_side = async {
            let pending = join(a, &laptop, &link, "MacBook Pro", DeviceKind::Desktop)
                .await
                .unwrap();
            let numbers = pending.numbers;
            pending.answer().await.unwrap();
            numbers
        };
        let ((node_numbers, device), joiner_numbers) = tokio::join!(node_side, joiner_side);
        assert_eq!(node_numbers, joiner_numbers);
        assert_eq!(device.keys, laptop.public());
        assert_eq!(device.name, "MacBook Pro");

        // Later: an ordinary connection, pinned to the Node's key from the device list.
        let (a, b) = pipe();
        let (server, client) = tokio::join!(accept(b, &node), connect(a, &laptop, &node_key));
        let server = server.unwrap();
        let client = client.unwrap();
        assert_eq!(
            authorize_member(&conn_guard(), &server).unwrap().id,
            laptop.id()
        );
        assert_eq!(server.binding(), client.binding());
        assert_eq!(client.peer_signing_key(), &node_key);
    }

    /// ADR-0014 §4: a proxy that terminates TLS breaks pairing on purpose. It presents its
    /// own key, which isn't the Node's key from the link, so the joining device stops
    /// before sending anything, and the Node's offer is untouched.
    #[tokio::test]
    async fn a_proxy_that_terminates_tls_breaks_pairing() {
        let node = DeviceKeys::generate().unwrap();
        let proxy = DeviceKeys::generate().unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        let offer = PairingOffer::new("node.example.net:7443", node.public(), NOW).unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), NOW).unwrap();

        // The joiner reaches the proxy, which terminates TLS with its own key.
        let (a, b) = pipe();
        let proxy_side = accept(b, &proxy);
        let joiner_side = join(a, &laptop, &link, "MacBook Pro", DeviceKind::Desktop);
        let (proxy_result, joiner_result) = tokio::join!(proxy_side, joiner_side);
        assert!(matches!(joiner_result, Err(SyncError::NodeKeyMismatch)));
        assert!(proxy_result.is_err());
        assert_eq!(offer.seconds_left(NOW), crate::pairing::OFFER_TTL_SECS);
    }

    /// A proxy that does hold a valid pairing code still can't pass on a proof made on
    /// another connection: the proof is bound to the TLS channel it was made on.
    #[tokio::test]
    async fn a_proof_relayed_from_another_connection_is_refused() {
        let db = Mutex::new(db());
        let conn_guard = || db.lock().unwrap();
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let mut offer = PairingOffer::new("nas:7443", node.public(), NOW).unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), NOW).unwrap();

        let (a, b) = pipe();
        let node_side = async {
            let mut ch = accept(b, &node).await.unwrap();
            read_join(&db, &mut ch, &mut offer, || NOW).await
        };
        let relay_side = async {
            // Same keys as the laptop (as if it had them), but a proof from another channel.
            let mut ch = connect(a, &laptop, &node_key).await.unwrap();
            let stale = join_proof(&link, &laptop.public(), &[9; 32]);
            ch.send(&Message::Join {
                x25519: b64::encode(&laptop.public().x25519),
                name: "Laptop".into(),
                kind: "desktop".into(),
                proof: b64::encode(&stale),
            })
            .await
            .unwrap();
            ch.recv().await.unwrap()
        };
        let (node_result, answer) = tokio::join!(node_side, relay_side);
        assert!(matches!(node_result, Err(SyncError::WrongProof)));
        assert_eq!(answer, Message::JoinAnswer { accepted: false });
        assert!(DeviceList::members(&conn_guard()).unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_node_refuses_a_removed_device_on_connect_and_on_re_pairing() {
        let db = Mutex::new(db());
        let conn_guard = || db.lock().unwrap();
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let phone = DeviceKeys::generate().unwrap();
        DeviceList::add(
            &conn_guard(),
            &phone.public(),
            "Work phone",
            DeviceKind::Phone,
            None,
            1,
        )
        .unwrap();
        DeviceList::remove(&conn_guard(), phone.id(), 2).unwrap();

        let (a, b) = pipe();
        let (server, client) = tokio::join!(accept(b, &node), connect(a, &phone, &node_key));
        let server = server.unwrap();
        client.unwrap();
        assert!(matches!(
            authorize_member(&conn_guard(), &server),
            Err(SyncError::Removed)
        ));

        // With a fresh, valid pairing code it is still refused.
        let mut offer = PairingOffer::new("nas:7443", node.public(), NOW).unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), NOW).unwrap();
        let (a, b) = pipe();
        let node_side = async {
            let mut ch = accept(b, &node).await.unwrap();
            read_join(&db, &mut ch, &mut offer, || NOW).await
        };
        let joiner_side = async {
            join(a, &phone, &link, "Work phone", DeviceKind::Phone)
                .await
                .unwrap()
                .answer()
                .await
        };
        let (node_result, joiner_result) = tokio::join!(node_side, joiner_side);
        assert!(matches!(node_result, Err(SyncError::Removed)));
        assert!(matches!(joiner_result, Err(SyncError::Declined)));
    }

    #[tokio::test]
    async fn the_person_declining_on_the_node_adds_nothing() {
        let db = Mutex::new(db());
        let conn_guard = || db.lock().unwrap();
        let node = DeviceKeys::generate().unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        let mut offer = PairingOffer::new("nas:7443", node.public(), NOW).unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), NOW).unwrap();
        let (a, b) = pipe();
        let node_side = async {
            let mut ch = accept(b, &node).await.unwrap();
            let req = read_join(&db, &mut ch, &mut offer, || NOW).await.unwrap();
            finish_join(&db, &mut ch, &req, None, false, 1)
                .await
                .unwrap()
        };
        let joiner_side = async {
            join(a, &laptop, &link, "Laptop", DeviceKind::Desktop)
                .await
                .unwrap()
                .answer()
                .await
        };
        let (added, answer) = tokio::join!(node_side, joiner_side);
        assert!(added.is_none());
        assert!(matches!(answer, Err(SyncError::Declined)));
        assert!(DeviceList::members(&conn_guard()).unwrap().is_empty());
    }

    #[tokio::test]
    async fn connecting_to_the_wrong_node_fails_the_handshake() {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let other = DeviceKeys::generate().unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let (server, client) = tokio::join!(accept(b, &other), connect(a, &laptop, &node_key));
        assert!(matches!(client, Err(SyncError::NodeKeyMismatch)));
        assert!(server.is_err());
    }

    /// A peer speaking another major version: both sides refuse, and each names the side
    /// to update.
    #[tokio::test]
    async fn a_peer_on_the_old_protocol_name_still_connects_and_both_sides_bind_the_same_channel() {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();

        // An old device (it offers only the old name) reaches a current Node.
        let (a, b) = pipe();
        let node_side = accept(b, &node);
        let old_device = async {
            let (config, _) =
                client_config_offering(&laptop, &node_key, &[PROTOCOL_LEGACY]).unwrap();
            let tls = TlsConnector::from(Arc::new(config))
                .connect(ServerName::try_from(PROTOCOL_LEGACY).unwrap(), a)
                .await
                .unwrap();
            let mut ch = Channel::open(TlsStream::Client(tls)).unwrap();
            assert_eq!(ch.protocol, PROTOCOL_LEGACY);
            let hello = ch.hello();
            ch.send(&hello).await.unwrap();
            let reply = ch.recv().await.unwrap();
            ch.check_hello(reply).unwrap();
            ch
        };
        let (node_ch, device_ch) = tokio::join!(node_side, old_device);
        let node_ch = node_ch.unwrap();
        assert_eq!(node_ch.protocol, PROTOCOL_LEGACY);
        assert_eq!(node_ch.binding, device_ch.binding);

        // A current device reaches an old Node (it accepts only the old name).
        let (a, b) = pipe();
        let old_node = async {
            let mut config = server_config(&node).unwrap();
            config.alpn_protocols = vec![PROTOCOL_LEGACY.as_bytes().to_vec()];
            let tls = TlsAcceptor::from(Arc::new(config)).accept(b).await.unwrap();
            let mut ch = Channel::open(TlsStream::Server(tls)).unwrap();
            assert_eq!(ch.protocol, PROTOCOL_LEGACY);
            let hello = ch.recv().await.unwrap();
            let ours = ch.hello();
            ch.send(&ours).await.unwrap();
            ch.check_hello(hello).unwrap();
            ch
        };
        let (device_ch, node_ch) = tokio::join!(connect(a, &laptop, &node_key), old_node);
        let device_ch = device_ch.unwrap();
        assert_eq!(device_ch.protocol, PROTOCOL_LEGACY);
        assert_eq!(device_ch.binding, node_ch.binding);

        // Two current peers use the new name.
        let (a, b) = pipe();
        let (device_ch, node_ch) = tokio::join!(connect(a, &laptop, &node_key), accept(b, &node));
        assert_eq!(device_ch.unwrap().protocol, PROTOCOL);
        assert_eq!(node_ch.unwrap().protocol, PROTOCOL);
    }

    /// A device that negotiates `alpn` and then says `hello_name` in its hello; what the Node does.
    async fn node_result_for(alpn: &[&str], hello_name: &str) -> Result<()> {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let device = async {
            let (config, _) = client_config_offering(&laptop, &node_key, alpn).unwrap();
            let tls = TlsConnector::from(Arc::new(config))
                .connect(ServerName::try_from(PROTOCOL).unwrap(), a)
                .await
                .ok()?;
            let mut ch = Channel::open(TlsStream::Client(tls)).ok()?;
            ch.send(&Message::Hello {
                protocol: hello_name.into(),
                major: PROTOCOL_MAJOR,
                minor: PROTOCOL_MINOR,
            })
            .await
            .ok()?;
            let _ = ch.recv().await;
            Some(())
        };
        let (result, _) = tokio::join!(accept(b, &node), device);
        result.map(|_| ())
    }

    #[tokio::test]
    async fn a_hello_that_names_a_different_protocol_than_the_one_agreed_is_refused() {
        // ALPN new, hello legacy.
        let r = node_result_for(&[PROTOCOL], PROTOCOL_LEGACY).await;
        assert!(
            matches!(r, Err(SyncError::Protocol("not an Almend Node connection"))),
            "{r:?}"
        );
        // ALPN legacy, hello new.
        let r = node_result_for(&[PROTOCOL_LEGACY], PROTOCOL).await;
        assert!(
            matches!(r, Err(SyncError::Protocol("not an Almend Node connection"))),
            "{r:?}"
        );
        // Matching names are fine, either way.
        node_result_for(&[PROTOCOL], PROTOCOL).await.unwrap();
        node_result_for(&[PROTOCOL_LEGACY], PROTOCOL_LEGACY)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn an_unknown_or_missing_protocol_name_is_refused() {
        let r = node_result_for(&["something-else"], PROTOCOL).await;
        assert!(r.is_err(), "an unknown ALPN was accepted");
        let r = node_result_for(&[], PROTOCOL).await;
        assert!(
            matches!(r, Err(SyncError::Protocol("not an Almend Node connection"))),
            "{r:?}"
        );
    }

    #[tokio::test]
    async fn a_different_major_version_refuses_to_sync_and_names_the_side_to_update() {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let node_side = accept(b, &node);
        let newer_client = async {
            let (config, _) = client_config(&laptop, &node_key).unwrap();
            let tls = TlsConnector::from(Arc::new(config))
                .connect(ServerName::try_from(PROTOCOL).unwrap(), a)
                .await
                .unwrap();
            let mut ch = Channel::open(TlsStream::Client(tls)).unwrap();
            ch.send(&Message::Hello {
                protocol: PROTOCOL.into(),
                major: PROTOCOL_MAJOR + 1,
                minor: 0,
            })
            .await
            .unwrap();
            let reply = ch.recv().await.unwrap();
            // The newer side sees the older version.
            assert_eq!(
                reply,
                Message::Hello {
                    protocol: PROTOCOL.into(),
                    major: PROTOCOL_MAJOR,
                    minor: PROTOCOL_MINOR
                }
            );
        };
        let (node_result, ()) = tokio::join!(node_side, newer_client);
        let Err(SyncError::VersionMismatch(m)) = node_result else {
            panic!("expected a version mismatch");
        };
        assert_eq!(m.theirs, PROTOCOL_MAJOR + 1);
        assert!(m.to_string().ends_with("Update this app to sync"));
        let older = VersionMismatch { ours: 2, theirs: 1 };
        assert!(
            older
                .to_string()
                .ends_with("Update the other device to sync")
        );
    }

    #[tokio::test]
    async fn oversized_and_garbled_frames_are_refused() {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let (server, client) = tokio::join!(accept(b, &node), connect(a, &laptop, &node_key));
        let mut server = server.unwrap();
        let mut client = client.unwrap();
        client
            .tls
            .write_all(&((MAX_FRAME as u32) + 1).to_be_bytes())
            .await
            .unwrap();
        client.tls.flush().await.unwrap();
        assert!(matches!(
            server.recv().await,
            Err(SyncError::Protocol("frame too large"))
        ));
        let (a, b) = pipe();
        let (server, client) = tokio::join!(accept(b, &node), connect(a, &laptop, &node_key));
        let mut server = server.unwrap();
        let mut client = client.unwrap();
        client.tls.write_all(&3u32.to_be_bytes()).await.unwrap();
        client.tls.write_all(b"{{{").await.unwrap();
        client.tls.flush().await.unwrap();
        assert!(matches!(
            server.recv().await,
            Err(SyncError::Protocol("unreadable message"))
        ));
    }

    /// A Node at minor 1 can't read the add-on messages (it would close the channel), so a
    /// device never sends them to it: it stops before sending, saying to update the Node.
    #[tokio::test]
    async fn a_minor_1_node_is_never_sent_the_add_on_messages() {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let old_node = async {
            let tls = TlsAcceptor::from(Arc::new(server_config(&node).unwrap()))
                .accept(b)
                .await
                .unwrap();
            let mut ch = Channel::open(TlsStream::Server(tls)).unwrap();
            ch.recv().await.unwrap();
            ch.send(&Message::Hello {
                protocol: PROTOCOL.into(),
                major: PROTOCOL_MAJOR,
                minor: 1,
            })
            .await
            .unwrap();
            // What the device sends next, if anything: it closes without a message.
            ch.recv().await
        };
        let device = async {
            let mut ch = connect(a, &laptop, &node_key).await.unwrap();
            assert_eq!(ch.peer_minor(), 1);
            let listed = request_addons(&mut ch).await.unwrap_err();
            let consent = send_addon_consent(&mut ch, b"m", &[0; 64])
                .await
                .unwrap_err();
            ch.close().await.unwrap();
            (listed, consent)
        };
        let (next, (listed, consent)) = tokio::join!(old_node, device);
        for e in [listed, consent] {
            assert!(
                matches!(e, SyncError::NodeTooOld { major: 1, minor: 1 }),
                "{e}"
            );
            assert_eq!(
                e.to_string(),
                "the Node runs an older version (protocol 1.1). Update it to manage its add-ons"
            );
        }
        assert!(next.is_err(), "nothing was sent: {next:?}");
    }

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

    /// A Node below minor 9 is never asked for activity (nothing is sent).
    #[tokio::test]
    async fn a_node_without_the_activity_messages_is_not_asked() {
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let old_node = async {
            let tls = TlsAcceptor::from(Arc::new(server_config(&node).unwrap()))
                .accept(b)
                .await
                .unwrap();
            let mut ch = Channel::open(TlsStream::Server(tls)).unwrap();
            ch.recv().await.unwrap();
            ch.send(&Message::Hello {
                protocol: PROTOCOL.into(),
                major: PROTOCOL_MAJOR,
                minor: ACTIVITY_MINOR - 1,
            })
            .await
            .unwrap();
            ch.recv().await
        };
        let device = async {
            let mut ch = connect(a, &laptop, &node_key).await.unwrap();
            let asked = request_activity(&mut ch, 0, 10).await.unwrap_err();
            let dropped = send_activity_drop(&mut ch, 1).await.unwrap_err();
            ch.close().await.unwrap();
            (asked, dropped)
        };
        let (next, (asked, dropped)) = tokio::join!(old_node, device);
        for e in [asked, dropped] {
            assert!(matches!(e, SyncError::NodeTooOld { .. }), "{e}");
        }
        assert!(next.is_err(), "nothing was sent: {next:?}");
    }

    /// A Node at minor 10 (message versions, no pairing messages) is never asked to open a
    /// pairing: minor 11 includes everything at 10, and 10 is turned away with nothing sent.
    #[tokio::test]
    async fn a_node_without_the_pairing_messages_is_not_asked() {
        const { assert!(PAIR_MINOR > 10 && PROTOCOL_MINOR >= PAIR_MINOR) };
        let node = DeviceKeys::generate().unwrap();
        let node_key = node.public().ed25519;
        let laptop = DeviceKeys::generate().unwrap();
        let (a, b) = pipe();
        let old_node = async {
            let tls = TlsAcceptor::from(Arc::new(server_config(&node).unwrap()))
                .accept(b)
                .await
                .unwrap();
            let mut ch = Channel::open(TlsStream::Server(tls)).unwrap();
            ch.recv().await.unwrap();
            ch.send(&Message::Hello {
                protocol: PROTOCOL.into(),
                major: PROTOCOL_MAJOR,
                minor: PAIR_MINOR - 1,
            })
            .await
            .unwrap();
            ch.recv().await
        };
        let device = async {
            let mut ch = connect(a, &laptop, &node_key).await.unwrap();
            let started = send_pair_start(&mut ch, Some("192.168.1.20:7443".into()), None)
                .await
                .unwrap_err();
            let looked = request_pair_progress(&mut ch).await.unwrap_err();
            let answered = send_pair_answer(&mut ch, true, "a", "1 2 3")
                .await
                .unwrap_err();
            let cancelled = send_pair_cancel(&mut ch).await.unwrap_err();
            ch.close().await.unwrap();
            [started, looked, answered, cancelled]
        };
        let (next, errors) = tokio::join!(old_node, device);
        for e in errors {
            assert!(matches!(e, SyncError::NodeTooOld { .. }), "{e}");
        }
        assert!(next.is_err(), "nothing was sent: {next:?}");
    }

    #[test]
    fn the_add_on_messages_keep_their_wire_shape() {
        let refused = Message::AddonConsentRefused {
            reason: UNAVAILABLE.into(),
            detail: None,
        };
        let text = serde_json::to_string(&refused).unwrap();
        assert_eq!(
            text,
            r#"{"type":"addon_consent_refused","reason":"unavailable"}"#
        );
        assert_eq!(serde_json::from_str::<Message>(&text).unwrap(), refused);
        assert!(
            ConsentAnswer::Refused {
                reason: UNAVAILABLE.into(),
                detail: None
            }
            .retryable()
        );
        assert!(
            !ConsentAnswer::Refused {
                reason: "clock".into(),
                detail: Some("x".into())
            }
            .retryable()
        );
        assert_eq!(
            serde_json::to_string(&Message::AddonConsent {
                message: "bQ".into(),
                signature: "cw".into()
            })
            .unwrap(),
            r#"{"type":"addon_consent","message":"bQ","signature":"cw"}"#
        );
        assert_eq!(
            serde_json::to_string(&Message::AddonsRequest).unwrap(),
            r#"{"type":"addons_request"}"#
        );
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
