//! Rate limits per sender address (ADR-0016 §5), in memory only. An address is kept as a
//! salted hash, and the salt changes every day, so nothing here links one day's senders to
//! the next or survives a restart.

use crate::limits::Limits;
use crate::{RelayError, Result};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use dn_sync::pairing::MailboxId;
use std::collections::{HashMap, VecDeque};

const DAY: u64 = 86_400;
const HOUR: u64 = 3_600;
const MINUTE: u64 = 60;
/// Distinct senders tracked before new ones are refused for the rest of the hour.
const MAX_TRACKED: usize = 200_000;

type Hashed = [u8; 16];

pub struct RateLimiter {
    limits: Limits,
    salt: [u8; 16],
    day: u64,
    per_mailbox: HashMap<(Hashed, MailboxId), VecDeque<u64>>,
    per_address: HashMap<Hashed, VecDeque<u64>>,
}

fn trim(q: &mut VecDeque<u64>, now: u64) {
    while q.front().is_some_and(|t| t + HOUR <= now) {
        q.pop_front();
    }
}

fn within(q: &VecDeque<u64>, now: u64, secs: u64) -> u32 {
    q.iter().filter(|t| **t + secs > now).count() as u32
}

impl RateLimiter {
    pub fn new(limits: Limits, now: u64) -> Result<Self> {
        Ok(Self {
            limits,
            salt: new_salt()?,
            day: now / DAY,
            per_mailbox: HashMap::new(),
            per_address: HashMap::new(),
        })
    }

    fn hashed(&self, address: &[u8]) -> Hashed {
        let mut input = Vec::with_capacity(16 + address.len());
        input.extend_from_slice(&self.salt);
        input.extend_from_slice(address);
        let mut out = [0u8; 16];
        out.copy_from_slice(&digest(&SHA256, &input).as_ref()[..16]);
        out
    }

    /// Counts one delivery from `address` to `mailbox`, or refuses it. `open` mailboxes
    /// have the per-mailbox limits too; every delivery counts toward the per-address one.
    /// A refused request isn't counted.
    pub fn allow(
        &mut self,
        address: &[u8],
        mailbox: MailboxId,
        open: bool,
        now: u64,
    ) -> Result<()> {
        if now / DAY != self.day {
            self.day = now / DAY;
            self.salt = new_salt()?;
            self.per_mailbox.clear();
            self.per_address.clear();
        }
        let who = self.hashed(address);
        if self.per_address.len() >= MAX_TRACKED && !self.per_address.contains_key(&who) {
            return Err(RelayError::RateLimited);
        }
        let addr_q = self.per_address.entry(who).or_default();
        trim(addr_q, now);
        if within(addr_q, now, HOUR) >= self.limits.address_per_hour {
            return Err(RelayError::RateLimited);
        }
        if open {
            let q = self.per_mailbox.entry((who, mailbox)).or_default();
            trim(q, now);
            if within(q, now, MINUTE) >= self.limits.open_per_minute
                || within(q, now, HOUR) >= self.limits.open_per_hour
            {
                return Err(RelayError::RateLimited);
            }
            q.push_back(now);
        }
        // Re-borrow: the map entry above borrowed `self` mutably.
        self.per_address.entry(who).or_default().push_back(now);
        Ok(())
    }
}

fn new_salt() -> Result<[u8; 16]> {
    let mut salt = [0u8; 16];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| RelayError::Invalid("no random numbers"))?;
    Ok(salt)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &[u8] = b"203.0.113.7";
    const M: MailboxId = MailboxId([1; 32]);

    #[test]
    fn open_mailboxes_have_a_minute_and_an_hour_count_per_sender() {
        let mut r = RateLimiter::new(
            Limits {
                open_per_minute: 2,
                open_per_hour: 3,
                ..Limits::default()
            },
            0,
        )
        .unwrap();
        r.allow(A, M, true, 100).unwrap();
        r.allow(A, M, true, 100).unwrap();
        assert!(r.allow(A, M, true, 100).is_err());
        // Another mailbox, or another sender, has its own count.
        r.allow(A, MailboxId([2; 32]), true, 100).unwrap();
        r.allow(b"198.51.100.1", M, true, 100).unwrap();
        // A minute later the minute count has gone; the hour's third is the last.
        r.allow(A, M, true, 161).unwrap();
        assert!(r.allow(A, M, true, 162).is_err());
        r.allow(A, M, true, 100 + HOUR).unwrap();
    }

    #[test]
    fn restricted_deliveries_count_only_per_address() {
        let mut r = RateLimiter::new(
            Limits {
                address_per_hour: 3,
                ..Limits::default()
            },
            0,
        )
        .unwrap();
        for _ in 0..3 {
            r.allow(A, M, false, 10).unwrap();
        }
        assert!(r.allow(A, M, false, 10).is_err());
        r.allow(b"198.51.100.1", M, false, 10).unwrap();
        // An hour later the count has gone.
        r.allow(A, M, false, 10 + HOUR).unwrap();
    }

    #[test]
    fn a_new_day_forgets_everything_and_changes_the_salt() {
        let mut r = RateLimiter::new(Limits::default(), 0).unwrap();
        let before = r.hashed(A);
        r.allow(A, M, true, 10).unwrap();
        r.allow(A, M, true, DAY + 1).unwrap();
        assert_ne!(before, r.hashed(A));
        assert_eq!(r.per_address.len(), 1);
    }
}
