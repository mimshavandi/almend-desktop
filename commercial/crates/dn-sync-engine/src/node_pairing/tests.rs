// SPDX-License-Identifier: Elastic-2.0
use super::*;
use dn_store::MigrationSet;
use dn_sync::VersionMismatch;
use dn_sync::pairing::{MailboxId, join_proof};
use dn_sync::transport::{
    MAX_FRAME, PROTOCOL_MAJOR, PROTOCOL_MINOR, client_config, client_config_offering, connect, join,
};
use rustls::pki_types::ServerName;
use tokio::io::{DuplexStream, duplex};
use tokio_rustls::TlsConnector;

const NOW: u64 = 1_800_000_000;
const CH: [u8; 32] = [7; 32];

fn db() -> Connection {
    dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap()
}

fn pipe() -> (DuplexStream, DuplexStream) {
    duplex(256 * 1024)
}

fn setup() -> (DeviceKeys, DeviceKeys, PairingOffer) {
    let node = DeviceKeys::generate().unwrap();
    let joiner = DeviceKeys::generate().unwrap();
    let offer = PairingOffer::new("192.168.1.20:7443", node.public(), NOW).unwrap();
    (node, joiner, offer)
}

#[test]
fn a_device_with_the_link_pairs_and_both_sides_show_the_same_numbers() {
    let (node, joiner, mut offer) = setup();
    let url = offer.link().to_url();
    let link = PairingLink::parse(&url, NOW + 30).unwrap();
    assert_eq!(&link, offer.link());
    link.check_node(&node.public()).unwrap();
    let proof = join_proof(&link, &joiner.public(), &CH);
    let on_node = offer
        .accept(&joiner.public(), &proof, &CH, NOW + 31)
        .unwrap();
    let on_joiner = CheckNumbers::new(&link.node, &joiner.public());
    assert_eq!(on_node, on_joiner);
    assert_eq!(on_node.to_string().len(), 14);
}

#[test]
fn the_code_works_once() {
    let (_, joiner, mut offer) = setup();
    let proof = join_proof(offer.link(), &joiner.public(), &CH);
    offer.accept(&joiner.public(), &proof, &CH, NOW).unwrap();
    assert!(matches!(
        offer.accept(&joiner.public(), &proof, &CH, NOW),
        Err(SyncError::OfferClosed)
    ));
    let other = DeviceKeys::generate().unwrap();
    let proof = join_proof(offer.link(), &other.public(), &CH);
    assert!(matches!(
        offer.accept(&other.public(), &proof, &CH, NOW),
        Err(SyncError::OfferClosed)
    ));
    assert_eq!(offer.seconds_left(NOW), 0);
}

#[test]
fn an_expired_code_is_refused_on_both_sides() {
    let (_, joiner, mut offer) = setup();
    let url = offer.link().to_url();
    let expiry = NOW + OFFER_TTL_SECS;
    assert!(PairingLink::parse(&url, expiry - 1).is_ok());
    assert!(matches!(
        PairingLink::parse(&url, expiry),
        Err(SyncError::OfferClosed)
    ));
    let proof = join_proof(offer.link(), &joiner.public(), &CH);
    assert!(matches!(
        offer.accept(&joiner.public(), &proof, &CH, expiry),
        Err(SyncError::OfferClosed)
    ));
}

#[test]
fn a_proof_without_the_secret_is_refused_and_guessing_closes_the_offer() {
    let (node, joiner, mut offer) = setup();
    // Someone who saw only the Node's keys and address, not the secret.
    let mut forged = PairingOffer::new("192.168.1.20:7443", node.public(), NOW).unwrap();
    let guess = join_proof(forged.link(), &joiner.public(), &CH);
    for _ in 0..MAX_WRONG_PROOFS - 1 {
        assert!(matches!(
            offer.accept(&joiner.public(), &guess, &CH, NOW),
            Err(SyncError::WrongProof)
        ));
    }
    assert!(matches!(
        offer.accept(&joiner.public(), &guess, &CH, NOW),
        Err(SyncError::WrongProof)
    ));
    // Closed now, even for the right proof.
    let right = join_proof(offer.link(), &joiner.public(), &CH);
    assert!(matches!(
        offer.accept(&joiner.public(), &right, &CH, NOW),
        Err(SyncError::OfferClosed)
    ));
    // The forged offer is unrelated and still open.
    assert!(forged.accept(&joiner.public(), &guess, &CH, NOW).is_ok());
}

#[test]
fn a_proof_made_for_other_keys_is_refused() {
    // A device in the middle replays a real joiner's proof with its own keys.
    let (_, joiner, mut offer) = setup();
    let attacker = DeviceKeys::generate().unwrap();
    let proof = join_proof(offer.link(), &joiner.public(), &CH);
    assert!(matches!(
        offer.accept(&attacker.public(), &proof, &CH, NOW),
        Err(SyncError::WrongProof)
    ));
    assert!(offer.accept(&joiner.public(), &proof, &CH, NOW).is_ok());
}

#[test]
fn a_proof_from_another_connection_is_refused() {
    // A proof seen on one connection can't be replayed on another one.
    let (_, joiner, mut offer) = setup();
    let proof = join_proof(offer.link(), &joiner.public(), &[1; 32]);
    assert!(matches!(
        offer.accept(&joiner.public(), &proof, &[2; 32], NOW),
        Err(SyncError::WrongProof)
    ));
    assert!(
        offer
            .accept(&joiner.public(), &proof, &[1; 32], NOW)
            .is_ok()
    );
}

fn relay_offer(address: Option<&str>) -> PairingOffer {
    let node = DeviceKeys::generate().unwrap();
    let route = RelayRoute {
        url: "https://relay.example.net/almend".into(),
        mailbox: MailboxId([3; 32]),
    };
    PairingOffer::with_route(address, Some(route), node.public(), NOW).unwrap()
}

#[test]
fn a_relay_link_round_trips_with_or_without_an_address() {
    for address in [None, Some("node.example.net:7443")] {
        let offer = relay_offer(address);
        let url = offer.link().to_url();
        assert!(url.starts_with("almend://pair?v=2&r=https://relay.example.net/almend&m="));
        let link = PairingLink::parse(&url, NOW).unwrap();
        assert_eq!(&link, offer.link());
        assert_eq!(link.address.as_deref(), address);
    }
}

#[test]
fn a_relay_link_without_its_mailbox_or_with_an_odd_relay_is_refused() {
    let good = relay_offer(None).link().to_url().to_string();
    let mailbox = MailboxId([3; 32]).to_b64();
    for bad in [
        good.replace(&format!("&m={mailbox}"), ""),
        good.replace("&r=https://relay.example.net/almend", ""),
        good.replace(&mailbox, "AAAA"),
    ] {
        assert!(
            matches!(PairingLink::parse(&bad, NOW), Err(SyncError::BadLink(_))),
            "{bad}"
        );
    }
    for url in [
        "http://relay.example.net",
        "https://user:pw@relay.example.net",
        "https://relay.example.net/a?b",
        "https://relay.example.net/#x",
        "https://relay.example.net/../x",
        "https://relay.example.net:0",
        "https://",
        "ftp://relay.example.net",
    ] {
        assert!(!valid_relay_url(url), "{url}");
    }
    for url in [
        "https://relay.example.net",
        "https://relay.example.net:8443/almend/v1",
        "https://[fd00::1]",
        "https://[fd00::1]:8443",
    ] {
        assert!(valid_relay_url(url), "{url}");
    }
    // A link needs an address or a Relay.
    let node = DeviceKeys::generate().unwrap();
    assert!(PairingOffer::with_route(None, None, node.public(), NOW).is_err());
}

#[test]
fn debug_output_hides_the_secret() {
    let (_, _, offer) = setup();
    let secret = b64::encode(offer.link().secret());
    assert!(!format!("{offer:?}").contains(&secret));
    assert!(format!("{:?}", offer.link()).contains("***"));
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
    assert_eq!(offer.seconds_left(NOW), OFFER_TTL_SECS);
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
        let (config, _) = client_config_offering(&laptop, &node_key, &[PROTOCOL_LEGACY]).unwrap();
        let tls = TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from(PROTOCOL_LEGACY).unwrap(), a)
            .await
            .unwrap();
        let mut ch = Channel::open(TlsStream::Client(tls)).unwrap();
        assert_eq!(ch.protocol(), PROTOCOL_LEGACY);
        let hello = ch.hello();
        ch.send(&hello).await.unwrap();
        let reply = ch.recv().await.unwrap();
        ch.check_hello(reply).unwrap();
        ch
    };
    let (node_ch, device_ch) = tokio::join!(node_side, old_device);
    let node_ch = node_ch.unwrap();
    assert_eq!(node_ch.protocol(), PROTOCOL_LEGACY);
    assert_eq!(node_ch.binding(), device_ch.binding());

    // A current device reaches an old Node (it accepts only the old name).
    let (a, b) = pipe();
    let old_node = async {
        let mut config = server_config(&node).unwrap();
        config.alpn_protocols = vec![PROTOCOL_LEGACY.as_bytes().to_vec()];
        let tls = TlsAcceptor::from(Arc::new(config)).accept(b).await.unwrap();
        let mut ch = Channel::open(TlsStream::Server(tls)).unwrap();
        assert_eq!(ch.protocol(), PROTOCOL_LEGACY);
        let hello = ch.recv().await.unwrap();
        let ours = ch.hello();
        ch.send(&ours).await.unwrap();
        ch.check_hello(hello).unwrap();
        ch
    };
    let (device_ch, node_ch) = tokio::join!(connect(a, &laptop, &node_key), old_node);
    let device_ch = device_ch.unwrap();
    assert_eq!(device_ch.protocol(), PROTOCOL_LEGACY);
    assert_eq!(device_ch.binding(), node_ch.binding());

    // Two current peers use the new name.
    let (a, b) = pipe();
    let (device_ch, node_ch) = tokio::join!(connect(a, &laptop, &node_key), accept(b, &node));
    assert_eq!(device_ch.unwrap().protocol(), PROTOCOL);
    assert_eq!(node_ch.unwrap().protocol(), PROTOCOL);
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
    // The device may send sync-sized frames; the Node hasn't checked it yet, so it may not.
    client.allow_sync_frames();
    client.send_frame(&vec![b' '; MAX_FRAME + 1]).await.unwrap();
    assert!(matches!(
        server.recv().await,
        Err(SyncError::Protocol("frame too large"))
    ));
    let (a, b) = pipe();
    let (server, client) = tokio::join!(accept(b, &node), connect(a, &laptop, &node_key));
    let mut server = server.unwrap();
    let mut client = client.unwrap();
    client.send_frame(b"{{{").await.unwrap();
    assert!(matches!(
        server.recv().await,
        Err(SyncError::Protocol("unreadable message"))
    ));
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
