//! The hosted Relay's defaults (ADR-0016 §5). A self-hosted Relay changes them.

/// How a mailbox takes deliveries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Anyone with the address (form responses, webhooks, invitations).
    Open,
    /// Open, and it takes one message only (pairing, invitations).
    OneMessage,
    /// Only a sender holding the owner's unexpired grant (sync, approvals).
    Restricted,
}

impl Kind {
    pub(crate) fn code(self) -> i64 {
        match self {
            Kind::Open => 0,
            Kind::OneMessage => 1,
            Kind::Restricted => 2,
        }
    }

    pub(crate) fn from_code(c: i64) -> Option<Self> {
        Some(match c {
            0 => Kind::Open,
            1 => Kind::OneMessage,
            2 => Kind::Restricted,
            _ => return None,
        })
    }

    pub fn is_open(self) -> bool {
        self != Kind::Restricted
    }
}

#[derive(Clone, Debug)]
pub struct Limits {
    pub open_message_bytes: usize,
    pub restricted_message_bytes: usize,
    pub open_messages: u64,
    pub restricted_messages: u64,
    pub open_bytes: u64,
    pub restricted_bytes: u64,
    /// Seconds. The owner may pick 1 to 30 days; the default is 7.
    pub default_ttl: u64,
    pub min_ttl: u64,
    pub max_ttl: u64,
    /// A mailbox nobody fetched from for this long is closed.
    pub idle_secs: u64,
    /// Per sender address and mailbox, open mailboxes.
    pub open_per_minute: u32,
    pub open_per_hour: u32,
    /// Per sender address, all mailboxes.
    pub address_per_hour: u32,
    /// Mailboxes one sender address may create per hour.
    pub creates_per_hour: u32,
    /// Replay-cache slots one sender address may hold at once.
    pub nonces_per_address: u32,
    /// Slots one network block (an IPv6 /48, an IPv4 /24) may hold at once.
    pub nonces_per_group: u32,
    /// The replay cache's size, and the part of it kept for mailboxes that have existed for
    /// `established_secs` (so a flood of new ones can't lock out existing owners).
    pub nonce_cap: usize,
    pub nonce_reserve: usize,
    /// How much of that reserve one network block may hold, so a few blocks can't take it all.
    pub nonce_reserve_per_group: u32,
    pub established_secs: u64,
}

const DAY: u64 = 86_400;
const KIB: usize = 1024;
const MIB: u64 = 1024 * 1024;

impl Default for Limits {
    fn default() -> Self {
        Self {
            open_message_bytes: 64 * KIB,
            restricted_message_bytes: 1024 * KIB,
            open_messages: 1_000,
            restricted_messages: 10_000,
            open_bytes: 10 * MIB,
            restricted_bytes: 256 * MIB,
            default_ttl: 7 * DAY,
            min_ttl: DAY,
            max_ttl: 30 * DAY,
            idle_secs: 90 * DAY,
            open_per_minute: 10,
            open_per_hour: 100,
            address_per_hour: 600,
            creates_per_hour: 20,
            nonces_per_address: 128,
            nonces_per_group: 8_000,
            nonce_cap: 200_000,
            nonce_reserve: 40_000,
            nonce_reserve_per_group: 2_000,
            established_secs: 3_600,
        }
    }
}

impl Limits {
    pub(crate) fn message_bytes(&self, kind: Kind) -> usize {
        if kind.is_open() {
            self.open_message_bytes
        } else {
            self.restricted_message_bytes
        }
    }

    pub(crate) fn messages(&self, kind: Kind) -> u64 {
        if kind.is_open() {
            self.open_messages
        } else {
            self.restricted_messages
        }
    }

    pub(crate) fn bytes(&self, kind: Kind) -> u64 {
        if kind.is_open() {
            self.open_bytes
        } else {
            self.restricted_bytes
        }
    }
}
