// SPDX-License-Identifier: Elastic-2.0
//! The Node's side of pairing and of the channel (ADR-0014 §4, `docs/design/dn-sync.md`):
//! the offer a Node (or an inviting device) keeps while it waits, the TLS acceptor that
//! answers devices, checking a member or a pairing request, and adding the device once the
//! person confirms the numbers. The joining device's side, the link format and the channel
//! itself are in `dn_sync::pairing` and `dn_sync::transport`.

use ::aws_lc_rs::{hmac, rand};
use dn_sync::devices::{Device, DeviceKind, DeviceList};
use dn_sync::identity::{DeviceKeys, PublicIdentity};
use dn_sync::pairing::{
    CheckNumbers, PairingLink, RelayRoute, proof_input, valid_address, valid_relay_url,
};
use dn_sync::transport::{
    Channel, Message, PROTOCOL, PROTOCOL_LEGACY, certified_key, ed25519_from_spki, provider,
    tls_error, verify_ed25519,
};
use dn_sync::{Result, SyncError, b64};
use rusqlite::Connection;
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};
use std::fmt;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::{TlsAcceptor, TlsStream};
use zeroize::Zeroizing;

/// How long a pairing code works, in seconds (ADR-0014 §2: 10 minutes).
pub const OFFER_TTL_SECS: u64 = 600;

/// Wrong proofs an offer takes before it closes.
pub const MAX_WRONG_PROOFS: u32 = 5;

/// The offer as the Node (or inviting device) keeps it while it waits.
pub struct PairingOffer {
    link: PairingLink,
    wrong_proofs: u32,
    closed: bool,
}

impl fmt::Debug for PairingOffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingOffer")
            .field("link", &self.link)
            .field("wrong_proofs", &self.wrong_proofs)
            .field("closed", &self.closed)
            .finish()
    }
}

impl PairingOffer {
    /// A new offer with a fresh random secret, valid for [`OFFER_TTL_SECS`] from `now`.
    pub fn new(address: &str, node: PublicIdentity, now: u64) -> Result<Self> {
        Self::with_route(Some(address), None, node, now)
    }

    /// An offer whose link also (or only) carries a Relay route (`relay_pair`).
    pub fn with_route(
        address: Option<&str>,
        relay: Option<RelayRoute>,
        node: PublicIdentity,
        now: u64,
    ) -> Result<Self> {
        if let Some(address) = address
            && !valid_address(address)
        {
            return Err(SyncError::BadLink("the address isn't host:port"));
        }
        match &relay {
            None if address.is_none() => {
                return Err(SyncError::BadLink("the address is missing"));
            }
            Some(route) if !valid_relay_url(&route.url) => {
                return Err(SyncError::BadLink("the Relay isn't an https address"));
            }
            _ => {}
        }
        let mut secret = Zeroizing::new([0u8; 16]);
        rand::fill(secret.as_mut()).map_err(|_| SyncError::Crypto("random"))?;
        Ok(Self {
            link: PairingLink::from_parts(
                address.map(str::to_owned),
                relay,
                node,
                secret,
                now + OFFER_TTL_SECS,
            ),
            wrong_proofs: 0,
            closed: false,
        })
    }

    pub fn link(&self) -> &PairingLink {
        &self.link
    }

    /// Seconds left at `now`, 0 once closed or expired.
    pub fn seconds_left(&self, now: u64) -> u64 {
        if self.closed {
            0
        } else {
            self.link.expires_at.saturating_sub(now)
        }
    }

    /// Closes the offer: the code no longer works.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Checks a joining device's proof. On success the secret is used up and both sides
    /// can show the check numbers. Wrong proofs count; after [`MAX_WRONG_PROOFS`] the
    /// offer closes, so a code can't be guessed at.
    pub fn accept(
        &mut self,
        joiner: &PublicIdentity,
        proof: &[u8],
        channel: &[u8; 32],
        now: u64,
    ) -> Result<CheckNumbers> {
        if self.closed || now >= self.link.expires_at {
            self.closed = true;
            return Err(SyncError::OfferClosed);
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, self.link.secret());
        if hmac::verify(&key, &proof_input(&self.link.node, joiner, channel), proof).is_err() {
            self.wrong_proofs += 1;
            if self.wrong_proofs >= MAX_WRONG_PROOFS {
                self.closed = true;
            }
            return Err(SyncError::WrongProof);
        }
        self.closed = true;
        Ok(CheckNumbers::new(&self.link.node, joiner))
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
pub fn authorize_member<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &Connection,
    channel: &Channel<S>,
) -> Result<Device> {
    let device = DeviceList::by_signing_key(conn, channel.peer_signing_key())?
        .ok_or(SyncError::UnknownDevice)?;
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
    crate::versions::admit(&lock_db(db), channel.peer_minor())?;
    let existing = DeviceList::by_signing_key(&lock_db(db), channel.peer_signing_key())?;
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
        ed25519: *channel.peer_signing_key(),
        x25519,
    };
    // The name is shown to the person before the device is added: same rules as the list.
    let name = dn_sync::devices::clean_name(&name)?;
    // The time the request arrived, not when the Node started waiting for it.
    let numbers = offer.accept(&identity, &proof, channel.binding(), now())?;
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
    confirmed_by: Option<dn_sync::DeviceId>,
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
        crate::versions::admit(&conn, channel.peer_minor()).and_then(|()| {
            let d = DeviceList::add(
                &conn,
                &request.identity,
                &request.name,
                request.kind,
                confirmed_by,
                now_ms,
            )?;
            crate::versions::record_minor(&conn, d.id, channel.peer_minor(), now_ms.max(0) as u64)?;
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

/// A Node that answers the handshake with another minor version, for tests of what a device
/// doesn't send to an older Node.
#[cfg(test)]
pub(crate) async fn accept_speaking<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    keys: &DeviceKeys,
    minor: u16,
) -> Result<Channel<S>> {
    let tls = TlsAcceptor::from(Arc::new(server_config(keys)?))
        .accept(io)
        .await
        .map_err(|e| SyncError::Tls(e.to_string()))?;
    let mut channel = Channel::open(TlsStream::Server(tls))?;
    channel.recv().await?;
    channel
        .send(&Message::Hello {
            protocol: PROTOCOL.into(),
            major: dn_sync::transport::PROTOCOL_MAJOR,
            minor,
        })
        .await?;
    Ok(channel)
}

#[cfg(test)]
mod tests;
