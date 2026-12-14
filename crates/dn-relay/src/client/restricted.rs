//! The client side of restricted mailboxes (ADR-0016 §1, Amendments B and C): a device's
//! call mailbox. Pairing uses one-message open mailboxes ([`super::HttpRelay`]'s
//! `PairingRelay`); these are the operations a call mailbox needs on top of them: make one,
//! deliver to another's with a grant, fetch everything with a long poll, acknowledge, close.
//!
//! The mailbox owner's keys here are the **call-mailbox key pair** (Amendment C1), a
//! [`DeviceKeys`] of its own, never the device's identity.

use super::{ERROR_MAX, HttpRelay, now, read_capped};
use crate::limits::Kind;
use crate::request::{DeliveryGrant, Op, SignedRequest};
use crate::store::{Caps, NewMailbox, create_body};
use dn_sync::pairing::{MailboxId, valid_relay_url};
use dn_sync::{DeviceKeys, b64};
use reqwest::{Method, StatusCode};
use std::time::Duration;

/// The most a fetch answer is read to: above a page's 4 MiB of bodies as base64.
/// Pages one `pull` reads: a mailbox that is still not empty is read again at the next pull.
const MAX_PULL_PAGES: usize = 64;
const FETCH_ALL_MAX: usize = 8 * 1024 * 1024; // above a page's 4 MiB of bodies, as base64
/// A long poll may be asked to wait this long (the Relay caps it at 25).
pub const MAX_WAIT_SECS: u64 = 25;

/// Why a call-mailbox operation failed, in the words the person will see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallRelayError {
    /// The mailbox is full: the sender says "Couldn't reach ‹Node›."
    Full,
    /// The message is over the mailbox's size limit.
    TooLarge,
    /// The mailbox is closed, purged or was never made: its owner makes a new one.
    Closed,
    /// The grant, signature or time was refused.
    NotAllowed(String),
    /// The Relay can't be reached or answered something this client can't use.
    Unreachable(String),
    /// The request itself is wrong (a grant for another sender or mailbox, a bad address).
    Invalid(String),
}

impl std::fmt::Display for CallRelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full => f.write_str("The Relay mailbox is full."),
            Self::TooLarge => f.write_str("That message is too large for the Relay mailbox."),
            Self::Closed => f.write_str("The Relay mailbox is closed."),
            Self::NotAllowed(t) | Self::Unreachable(t) | Self::Invalid(t) => f.write_str(t),
        }
    }
}

impl std::error::Error for CallRelayError {}

/// One page of a call mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub messages: Vec<Fetched>,
    /// More are waiting: acknowledge these and fetch again.
    pub more: bool,
}

/// One message of a call mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// The Relay's id for it, which [`HttpRelay::ack`] takes.
    pub id: [u8; 16],
    pub body: Vec<u8>,
}

type Res<T> = std::result::Result<T, CallRelayError>;

fn words(e: impl std::fmt::Display) -> String {
    e.to_string()
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}

async fn failure(mut r: reqwest::Response) -> CallRelayError {
    let status = r.status();
    let text = read_capped(&mut r, ERROR_MAX).await.unwrap_or_default();
    let said = serde_json::from_slice::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v["error"].as_str().map(words))
        .unwrap_or_else(|| format!("The Relay answered {status}."));
    match status {
        StatusCode::INSUFFICIENT_STORAGE => CallRelayError::Full,
        StatusCode::PAYLOAD_TOO_LARGE => CallRelayError::TooLarge,
        StatusCode::GONE | StatusCode::NOT_FOUND => CallRelayError::Closed,
        StatusCode::UNAUTHORIZED => CallRelayError::NotAllowed(said),
        _ => CallRelayError::Unreachable(said),
    }
}

impl HttpRelay {
    /// A client for the Relay a **descriptor** names (Amendment C1): `https` as
    /// [`valid_relay_url`] says, with no exception for a Relay on this machine. A descriptor
    /// whose `relay` fails this is refused, and nothing is sent to it.
    pub fn for_descriptor(relay: &str) -> Res<Self> {
        if !valid_relay_url(relay.trim_end_matches('/')) {
            return Err(CallRelayError::Invalid(
                "the Relay address in that descriptor isn't an https address".into(),
            ));
        }
        Self::new(relay).map_err(|e| CallRelayError::Invalid(words(e)))
    }

    async fn go(&self, req: reqwest::RequestBuilder) -> Res<reqwest::Response> {
        req.send().await.map_err(|e| {
            CallRelayError::Unreachable(format!(
                "Couldn't reach the Relay ({}).",
                words(e.without_url())
            ))
        })
    }

    fn signed(owner: &DeviceKeys, op: Op, body: &[u8]) -> Res<(MailboxId, String)> {
        let id = MailboxId::of(&owner.public());
        let sig = SignedRequest::sign(owner, op, id, body, now())
            .map_err(|e| CallRelayError::Invalid(words(e)))?;
        Ok((id, sig.to_header()))
    }

    /// Makes `owner`'s call mailbox: restricted, so only holders of its grants may deliver.
    /// `ttl` is in seconds, or the Relay's default. `caps` are this mailbox's own limits,
    /// never above the Relay's: a call mailbox asks for 65,584 bytes, 16 messages and 3,600
    /// seconds.
    pub async fn create_restricted(
        &self,
        owner: &DeviceKeys,
        ttl: Option<u64>,
        caps: Caps,
    ) -> Res<()> {
        let new = NewMailbox {
            owner: owner.public(),
            kind: Kind::Restricted,
            ttl,
            expires_at: None,
            caps,
        };
        let (id, sig) = Self::signed(owner, Op::Create, &create_body(&new))?;
        let body = serde_json::json!({
            "kind": "restricted", "ttl": ttl, "expires_at": null,
            "max_message": caps.max_message, "max_messages": caps.max_messages,
            "ed25519": b64::encode(&owner.public().ed25519),
            "x25519": b64::encode(&owner.public().x25519),
        });
        let r = self
            .go(self
                .http
                .request(Method::PUT, self.url(id, ""))
                .header("x-relay-sig", sig)
                .header("content-type", "application/json")
                .body(body.to_string()))
            .await?;
        if r.status() == StatusCode::CREATED {
            Ok(())
        } else {
            Err(failure(r).await)
        }
    }

    /// Delivers `sealed` to `mailbox` as `sender`, with the grant its owner issued for
    /// `sender`'s identity key. A grant for another sender or mailbox is refused here, before
    /// anything is sent.
    pub async fn deliver_granted(
        &self,
        mailbox: MailboxId,
        sender: &DeviceKeys,
        grant: &DeliveryGrant,
        sealed: &[u8],
    ) -> Res<()> {
        if grant.mailbox != mailbox || grant.sender != sender.public().ed25519 {
            return Err(CallRelayError::Invalid(
                "that grant isn't for this mailbox and this device".into(),
            ));
        }
        let sig = SignedRequest::sign(sender, Op::Deliver, mailbox, sealed, now())
            .map_err(|e| CallRelayError::Invalid(words(e)))?;
        let r = self
            .go(self
                .http
                .post(self.url(mailbox, "/messages"))
                .header("x-relay-grant", grant.to_text())
                .header("x-relay-sig", sig.to_header())
                .body(sealed.to_vec()))
            .await?;
        if r.status() == StatusCode::CREATED {
            Ok(())
        } else {
            Err(failure(r).await)
        }
    }

    /// Handles everything in `owner`'s mailbox, oldest first, a page at a time: fetch, call
    /// `handle` on each message, acknowledge the ones it returns `true` for, and fetch again
    /// while the Relay says there is `more`. Waits up to `wait_secs` (at most 25) if the
    /// mailbox is empty. A message `handle` returns `false` for isn't acknowledged and comes
    /// again at the next pull. Returns how many were handled.
    pub async fn pull(
        &self,
        owner: &DeviceKeys,
        wait_secs: u64,
        mut handle: impl FnMut(&Fetched) -> bool,
    ) -> Res<usize> {
        let mut handled = 0;
        let mut wait = wait_secs;
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_PULL_PAGES {
            let page = self.fetch_page(owner, wait).await?;
            // An empty page ends it, whatever `more` says; so does a message already seen in
            // this pull (a Relay that replays what was acknowledged), which is not handled
            // again.
            if page.messages.is_empty() || page.messages.iter().any(|m| !seen.insert(m.id)) {
                return Ok(handled);
            }
            let done: Vec<[u8; 16]> = page
                .messages
                .iter()
                .filter(|m| handle(m))
                .map(|m| m.id)
                .collect();
            handled += done.len();
            if !done.is_empty() {
                self.ack(owner, &done).await?;
            }
            // Only a page that was fully handled can be followed by the next: otherwise the
            // same messages would come again at once.
            if !page.more || done.len() != page.messages.len() {
                return Ok(handled);
            }
            wait = 0;
        }
        Ok(handled)
    }

    /// One page of `owner`'s mailbox, oldest first, waiting up to `wait_secs` (at most 25)
    /// if it is empty. A page holds about 4 MiB at most; `more` says to acknowledge and fetch
    /// again. Nothing is deleted: acknowledge with [`HttpRelay::ack`] once a message is
    /// handled.
    pub async fn fetch_page(&self, owner: &DeviceKeys, wait_secs: u64) -> Res<Page> {
        let wait = wait_secs.min(MAX_WAIT_SECS);
        let (id, sig) = Self::signed(owner, Op::Fetch, b"")?;
        let mut r = self
            .go(self
                .http
                .get(self.url(id, &format!("/messages?wait={wait}")))
                .header("x-relay-sig", sig)
                .timeout(Duration::from_secs(wait + 10)))
            .await?;
        if r.status() != StatusCode::OK {
            return Err(failure(r).await);
        }
        let damaged = || CallRelayError::Unreachable("The Relay's answer is damaged.".into());
        let text = read_capped(&mut r, FETCH_ALL_MAX)
            .await
            .ok_or_else(damaged)?;
        let v: serde_json::Value = serde_json::from_slice(&text).map_err(|_| damaged())?;
        let more = v["more"].as_bool().ok_or_else(damaged)?;
        let messages = v["messages"]
            .as_array()
            .ok_or_else(damaged)?
            .iter()
            .map(|m| {
                Ok(Fetched {
                    id: m["id"]
                        .as_str()
                        .and_then(b64::decode_array::<16>)
                        .ok_or_else(damaged)?,
                    body: m["body"]
                        .as_str()
                        .and_then(b64::decode)
                        .ok_or_else(damaged)?,
                })
            })
            .collect::<Res<Vec<_>>>()?;
        Ok(Page { messages, more })
    }

    /// Deletes the named messages once they are handled, in requests of at most 1,000.
    pub async fn ack(&self, owner: &DeviceKeys, ids: &[[u8; 16]]) -> Res<()> {
        for chunk in ids.chunks(crate::store::MAX_ACK_IDS) {
            self.ack_chunk(owner, chunk).await?;
        }
        Ok(())
    }

    async fn ack_chunk(&self, owner: &DeviceKeys, ids: &[[u8; 16]]) -> Res<()> {
        let (id, sig) = Self::signed(owner, Op::Ack, &ids.concat())?;
        let body =
            serde_json::json!({ "ids": ids.iter().map(|i| b64::encode(i)).collect::<Vec<_>>() });
        let r = self
            .go(self
                .http
                .post(self.url(id, "/ack"))
                .header("x-relay-sig", sig)
                .header("content-type", "application/json")
                .body(body.to_string()))
            .await?;
        if r.status().is_success() {
            Ok(())
        } else {
            Err(failure(r).await)
        }
    }

    /// Closes `owner`'s mailbox, and says whether the Relay **confirmed** it: `Ok` only when
    /// it did (or the mailbox was already gone), so the caller retries until it is (C5).
    pub async fn close_confirmed(&self, owner: &DeviceKeys) -> Res<()> {
        let (id, sig) = Self::signed(owner, Op::Close, b"")?;
        let r = self
            .go(self
                .http
                .delete(self.url(id, ""))
                .header("x-relay-sig", sig))
            .await?;
        match r.status() {
            StatusCode::NO_CONTENT | StatusCode::GONE | StatusCode::NOT_FOUND => Ok(()),
            _ => Err(failure(r).await),
        }
    }
}
