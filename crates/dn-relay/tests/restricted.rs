#![cfg(all(feature = "client", feature = "server"))]
//! A call mailbox on a real Relay over HTTP: made restricted, delivered to with a grant,
//! fetched by long poll, acknowledged and closed.

use dn_relay::client::{CallRelayError, HttpRelay};
use dn_relay::limits::Limits;
use dn_relay::request::DeliveryGrant;
use dn_relay::server::{AppState, serve};
use dn_relay::store::Caps;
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
    relay
        .create_restricted(&owner, None, Caps::default())
        .await
        .unwrap();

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

    let got = relay.fetch_page(&owner, 0).await.unwrap().messages;
    let bodies: Vec<&[u8]> = got.iter().map(|m| m.body.as_slice()).collect();
    assert_eq!(bodies, [&b"one"[..], &b"two"[..]]);
    // Fetching deletes nothing; an ack does.
    assert_eq!(relay.fetch_page(&owner, 0).await.unwrap().messages.len(), 2);
    relay.ack(&owner, &[got[0].id]).await.unwrap();
    assert_eq!(relay.fetch_page(&owner, 0).await.unwrap().messages.len(), 1);

    relay.close_confirmed(&owner).await.unwrap();
    // Closing again is confirmed too; a closed mailbox says so.
    relay.close_confirmed(&owner).await.unwrap();
    assert_eq!(
        relay.fetch_page(&owner, 0).await.unwrap_err(),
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
    relay
        .create_restricted(&owner, None, Caps::default())
        .await
        .unwrap();
    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 3600);
    let r2 = relay.clone();
    let poll = tokio::spawn(async move {
        let owner = owner;
        r2.fetch_page(&owner, 10).await
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    relay
        .deliver_granted(mailbox, &sender, &grant, b"hi")
        .await
        .unwrap();
    let t = std::time::Instant::now();
    let got = poll.await.unwrap().unwrap().messages;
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

/// A mailbox holding more than one answer can carry is read in pages, each acknowledged
/// before the next, and nothing is lost or read twice.
#[tokio::test]
async fn a_mailbox_past_the_old_cap_is_read_in_pages() {
    let relay = relay().await;
    let owner = DeviceKeys::generate().unwrap();
    let sender = DeviceKeys::generate().unwrap();
    let mailbox = MailboxId::of(&owner.public());
    relay
        .create_restricted(&owner, None, Caps::default())
        .await
        .unwrap();
    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 3600);
    // 12 messages of 1 MiB: 12 MiB, past the 8 MiB the client reads in one answer.
    for n in 0..12u8 {
        let mut body = vec![n; 1024 * 1024];
        body[0] = n;
        relay
            .deliver_granted(mailbox, &sender, &grant, &body)
            .await
            .unwrap();
    }
    let first = relay.fetch_page(&owner, 0).await.unwrap();
    assert!(
        first.more && first.messages.len() == 4,
        "{}",
        first.messages.len()
    );
    let mut seen = Vec::new();
    let handled = relay
        .pull(&owner, 0, |m| {
            seen.push(m.body[0]);
            true
        })
        .await
        .unwrap();
    assert_eq!(handled, 12);
    assert_eq!(seen, (0..12).collect::<Vec<u8>>());
    assert!(
        relay
            .fetch_page(&owner, 0)
            .await
            .unwrap()
            .messages
            .is_empty()
    );
}

#[tokio::test]
async fn a_message_the_handler_refuses_is_not_acknowledged() {
    let relay = relay().await;
    let owner = DeviceKeys::generate().unwrap();
    let sender = DeviceKeys::generate().unwrap();
    let mailbox = MailboxId::of(&owner.public());
    relay
        .create_restricted(&owner, None, Caps::default())
        .await
        .unwrap();
    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 3600);
    for b in [&b"a"[..], b"b"] {
        relay
            .deliver_granted(mailbox, &sender, &grant, b)
            .await
            .unwrap();
    }
    let n = relay.pull(&owner, 0, |m| m.body == b"a").await.unwrap();
    assert_eq!(n, 1);
    let left = relay.fetch_page(&owner, 0).await.unwrap().messages;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].body, b"b");
}

/// A call mailbox as Amendment B describes it: its own size and count limits, set at create.
#[tokio::test]
async fn a_call_mailbox_holds_16_messages_of_65584_bytes_and_refuses_the_rest() {
    let relay = relay().await;
    let owner = DeviceKeys::generate().unwrap();
    let sender = DeviceKeys::generate().unwrap();
    let mailbox = MailboxId::of(&owner.public());
    let caps = Caps {
        max_message: Some(65_584),
        max_messages: Some(16),
    };
    relay
        .create_restricted(&owner, Some(3600), caps)
        .await
        .unwrap();
    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 3600);
    let over = vec![0u8; 65_585];
    assert_eq!(
        relay
            .deliver_granted(mailbox, &sender, &grant, &over)
            .await
            .unwrap_err(),
        CallRelayError::TooLarge
    );
    let call = vec![0u8; 65_584];
    for _ in 0..16 {
        relay
            .deliver_granted(mailbox, &sender, &grant, &call)
            .await
            .unwrap();
    }
    assert_eq!(
        relay
            .deliver_granted(mailbox, &sender, &grant, &call)
            .await
            .unwrap_err(),
        CallRelayError::Full
    );
    assert_eq!(
        relay.fetch_page(&owner, 0).await.unwrap().messages.len(),
        16
    );
}

/// A Relay that answers every request with `body`, and the requests it saw.
async fn fake_relay(body: String) -> (HttpRelay, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = listener.accept().await.unwrap();
            let (body, log) = (body.clone(), log.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 1 << 20];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                log.lock().unwrap().push(line);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
            });
        }
    });
    (HttpRelay::new(&url).unwrap(), seen)
}

#[tokio::test]
async fn a_relay_that_says_more_with_nothing_in_it_doesnt_spin_the_pull() {
    let (relay, seen) = fake_relay(r#"{"messages":[],"more":true}"#.into()).await;
    let owner = DeviceKeys::generate().unwrap();
    let n = relay.pull(&owner, 0, |_| true).await.unwrap();
    assert_eq!(n, 0);
    assert_eq!(seen.lock().unwrap().len(), 1, "one fetch, then it stops");
}

#[tokio::test]
async fn a_relay_that_replays_an_acknowledged_message_runs_the_handler_once() {
    let id = dn_sync::b64::encode(&[7u8; 16]);
    let body = format!(r#"{{"messages":[{{"id":"{id}","body":"AQ"}}],"more":true}}"#);
    let (relay, seen) = fake_relay(body).await;
    let owner = DeviceKeys::generate().unwrap();
    let mut calls = 0;
    let n = relay
        .pull(&owner, 0, |_| {
            calls += 1;
            true
        })
        .await
        .unwrap();
    assert_eq!((n, calls), (1, 1));
    // fetch, ack, fetch (the replay: stop).
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn an_ack_of_many_messages_goes_in_requests_of_at_most_1000() {
    let (relay, seen) = fake_relay("{}".into()).await;
    let owner = DeviceKeys::generate().unwrap();
    let ids: Vec<[u8; 16]> = (0..2_500u32)
        .map(|n| {
            let mut id = [0u8; 16];
            id[..4].copy_from_slice(&n.to_be_bytes());
            id
        })
        .collect();
    relay.ack(&owner, &ids).await.unwrap();
    assert_eq!(seen.lock().unwrap().len(), 3);
}
