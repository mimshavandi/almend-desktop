#![cfg(all(feature = "client", feature = "server"))]
//! A call mailbox on a real Relay over HTTP: made restricted, delivered to with a grant,
//! fetched by long poll, acknowledged and closed.

use dn_relay::client::{CallRelayError, HttpRelay};
use dn_relay::limits::Limits;
use dn_relay::request::DeliveryGrant;
use dn_relay::server::{AppState, serve};
use dn_sync::DeviceKeys;
use dn_sync::pairing::MailboxId;
use rusqlite::Connection;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

async fn relay() -> HttpRelay {
    let mut conn = Connection::open_in_memory().unwrap();
    dn_store::migrate::run_migrations(&mut conn, &[dn_relay::migration_set()]).unwrap();
    let state = AppState::new(conn, Limits::default(), false, Box::new(now)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(listener, state, std::future::pending()));
    HttpRelay::new(&url).unwrap()
}

#[tokio::test]
async fn a_granted_sender_delivers_and_the_owner_fetches_acks_and_closes() {
    let relay = relay().await;
    let owner = DeviceKeys::generate().unwrap(); // the call-mailbox key pair
    let sender = DeviceKeys::generate().unwrap(); // a device identity
    let stranger = DeviceKeys::generate().unwrap();
    let mailbox = MailboxId::of(&owner.public());
    relay.create_restricted(&owner, None).await.unwrap();

    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 3600);
    relay
        .deliver_granted(mailbox, &sender, &grant, b"one")
        .await
        .unwrap();
    relay
        .deliver_granted(mailbox, &sender, &grant, b"two")
        .await
        .unwrap();

    // A grant isn't transferable, and an expired one is refused by the Relay.
    let e = relay
        .deliver_granted(mailbox, &stranger, &grant, b"x")
        .await
        .unwrap_err();
    assert!(matches!(e, CallRelayError::Invalid(_)));
    let old = DeliveryGrant::issue(&owner, stranger.public().ed25519, now() - 10);
    let e = relay
        .deliver_granted(mailbox, &stranger, &old, b"x")
        .await
        .unwrap_err();
    assert!(matches!(e, CallRelayError::NotAllowed(_)), "{e:?}");

    let got = relay.fetch_all(&owner, 0).await.unwrap();
    let bodies: Vec<&[u8]> = got.iter().map(|m| m.body.as_slice()).collect();
    assert_eq!(bodies, [&b"one"[..], &b"two"[..]]);
    // Fetching deletes nothing; an ack does.
    assert_eq!(relay.fetch_all(&owner, 0).await.unwrap().len(), 2);
    relay.ack(&owner, &[got[0].id]).await.unwrap();
    assert_eq!(relay.fetch_all(&owner, 0).await.unwrap().len(), 1);

    relay.close_confirmed(&owner).await.unwrap();
    // Closing again is confirmed too; a closed mailbox says so.
    relay.close_confirmed(&owner).await.unwrap();
    assert_eq!(
        relay.fetch_all(&owner, 0).await.unwrap_err(),
        CallRelayError::Closed
    );
    assert_eq!(
        relay
            .deliver_granted(mailbox, &sender, &grant, b"late")
            .await
            .unwrap_err(),
        CallRelayError::Closed
    );
}

#[tokio::test]
async fn a_long_poll_returns_as_soon_as_a_message_arrives() {
    let relay = relay().await;
    let owner = DeviceKeys::generate().unwrap();
    let sender = DeviceKeys::generate().unwrap();
    let mailbox = MailboxId::of(&owner.public());
    relay.create_restricted(&owner, None).await.unwrap();
    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 3600);
    let r2 = relay.clone();
    let poll = tokio::spawn(async move {
        let owner = owner;
        r2.fetch_all(&owner, 10).await
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    relay
        .deliver_granted(mailbox, &sender, &grant, b"hi")
        .await
        .unwrap();
    let t = std::time::Instant::now();
    let got = poll.await.unwrap().unwrap();
    assert_eq!(got.len(), 1);
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

#[tokio::test]
async fn a_descriptors_relay_must_be_an_https_address() {
    for bad in [
        "http://relay.example.net",
        "http://127.0.0.1:8080",
        "https://user:pw@relay.example.net",
        "ftp://relay.example.net",
        "",
    ] {
        assert!(
            matches!(
                HttpRelay::for_descriptor(bad),
                Err(CallRelayError::Invalid(_))
            ),
            "{bad}"
        );
    }
    assert!(HttpRelay::for_descriptor("https://relay.example.net").is_ok());
}
