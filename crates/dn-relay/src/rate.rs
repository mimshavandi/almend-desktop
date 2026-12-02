//! Rate limits per sender address (ADR-0016 §5), in memory only. An address is kept as a
//! salted hash, and the salt changes every day, so nothing here links one day's senders to
//! the next or survives a restart.

use crate::limits::Limits;
use crate::{RelayError, Result};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use dn_sync::pairing::MailboxId;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;

const DAY: u64 = 86_400;
const HOUR: u64 = 3_600;
const MINUTE: u64 = 60;
/// Distinct senders tracked at once. Past it, senders with nothing from the last hour are
/// dropped; only if every one is still active are new senders refused.
const MAX_TRACKED: usize = 200_000;
const SWEEP_EVERY: u64 = 60;

/// A sender address as the limiter keeps it: a salted hash, never the address.
pub type Hashed = [u8; 16];

/// A sender as counted: its address, and the larger network block it belongs to (an IPv6
/// /48, an IPv4 /24), both salted hashes.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub address: Hashed,
    pub group: Hashed,
}

/// What the limits count by: a sender (an IPv4 address, or an IPv6 /64, one household
/// rather than 2^64 senders) and its network block (an IPv4 /24, an IPv6 /48). An IPv4
/// address written as IPv6 (`::ffff:a.b.c.d`) is counted as IPv4. Taking the address itself
/// leaves no way to hand over a form the limits don't know.
pub fn prefixes(ip: IpAddr) -> (Vec<u8>, Vec<u8>) {
    match ip.to_canonical() {
        IpAddr::V4(a) => (a.octets().to_vec(), a.octets()[..3].to_vec()),
        IpAddr::V6(a) => (a.octets()[..8].to_vec(), a.octets()[..6].to_vec()),
    }
}

pub struct RateLimiter {
    limits: Limits,
    salt: [u8; 16],
    day: u64,
    /// When the table was last swept, so a full table isn't swept again on every request.
    swept_at: u64,
    per_mailbox: HashMap<(Hashed, MailboxId), VecDeque<u64>>,
    per_address: HashMap<Hashed, VecDeque<u64>>,
    creates: HashMap<Hashed, VecDeque<u64>>,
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
            swept_at: now,
            per_mailbox: HashMap::new(),
            per_address: HashMap::new(),
            creates: HashMap::new(),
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

    /// Counts one request from `address` to `mailbox`, or refuses it. `open` mailboxes
    /// have the per-mailbox limits too; every request counts toward the per-address one.
    /// A refused request isn't counted, and nothing is remembered for it.
    pub fn allow(&mut self, ip: IpAddr, mailbox: MailboxId, open: bool, now: u64) -> Result<Seen> {
        if now / DAY != self.day {
            self.day = now / DAY;
            self.salt = new_salt()?;
            self.per_mailbox.clear();
            self.per_address.clear();
            self.creates.clear();
        }
        let (address, block) = prefixes(ip);
        let who = self.hashed(&address);
        if self.per_address.len() >= MAX_TRACKED && !self.per_address.contains_key(&who) {
            // Sweeping goes through every sender, so it runs at most once a minute.
            if now >= self.swept_at + SWEEP_EVERY {
                self.swept_at = now;
                self.sweep(now);
            }
            if self.per_address.len() >= MAX_TRACKED {
                return Err(RelayError::RateLimited);
            }
        }
        // Look first, record only when every check has passed.
        let address_count = self
            .per_address
            .get(&who)
            .map_or(0, |q| within(q, now, HOUR));
        if address_count >= self.limits.address_per_hour {
            return Err(RelayError::RateLimited);
        }
        if open {
            let (minute, hour) = self
                .per_mailbox
                .get(&(who, mailbox))
                .map_or((0, 0), |q| (within(q, now, MINUTE), within(q, now, HOUR)));
            if minute >= self.limits.open_per_minute || hour >= self.limits.open_per_hour {
                return Err(RelayError::RateLimited);
            }
            let q = self.per_mailbox.entry((who, mailbox)).or_default();
            trim(q, now);
            q.push_back(now);
        }
        let q = self.per_address.entry(who).or_default();
        trim(q, now);
        q.push_back(now);
        Ok(Seen {
            address: who,
            group: self.hashed(&block),
        })
    }

    /// Counts a Create: it is a request like any other, and the sender may make only a few
    /// mailboxes an hour.
    pub fn allow_create(&mut self, ip: IpAddr, mailbox: MailboxId, now: u64) -> Result<Seen> {
        let who = self.hashed(&prefixes(ip).0);
        let made = self.creates.get(&who).map_or(0, |q| within(q, now, HOUR));
        if made >= self.limits.creates_per_hour {
            return Err(RelayError::RateLimited);
        }
        let seen = self.allow(ip, mailbox, false, now)?;
        let q = self.creates.entry(seen.address).or_default();
        trim(q, now);
        q.push_back(now);
        Ok(seen)
    }

    /// Forgets everything older than an hour, and the senders left with nothing.
    fn sweep(&mut self, now: u64) {
        self.per_address.retain(|_, q| {
            trim(q, now);
            !q.is_empty()
        });
        self.per_mailbox.retain(|_, q| {
            trim(q, now);
            !q.is_empty()
        });
        self.creates.retain(|_, q| {
            trim(q, now);
            !q.is_empty()
        });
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

    fn ip(t: &str) -> IpAddr {
        t.parse().unwrap()
    }

    const A: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));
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
        r.allow(ip("198.51.100.1"), M, true, 100).unwrap();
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
        r.allow(ip("198.51.100.1"), M, false, 10).unwrap();
        // An hour later the count has gone.
        r.allow(A, M, false, 10 + HOUR).unwrap();
    }

    #[test]
    fn many_made_up_senders_do_not_lock_out_the_next_hour() {
        let mut r = RateLimiter::new(Limits::default(), 0).unwrap();
        for i in 0..MAX_TRACKED as u64 {
            r.allow(
                IpAddr::V6(std::net::Ipv6Addr::from(u128::from(i) << 64)),
                M,
                false,
                10,
            )
            .unwrap();
        }
        // The table is full of senders from this hour: a new one waits.
        assert!(r.allow(ip("192.0.2.200"), M, false, 11).is_err());
        // An hour later they have all gone quiet, so a new sender gets in.
        r.allow(ip("192.0.2.200"), M, false, 10 + HOUR + 1).unwrap();
        assert_eq!(r.per_address.len(), 1);
    }

    #[test]
    fn a_refused_request_leaves_nothing_behind() {
        let mut r = RateLimiter::new(
            Limits {
                open_per_minute: 0,
                ..Limits::default()
            },
            0,
        )
        .unwrap();
        assert!(r.allow(A, M, true, 10).is_err());
        assert!(r.per_address.is_empty() && r.per_mailbox.is_empty());
    }

    #[test]
    fn a_new_day_forgets_everything_and_changes_the_salt() {
        let mut r = RateLimiter::new(Limits::default(), 0).unwrap();
        let before = r.hashed(&prefixes(A).0);
        r.allow(A, M, true, 10).unwrap();
        r.allow(A, M, true, DAY + 1).unwrap();
        assert_ne!(before, r.hashed(&prefixes(A).0));
        assert_eq!(r.per_address.len(), 1);
    }

    #[test]
    fn an_ipv4_client_written_as_ipv6_is_still_its_own_sender() {
        let (a, _) = prefixes(ip("::ffff:203.0.113.7"));
        let (b, _) = prefixes(ip("::ffff:198.51.100.2"));
        assert_eq!(a, vec![203, 0, 113, 7]);
        assert_ne!(a, b);
        assert_eq!(a, prefixes(ip("203.0.113.7")).0);
    }

    #[test]
    fn ipv6_counts_by_its_64_and_its_block_by_its_48() {
        let (a, ga) = prefixes(ip("2001:db8:1:2:aaaa::1"));
        let (b, gb) = prefixes(ip("2001:db8:1:2:bbbb::9"));
        let (c, gc) = prefixes(ip("2001:db8:1:3::1"));
        let (_, gd) = prefixes(ip("2001:db8:2::1"));
        assert_eq!((a.len(), a == b, a == c), (8, true, false));
        assert!(ga == gb && gb == gc && gc != gd);
        let (_, g4) = prefixes(ip("203.0.113.7"));
        assert_eq!(g4, vec![203, 0, 113]);
    }
}
