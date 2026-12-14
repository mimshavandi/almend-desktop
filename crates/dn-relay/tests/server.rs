#![cfg(feature = "server")]
//! The Relay over HTTP: a real server on a loopback port, a real client, real signatures.

use dn_relay::limits::{Kind, Limits};
use dn_relay::request::{DeliveryGrant, Op, SignedRequest};
use dn_relay::server::{AppState, serve};
use dn_relay::store::{NewMailbox, create_body};
use dn_sync::pairing::MailboxId;
use dn_sync::{DeviceKeys, b64};
use reqwest::{Client, StatusCode};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

struct Relay {
    url: String,
    http: Client,
}

async fn start(limits: Limits, behind_proxy: bool) -> Relay {
    let mut conn = Connection::open_in_memory().unwrap();
    dn_store::migrate::run_migrations(&mut conn, &[dn_relay::migration_set()]).unwrap();
    let state = AppState::new(conn, limits, behind_proxy, Box::new(now)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(listener, state, std::future::pending()));
    Relay {
        url,
        http: Client::new(),
    }
}

fn id_of(k: &DeviceKeys) -> MailboxId {
    MailboxId::of(&k.public())
}

impl Relay {
    fn path(&self, id: MailboxId, tail: &str) -> String {
        format!("{}/v1/mailboxes/{}{}", self.url, id.to_b64(), tail)
    }

    async fn create(&self, owner: &DeviceKeys, kind: Kind, expires_at: Option<u64>) -> StatusCode {
        let id = id_of(owner);
        let new = NewMailbox {
            caps: dn_relay::store::Caps::default(),
            owner: owner.public(),
            kind,
            ttl: None,
            expires_at,
        };
        let sig = SignedRequest::sign(owner, Op::Create, id, &create_body(&new), now()).unwrap();
        let name = match kind {
            Kind::Open => "open",
            Kind::OneMessage => "one_message",
            Kind::Restricted => "restricted",
        };
        self.http
            .put(self.path(id, ""))
            .header("x-relay-sig", sig.to_header())
            .json(&json!({
                "kind": name, "ttl": null, "expires_at": expires_at,
                "ed25519": b64::encode(&owner.public().ed25519),
                "x25519": b64::encode(&owner.public().x25519),
            }))
            .send()
            .await
            .unwrap()
            .status()
    }

    async fn deliver(&self, id: MailboxId, body: &[u8]) -> StatusCode {
        self.http
            .post(self.path(id, "/messages"))
            .body(body.to_vec())
            .send()
            .await
            .unwrap()
            .status()
    }

    async fn fetch(&self, owner: &DeviceKeys, wait: u64) -> (StatusCode, Value) {
        let id = id_of(owner);
        let sig = SignedRequest::sign(owner, Op::Fetch, id, b"", now()).unwrap();
        let r = self
            .http
            .get(self.path(id, &format!("/messages?wait={wait}")))
            .header("x-relay-sig", sig.to_header())
            .send()
            .await
            .unwrap();
        let status = r.status();
        (status, r.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn deliver_fetch_acknowledge_and_close() {
    let relay = start(Limits::default(), false).await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    assert_eq!(
        relay.create(&owner, Kind::Open, None).await,
        StatusCode::CREATED
    );
    assert_eq!(
        relay.create(&owner, Kind::Open, None).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        relay.deliver(id, b"sealed bytes").await,
        StatusCode::CREATED
    );

    let (status, got) = relay.fetch(&owner, 0).await;
    assert_eq!(status, StatusCode::OK);
    let m = &got["messages"][0];
    assert_eq!(
        b64::decode(m["body"].as_str().unwrap()).unwrap(),
        b"sealed bytes"
    );

    let ids = [b64::decode_array::<16>(m["id"].as_str().unwrap()).unwrap()];
    let sig = SignedRequest::sign(&owner, Op::Ack, id, &ids.concat(), now()).unwrap();
    let acked: Value = relay
        .http
        .post(relay.path(id, "/ack"))
        .header("x-relay-sig", sig.to_header())
        .json(&json!({ "ids": [m["id"]] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(acked["deleted"], 1);
    assert_eq!(
        relay.fetch(&owner, 0).await.1["messages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let sig = SignedRequest::sign(&owner, Op::Close, id, b"", now()).unwrap();
    let r = relay
        .http
        .delete(relay.path(id, ""))
        .header("x-relay-sig", sig.to_header())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    assert_eq!(relay.deliver(id, b"late").await, StatusCode::GONE);
    let body: Value = relay
        .http
        .post(relay.path(id, "/messages"))
        .body("x")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["error"], "This mailbox is closed.");
}

#[tokio::test]
async fn requests_that_are_not_the_owners_are_refused() {
    let relay = start(Limits::default(), false).await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    relay.create(&owner, Kind::Open, None).await;
    // No signature, a stranger's signature, and a replayed one.
    let r = relay
        .http
        .get(relay.path(id, "/messages"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let stranger = DeviceKeys::generate().unwrap();
    let sig = SignedRequest::sign(&stranger, Op::Fetch, id, b"", now()).unwrap();
    let r = relay
        .http
        .get(relay.path(id, "/messages"))
        .header("x-relay-sig", sig.to_header())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let sig = SignedRequest::sign(&owner, Op::Fetch, id, b"", now()).unwrap();
    let go = || {
        relay
            .http
            .get(relay.path(id, "/messages"))
            .header("x-relay-sig", sig.to_header())
            .send()
    };
    assert_eq!(go().await.unwrap().status(), StatusCode::OK);
    assert_eq!(go().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    // A fetch signature isn't a close.
    let r = relay
        .http
        .delete(relay.path(id, ""))
        .header(
            "x-relay-sig",
            SignedRequest::sign(&owner, Op::Fetch, id, b"", now())
                .unwrap()
                .to_header(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_restricted_mailbox_takes_only_a_grant_holder() {
    let relay = start(Limits::default(), false).await;
    let owner = DeviceKeys::generate().unwrap();
    let sender = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    assert_eq!(
        relay.create(&owner, Kind::Restricted, None).await,
        StatusCode::CREATED
    );
    assert_eq!(relay.deliver(id, b"anyone").await, StatusCode::UNAUTHORIZED);

    let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, now() + 600);
    let sig = SignedRequest::sign(&sender, Op::Deliver, id, b"approval", now()).unwrap();
    let r = relay
        .http
        .post(relay.path(id, "/messages"))
        .header("x-relay-grant", grant.to_text())
        .header("x-relay-sig", sig.to_header())
        .body("approval")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    assert_eq!(
        relay.fetch(&owner, 0).await.1["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_long_poll_returns_when_a_message_arrives() {
    let relay = start(Limits::default(), false).await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    relay.create(&owner, Kind::Open, None).await;
    let started = std::time::Instant::now();
    let (poll, _) = tokio::join!(relay.fetch(&owner, 10), async {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        relay.deliver(id, b"hello").await
    });
    assert_eq!(poll.1["messages"].as_array().unwrap().len(), 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // With nothing coming, it answers empty after the wait.
    let started = std::time::Instant::now();
    let (_, empty) = relay.fetch(&owner, 1).await;
    // (the first message is still there until acknowledged)
    assert_eq!(empty["messages"].as_array().unwrap().len(), 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

#[tokio::test]
async fn senders_are_rate_limited_and_the_proxy_header_names_them() {
    let limits = Limits {
        open_per_minute: 2,
        ..Limits::default()
    };
    // Behind a proxy on this machine: X-Forwarded-For names the sender.
    let relay = start(limits.clone(), true).await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    relay.create(&owner, Kind::Open, None).await;
    let send = |who: &'static str| {
        relay
            .http
            .post(relay.path(id, "/messages"))
            .header("x-forwarded-for", who)
            .body("x")
            .send()
    };
    assert_eq!(
        send("203.0.113.1").await.unwrap().status(),
        StatusCode::CREATED
    );
    assert_eq!(
        send("203.0.113.1").await.unwrap().status(),
        StatusCode::CREATED
    );
    assert_eq!(
        send("203.0.113.1").await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        send("203.0.113.2").await.unwrap().status(),
        StatusCode::CREATED
    );

    // Without a proxy the header means nothing: one connection address, one count.
    let relay = start(limits, false).await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    relay.create(&owner, Kind::Open, None).await;
    let send = |who: &'static str| {
        relay
            .http
            .post(relay.path(id, "/messages"))
            .header("x-forwarded-for", who)
            .body("x")
            .send()
    };
    send("203.0.113.1").await.unwrap();
    send("203.0.113.2").await.unwrap();
    assert_eq!(
        send("203.0.113.3").await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn a_message_over_the_limit_is_refused_before_it_is_stored() {
    let relay = start(
        Limits {
            open_message_bytes: 16,
            ..Limits::default()
        },
        false,
    )
    .await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    relay.create(&owner, Kind::Open, None).await;
    assert_eq!(
        relay.deliver(id, &[0u8; 17]).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(relay.deliver(id, &[0u8; 16]).await, StatusCode::CREATED);
    // A one-message mailbox needs an end time, and takes one message.
    let pair = DeviceKeys::generate().unwrap();
    assert_eq!(
        relay.create(&pair, Kind::OneMessage, None).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        relay
            .create(&pair, Kind::OneMessage, Some(now() + 600))
            .await,
        StatusCode::CREATED
    );
    assert_eq!(relay.deliver(id_of(&pair), b"a").await, StatusCode::CREATED);
    assert_eq!(
        relay.deliver(id_of(&pair), b"b").await,
        StatusCode::INSUFFICIENT_STORAGE
    );
}

#[tokio::test]
async fn owner_requests_count_against_the_senders_address_too() {
    let relay = start(
        Limits {
            address_per_hour: 3,
            ..Limits::default()
        },
        false,
    )
    .await;
    let owner = DeviceKeys::generate().unwrap();
    assert_eq!(
        relay.create(&owner, Kind::Open, None).await,
        StatusCode::CREATED
    );
    assert_eq!(relay.fetch(&owner, 0).await.0, StatusCode::OK);
    assert_eq!(relay.fetch(&owner, 0).await.0, StatusCode::OK);
    // The fourth request from this address in the hour is refused, signed or not.
    assert_eq!(
        relay.fetch(&owner, 0).await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Someone making keys of their own is stopped the same way.
    let other = DeviceKeys::generate().unwrap();
    assert_eq!(
        relay.create(&other, Kind::Open, None).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn a_body_that_never_arrives_is_dropped_and_counted_against_its_sender() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let relay = start(
        Limits {
            open_per_minute: 1,
            ..Limits::default()
        },
        false,
    )
    .await;
    let owner = DeviceKeys::generate().unwrap();
    let id = id_of(&owner);
    relay.create(&owner, Kind::Open, None).await;
    let addr = relay.url.trim_start_matches("http://").to_owned();
    let mut slow = tokio::net::TcpStream::connect(&addr).await.unwrap();
    // Promises 100 bytes and sends none of them.
    let head = format!(
        "POST /v1/mailboxes/{}/messages HTTP/1.1\r\nhost: x\r\ncontent-length: 100\r\n\r\n",
        id.to_b64()
    );
    slow.write_all(head.as_bytes()).await.unwrap();
    let mut answer = String::new();
    let mut buf = [0u8; 512];
    let n = tokio::time::timeout(std::time::Duration::from_secs(15), slow.read(&mut buf))
        .await
        .expect("the Relay answers within its body time")
        .unwrap();
    answer.push_str(&String::from_utf8_lossy(&buf[..n]));
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    // The slow request used up this sender's minute, before its body was read.
    assert_eq!(relay.deliver(id, b"x").await, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn one_address_can_make_only_a_few_mailboxes_an_hour() {
    let relay = start(
        Limits {
            creates_per_hour: 2,
            ..Limits::default()
        },
        false,
    )
    .await;
    for _ in 0..2 {
        let k = DeviceKeys::generate().unwrap();
        assert_eq!(
            relay.create(&k, Kind::Open, None).await,
            StatusCode::CREATED
        );
    }
    let k = DeviceKeys::generate().unwrap();
    assert_eq!(
        relay.create(&k, Kind::Open, None).await,
        StatusCode::TOO_MANY_REQUESTS
    );
}
