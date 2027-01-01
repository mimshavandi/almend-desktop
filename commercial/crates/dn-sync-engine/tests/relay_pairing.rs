// SPDX-License-Identifier: Elastic-2.0
//! A device pairs with a Node that has no address, through a real Relay over HTTP.

use dn_relay::client::HttpRelay;
use dn_relay::limits::Limits;
use dn_relay::server::{AppState, serve};
use dn_store::MigrationSet;
use dn_sync::DeviceKeys;
use dn_sync::devices::{DeviceKind, DeviceList};
use dn_sync::pairing::MailboxId;
use dn_sync::pairing::PairingLink;
use dn_sync::relay_pair::PairingRelay;
use dn_sync_engine::relay_pair::{PersonAnswer, RelayOffer, join_through_relay};

use rusqlite::Connection;
use std::sync::Mutex;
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
async fn a_phone_pairs_with_a_node_through_the_relay_over_http() {
    let relay = relay().await;
    let db = Mutex::new(
        dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap(),
    );
    let node = DeviceKeys::generate().unwrap();
    let phone = DeviceKeys::generate().unwrap();
    let t = now();
    let mut offer = RelayOffer::open(&relay, "https://relay.example.net", None, node.public(), t)
        .await
        .unwrap();
    let link = PairingLink::parse(&offer.link().to_url(), t + 1).unwrap();

    let pending = join_through_relay(&relay, &phone, &link, "iPhone", DeviceKind::Phone, now())
        .await
        .unwrap();
    assert_eq!(pending.answer(&relay, &phone).await.unwrap(), None);

    let join = offer
        .read_join(&relay, &db, &node, now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(join.request.numbers, pending.numbers);
    assert_eq!(join.request.name, "iPhone");
    offer
        .finish_join(
            &relay,
            &db,
            &node,
            &join,
            PersonAnswer::Confirmed { by: None },
            5,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.answer(&relay, &phone).await.unwrap(), Some(()));
    assert_eq!(DeviceList::members(&db.lock().unwrap()).unwrap().len(), 1);
}

#[tokio::test]
async fn a_second_message_to_a_used_pairing_mailbox_is_refused_with_the_relays_words() {
    let relay = relay().await;
    let node = DeviceKeys::generate().unwrap();
    let t = now();
    let offer = RelayOffer::open(&relay, "https://relay.example.net", None, node.public(), t)
        .await
        .unwrap();
    let mailbox = PairingLink::parse(&offer.link().to_url(), t)
        .unwrap()
        .relay
        .unwrap()
        .mailbox;
    relay.deliver(mailbox, b"one").await.unwrap();
    let err = relay.deliver(mailbox, b"two").await.unwrap_err();
    assert_eq!(err.to_string(), "This mailbox is full.");
}

#[test]
fn only_https_or_this_machine_is_a_relay_address() {
    assert!(HttpRelay::new("https://relay.example.net").is_ok());
    assert!(HttpRelay::new("http://127.0.0.1:8787").is_ok());
    assert!(HttpRelay::new("http://localhost:8787/").is_ok());
    assert!(HttpRelay::new("http://relay.example.net").is_err());
    assert!(HttpRelay::new("http://127.0.0.1.evil.example").is_err());
    assert!(HttpRelay::new("https://user:pw@relay.example.net").is_err());
    assert!(HttpRelay::new("ftp://relay.example.net").is_err());
    // Userinfo can't make another host look local.
    for evil in [
        "http://localhost:80@evil.example",
        "http://127.0.0.1:1@evil.example",
        "http://localhost@evil.example",
        "http://localhost.evil.example",
        "http://127.0.0.1:8787?x=1",
        "http://[::1]:8787@evil.example",
    ] {
        assert!(HttpRelay::new(evil).is_err(), "{evil}");
    }
    assert!(HttpRelay::new("http://[::1]:8787").is_ok());
}

/// A hostile "Relay" that streams without end: the client stops reading at its cap.
async fn endless(status: &str) -> HttpRelay {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let head = format!("HTTP/1.1 {status}\r\ncontent-length: 4000000000\r\n\r\n");
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let head = head.clone();
            tokio::spawn(async move {
                let mut req = [0u8; 2048];
                let _ = tokio::io::AsyncReadExt::read(&mut s, &mut req).await;
                if s.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let chunk = vec![b'x'; 64 * 1024];
                while s.write_all(&chunk).await.is_ok() {}
            });
        }
    });
    HttpRelay::new(&url).unwrap()
}

#[tokio::test]
async fn a_relay_that_streams_without_end_is_not_read_to_the_end() {
    let owner = DeviceKeys::generate().unwrap();
    let started = std::time::Instant::now();
    // A fetch answer past the cap is refused as damaged.
    let relay = endless("200 OK").await;
    let err = relay.fetch(&owner).await.unwrap_err();
    assert!(err.to_string().contains("damaged"), "{err}");
    // An error answer past the cap still gives a short message, not the stream.
    let relay = endless("500 Internal Server Error").await;
    let err = relay.deliver(MailboxId([1; 32]), b"x").await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "The Relay answered 500 Internal Server Error."
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}
