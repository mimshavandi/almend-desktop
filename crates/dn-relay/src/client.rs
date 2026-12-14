//! The Relay client for pairing (ADR-0014 §4a, ADR-0016 §2): `PairingRelay` over HTTPS.
//! Owner requests are signed with the device's keys; a delivery is anonymous, because the
//! pairing mailbox is open.
//!
//! The Relay's address comes from a pairing link or from Settings. `https` only; the one
//! exception is a Relay on this machine (`http://127.0.0.1` or `http://localhost`), for
//! people who run their own and for tests.

use crate::limits::Kind;
use crate::request::{Op, SignedRequest};
use crate::store::{NewMailbox, create_body};
use dn_sync::pairing::{MailboxId, valid_relay_url};
use dn_sync::relay_pair::PairingRelay;
use dn_sync::{DeviceKeys, SyncError, b64};
use reqwest::{Client, Method, StatusCode, redirect};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod restricted;
pub use restricted::{CallRelayError, Fetched, Page};

type Result<T> = std::result::Result<T, SyncError>;

/// The most of a Relay's answer that is read. A pairing message is a few KiB; a Relay that
/// sends more is hostile or broken, and the rest is never read.
const ERROR_MAX: usize = 4 * 1024;
const FETCH_MAX: usize = 128 * 1024;

/// Reads a response body up to `cap` bytes, or `None` if it is longer or breaks off.
async fn read_capped(r: &mut reqwest::Response, cap: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = r.chunk().await.ok()? {
        if out.len() + chunk.len() > cap {
            return None;
        }
        out.extend_from_slice(&chunk);
    }
    Some(out)
}

/// A message is fetched with no waiting: the pairing flow polls on its own timer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct HttpRelay {
    base: String,
    http: Client,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A Relay on this machine: `http`, no user name or password, no query or fragment, and a
/// host that is exactly `localhost`, `127.0.0.1` or `::1`. Parsed, never split by hand, so
/// `http://localhost:80@evil.example` is not one.
fn local_http(url: &str) -> bool {
    use url::{Host, Url};
    let Ok(u) = Url::parse(url) else {
        return false;
    };
    u.scheme() == "http"
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && match u.host() {
            Some(Host::Domain(d)) => d == "localhost",
            Some(Host::Ipv4(a)) => a.is_loopback(),
            Some(Host::Ipv6(a)) => a.is_loopback(),
            None => false,
        }
}

/// A Relay's words are shown as they are, but a hostile one can't flood the screen or hide
/// text in control characters.
fn refused(e: impl std::fmt::Display) -> SyncError {
    let text: String = e
        .to_string()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    SyncError::Relay(text)
}

impl HttpRelay {
    /// `base` is the Relay's URL as a pairing link carries it.
    pub fn new(base: &str) -> Result<Self> {
        let base = base.trim_end_matches('/');
        if !(valid_relay_url(base) || local_http(base)) {
            return Err(SyncError::BadLink("the Relay isn't an https address"));
        }
        let mut builder = Client::builder();
        if local_http(base) {
            // A Relay on this machine is never reached through a proxy.
            builder = builder.no_proxy();
        }
        let http = builder
            // A Relay never redirects; a redirect would send a signed request elsewhere.
            .redirect(redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .user_agent("almend")
            .build()
            .map_err(|e| SyncError::Tls(e.to_string()))?;
        Ok(Self {
            base: base.to_owned(),
            http,
        })
    }

    fn url(&self, id: MailboxId, tail: &str) -> String {
        format!("{}/v1/mailboxes/{}{}", self.base, id.to_b64(), tail)
    }

    fn sign(owner: &DeviceKeys, op: Op, body: &[u8]) -> Result<(MailboxId, String)> {
        let id = MailboxId::of(&owner.public());
        let sig = SignedRequest::sign(owner, op, id, body, now()).map_err(refused)?;
        Ok((id, sig.to_header()))
    }

    /// What the Relay said, in its own words, for a refusal.
    async fn failure(mut r: reqwest::Response) -> SyncError {
        let status = r.status();
        let text = read_capped(&mut r, ERROR_MAX).await.unwrap_or_default();
        let said = serde_json::from_slice::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["error"].as_str().map(str::to_owned));
        refused(said.unwrap_or_else(|| format!("The Relay answered {status}.")))
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        req.send().await.map_err(|e| {
            SyncError::Relay(format!("Couldn't reach the Relay ({}).", e.without_url()))
        })
    }
}

impl PairingRelay for HttpRelay {
    async fn create(&self, owner: &DeviceKeys, expires_at: u64) -> Result<()> {
        let new = NewMailbox {
            caps: crate::store::Caps::default(),
            owner: owner.public(),
            kind: Kind::OneMessage,
            ttl: None,
            expires_at: Some(expires_at),
        };
        let (id, sig) = Self::sign(owner, Op::Create, &create_body(&new))?;
        let body = serde_json::json!({
            "kind": "one_message", "ttl": null, "expires_at": expires_at,
            "ed25519": b64::encode(&owner.public().ed25519),
            "x25519": b64::encode(&owner.public().x25519),
        });
        let r = self
            .send(
                self.http
                    .request(Method::PUT, self.url(id, ""))
                    .header("x-relay-sig", sig)
                    .header("content-type", "application/json")
                    .body(body.to_string()),
            )
            .await?;
        if r.status() == StatusCode::CREATED {
            Ok(())
        } else {
            Err(Self::failure(r).await)
        }
    }

    async fn deliver(&self, mailbox: MailboxId, sealed: &[u8]) -> Result<()> {
        let r = self
            .send(
                self.http
                    .post(self.url(mailbox, "/messages"))
                    .body(sealed.to_vec()),
            )
            .await?;
        if r.status() == StatusCode::CREATED {
            Ok(())
        } else {
            Err(Self::failure(r).await)
        }
    }

    async fn fetch(&self, owner: &DeviceKeys) -> Result<Option<Vec<u8>>> {
        let (id, sig) = Self::sign(owner, Op::Fetch, b"")?;
        let mut r = self
            .send(
                self.http
                    .get(self.url(id, "/messages"))
                    .header("x-relay-sig", sig),
            )
            .await?;
        match r.status() {
            StatusCode::OK => {
                let damaged = SyncError::Protocol("the Relay's answer is damaged");
                let text = read_capped(&mut r, FETCH_MAX).await.ok_or(damaged)?;
                let v: serde_json::Value = serde_json::from_slice(&text)
                    .map_err(|_| SyncError::Protocol("the Relay's answer is damaged"))?;
                let first = v["messages"]
                    .as_array()
                    .and_then(|m| m.first())
                    .and_then(|m| m["body"].as_str());
                match first {
                    None => Ok(None),
                    Some(t) => b64::decode(t)
                        .map(Some)
                        .ok_or(SyncError::Protocol("the Relay's answer is damaged")),
                }
            }
            // The offer ended, or was closed.
            StatusCode::GONE => Ok(None),
            _ => Err(Self::failure(r).await),
        }
    }

    async fn close(&self, owner: &DeviceKeys) -> Result<()> {
        let (id, sig) = Self::sign(owner, Op::Close, b"")?;
        let r = self
            .send(
                self.http
                    .delete(self.url(id, ""))
                    .header("x-relay-sig", sig),
            )
            .await?;
        // Closing twice, or after the mailbox ended, is fine.
        match r.status() {
            StatusCode::NO_CONTENT | StatusCode::GONE | StatusCode::NOT_FOUND => Ok(()),
            _ => Err(Self::failure(r).await),
        }
    }
}
