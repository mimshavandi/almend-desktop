//! The part of the Relay's defence that no caller can leave out: every request is counted
//! against its sender's address, and its nonce against that address's share of the replay
//! cache, before its signature is looked at.
//!
//! [`Guard::admit`] (or [`Guard::admit_create`]) counts a request and returns an [`Admitted`].
//! The store's `*_signed` methods and `deliver` take an `Admitted` and nothing else makes
//! one, so a caller can't reach them without having been counted.

use crate::Result;
use crate::limits::Limits;
use crate::rate::{Hashed, RateLimiter, Seen};
use crate::request::NonceCache;
use dn_sync::pairing::MailboxId;
use std::net::IpAddr;

/// A request that has been counted against its sender, for one mailbox.
#[derive(Debug)]
pub struct Admitted {
    pub(crate) address: Hashed,
    pub(crate) group: Hashed,
    pub(crate) mailbox: MailboxId,
    pub(crate) create: bool,
}

pub struct Guard {
    pub(crate) nonces: NonceCache,
    limiter: RateLimiter,
}

impl Guard {
    pub fn new(limits: &Limits, now: u64) -> Result<Self> {
        Ok(Self {
            nonces: NonceCache::with_caps(limits),
            limiter: RateLimiter::new(limits.clone(), now)?,
        })
    }

    /// Counts a request from `address` for `mailbox`. `open` mailboxes have the
    /// per-mailbox limits too.
    pub fn admit(
        &mut self,
        ip: IpAddr,
        mailbox: MailboxId,
        open: bool,
        now: u64,
    ) -> Result<Admitted> {
        let Seen { address, group } = self.limiter.allow(ip, mailbox, open, now)?;
        Ok(Admitted {
            address,
            group,
            mailbox,
            create: false,
        })
    }

    /// Counts a Create: the sender may make only a few mailboxes an hour.
    pub fn admit_create(&mut self, ip: IpAddr, mailbox: MailboxId, now: u64) -> Result<Admitted> {
        let Seen { address, group } = self.limiter.allow_create(ip, mailbox, now)?;
        Ok(Admitted {
            address,
            group,
            mailbox,
            create: true,
        })
    }
}
