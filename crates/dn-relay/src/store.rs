//! Mailboxes and messages in SQLite (ADR-0016 §1, §5, §6). The tables hold ciphertext, a
//! random message id, its size and when it arrived, and per-mailbox limits. Nothing else:
//! no sender, no address.

use crate::guard::{Admitted, Guard};
use crate::limits::{Kind, Limits};
use crate::request::{DeliveryGrant, Op, SignedRequest, Slot};
use crate::{RelayError, Result};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use dn_sync::PublicIdentity;
use dn_sync::pairing::MailboxId;
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) const MIGRATION: &str = "
CREATE TABLE relay_mailbox (
    id BLOB PRIMARY KEY,
    owner_ed25519 BLOB NOT NULL,
    kind INTEGER NOT NULL,
    ttl_secs INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER,
    last_fetch INTEGER NOT NULL,
    closed_at INTEGER,
    delivered INTEGER NOT NULL DEFAULT 0
);
-- An id that has existed never comes back, so nobody can re-create a closed or purged mailbox.
CREATE TABLE relay_tombstone (id BLOB PRIMARY KEY);
CREATE TABLE relay_message (
    id BLOB PRIMARY KEY,
    mailbox BLOB NOT NULL,
    body BLOB NOT NULL,
    size INTEGER NOT NULL,
    arrived_at INTEGER NOT NULL
);
CREATE INDEX relay_message_mailbox ON relay_message(mailbox, arrived_at);
";

pub(crate) const MIGRATION_CAPS: &str = "
ALTER TABLE relay_mailbox ADD COLUMN max_message INTEGER;
ALTER TABLE relay_mailbox ADD COLUMN max_messages INTEGER;
";

/// A closed mailbox keeps its row this long, so a late delivery still hears "closed".
const CLOSED_KEEP_SECS: u64 = 30 * 86_400;

/// What a `Create` request asks for. Its signature covers all of it.
#[derive(Clone, Copy, Debug)]
pub struct NewMailbox {
    /// The owner's public keys; the mailbox's id is made from them.
    pub owner: PublicIdentity,
    pub kind: Kind,
    /// Seconds a message is kept; the Relay's default when `None`.
    pub ttl: Option<u64>,
    /// Unix seconds when the mailbox ends by itself (a pairing offer's).
    pub expires_at: Option<u64>,
    /// Its own limits, for a restricted mailbox; the Relay's own when not set.
    pub caps: Caps,
}

/// A restricted mailbox's own limits, set at create and signed in the owner's request. Never
/// above the Relay's own, and a delivery past either is refused: nothing already there is
/// evicted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    /// The most bytes one message may be.
    pub max_message: Option<u64>,
    /// The most messages held at once.
    pub max_messages: Option<u64>,
}

/// The shortest message lifetime a restricted mailbox may ask for (a call mailbox keeps
/// its messages an hour).
pub const MIN_RESTRICTED_TTL: u64 = 60;

/// The body a `Create` request signs.
pub fn create_body(m: &NewMailbox) -> Vec<u8> {
    let mut v = vec![m.kind.code() as u8];
    for t in [m.ttl, m.expires_at, m.caps.max_message, m.caps.max_messages] {
        v.push(u8::from(t.is_some()));
        v.extend_from_slice(&t.unwrap_or(0).to_be_bytes());
    }
    v
}

/// Proof that a signed fetch checked. Only [`Store::authorize_fetch`] makes one.
#[derive(Debug)]
pub struct FetchTicket(MailboxId);

/// Most message ids one acknowledgement may name.
pub const MAX_ACK_IDS: usize = 1_000;

/// The request was counted for this mailbox, and as a Create or not.
fn counted(adm: &Admitted, mailbox: &MailboxId, create: bool) -> Result<()> {
    if adm.mailbox != *mailbox || adm.create != create {
        return Err(RelayError::Invalid(
            "the request wasn't counted for this mailbox",
        ));
    }
    Ok(())
}

pub type MessageId = [u8; 16];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: MessageId,
    pub body: Vec<u8>,
    pub arrived_at: u64,
}

/// What the owner sees of a mailbox, so a full one is never a silent loss (ADR-0016 §5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    pub messages: u64,
    pub bytes: u64,
    pub refusing: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Purged {
    pub messages: usize,
    pub mailboxes: usize,
}

/// Who delivers.
pub enum Sender<'a> {
    /// Anyone with the address; only an open mailbox takes this.
    Anyone,
    /// A device with the owner's grant, signing the delivery itself.
    Granted {
        grant: &'a DeliveryGrant,
        request: &'a SignedRequest,
    },
}

struct Row {
    owner: [u8; 32],
    kind: Kind,
    ttl: u64,
    closed: bool,
    delivered: bool,
    created_at: u64,
    caps: Caps,
}

pub struct Store<'a> {
    conn: &'a Connection,
    limits: &'a Limits,
}

fn new_message_id() -> Result<MessageId> {
    let mut id = [0u8; 16];
    SystemRandom::new()
        .fill(&mut id)
        .map_err(|_| RelayError::Invalid("no random numbers"))?;
    Ok(id)
}

impl<'a> Store<'a> {
    pub fn new(conn: &'a Connection, limits: &'a Limits) -> Self {
        Self { conn, limits }
    }

    fn row(&self, id: &MailboxId, now: u64) -> Result<Row> {
        let r = self
            .conn
            .query_row(
                "SELECT owner_ed25519, kind, ttl_secs, expires_at, closed_at, delivered, created_at,
                        max_message, max_messages
                 FROM relay_mailbox WHERE id = ?1",
                [&id.0[..]],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, Option<i64>>(7)?,
                        r.get::<_, Option<i64>>(8)?,
                    ))
                },
            )
            .optional()?;
        let Some(r) = r else {
            let gone = self
                .conn
                .query_row(
                    "SELECT 1 FROM relay_tombstone WHERE id = ?1",
                    [&id.0[..]],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            return Err(if gone {
                RelayError::Closed
            } else {
                RelayError::NoMailbox
            });
        };
        let owner: [u8; 32] =
            r.0.try_into()
                .map_err(|_| RelayError::Invalid("stored key"))?;
        let kind = Kind::from_code(r.1).ok_or(RelayError::Invalid("stored kind"))?;
        let expires_at = r.3.map(|t| t as u64);
        let closed = r.4.is_some() || expires_at.is_some_and(|t| t <= now);
        Ok(Row {
            owner,
            kind,
            ttl: r.2 as u64,
            closed,
            delivered: r.5 != 0,
            created_at: r.6 as u64,
            caps: Caps {
                max_message: r.7.map(|v| v as u64),
                max_messages: r.8.map(|v| v as u64),
            },
        })
    }

    /// The settings a Create may ask for, checked before anything is spent on the request.
    /// Returns the message lifetime to use.
    fn validate_new(
        &self,
        kind: Kind,
        ttl: Option<u64>,
        expires_at: Option<u64>,
        caps: Caps,
        now: u64,
    ) -> Result<u64> {
        if kind != Kind::Restricted && caps != Caps::default() {
            return Err(RelayError::Invalid(
                "only a restricted mailbox has its own limits",
            ));
        }
        let within = |v: Option<u64>, most: u64| v.is_none_or(|v| v >= 1 && v <= most);
        if !within(
            caps.max_message,
            self.limits.restricted_message_bytes as u64,
        ) || !within(caps.max_messages, self.limits.restricted_messages)
        {
            return Err(RelayError::Invalid("the mailbox's limits are out of range"));
        }
        if kind == Kind::OneMessage && expires_at.is_none() {
            return Err(RelayError::Invalid(
                "a one-message mailbox needs an end time",
            ));
        }
        let ttl = ttl.unwrap_or(self.limits.default_ttl);
        let floor = if kind == Kind::Restricted {
            MIN_RESTRICTED_TTL
        } else {
            self.limits.min_ttl
        };
        if ttl < floor || ttl > self.limits.max_ttl {
            return Err(RelayError::Invalid("the message lifetime is out of range"));
        }
        if expires_at.is_some_and(|t| t <= now) {
            return Err(RelayError::Invalid("the mailbox would already be gone"));
        }
        Ok(ttl)
    }

    /// Whether this id has a mailbox, or had one.
    fn taken(&self, id: &MailboxId) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM relay_mailbox WHERE id = ?1 UNION SELECT 1 FROM relay_tombstone WHERE id = ?1",
                [&id.0[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Creates a mailbox. Its id is the hash of both of the owner's public keys (ADR-0016
    /// §1), and the request that asked for it is signed with the Ed25519 one, so nobody can
    /// create a mailbox in another owner's name: with a different Ed25519 key the id is a
    /// different one. An id that has existed (closed, ended or idle) is remembered and
    /// never made again. `ttl` is seconds, within the Relay's range; `expires_at` ends the
    /// mailbox itself (a pairing offer's) and is required for a one-message mailbox.
    #[cfg(test)]
    fn create(
        &self,
        owner: &PublicIdentity,
        kind: Kind,
        ttl: Option<u64>,
        expires_at: Option<u64>,
        now: u64,
    ) -> Result<MailboxId> {
        self.create_with_caps(owner, kind, ttl, expires_at, Caps::default(), now)
    }

    fn create_with_caps(
        &self,
        owner: &PublicIdentity,
        kind: Kind,
        ttl: Option<u64>,
        expires_at: Option<u64>,
        caps: Caps,
        now: u64,
    ) -> Result<MailboxId> {
        let id = MailboxId::of(owner);
        let ttl = self.validate_new(kind, ttl, expires_at, caps, now)?;
        if self
            .conn
            .query_row(
                "SELECT 1 FROM relay_tombstone WHERE id = ?1",
                [&id.0[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
        {
            return Err(RelayError::Exists);
        }
        let made = self.conn.execute(
            "INSERT OR IGNORE INTO relay_mailbox
             (id, owner_ed25519, kind, ttl_secs, created_at, expires_at, last_fetch,
              max_message, max_messages)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?5, ?7, ?8)",
            params![
                &id.0[..],
                &owner.ed25519[..],
                kind.code(),
                ttl as i64,
                now as i64,
                expires_at.map(|t| t as i64),
                caps.max_message.map(|v| v as i64),
                caps.max_messages.map(|v| v as i64)
            ],
        )?;
        if made == 0 {
            return Err(RelayError::Exists);
        }
        Ok(id)
    }

    /// Checks `req` is `op` for `id`, made by the mailbox's owner, over `body`.
    fn owner_request(
        &self,
        req: &SignedRequest,
        op: Op,
        body: &[u8],
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<()> {
        let id = &req.mailbox;
        if req.op != op {
            return Err(RelayError::BadSignature);
        }
        counted(&adm, id, false)?;
        let row = self.row(id, now)?;
        if row.closed {
            return Err(RelayError::Closed);
        }
        let slot = self.slot(&adm, &row, now);
        req.check(&row.owner, body, now, &mut guard.nonces, slot)
    }

    /// Where a request's replay-cache slot is charged. Requests for a mailbox that has
    /// existed a while may use the part of the cache kept back for them.
    fn slot(&self, adm: &Admitted, row: &Row, now: u64) -> Slot {
        Slot {
            address: adm.address,
            group: adm.group,
            established: row.created_at + self.limits.established_secs <= now,
        }
    }

    /// Creates a mailbox for `new.owner` on a `Create` request signed by the owner's Ed25519
    /// key over exactly these settings.
    pub fn create_signed(
        &self,
        req: &SignedRequest,
        new: &NewMailbox,
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<MailboxId> {
        let owner = &new.owner;
        let id = MailboxId::of(owner);
        if req.op != Op::Create || req.mailbox != id {
            return Err(RelayError::BadSignature);
        }
        counted(&adm, &id, true)?;
        // Everything that can be refused without the signature is refused first, so a Create
        // that was never going to work doesn't use up a slot in the replay cache.
        self.validate_new(new.kind, new.ttl, new.expires_at, new.caps, now)?;
        if self.taken(&id)? {
            return Err(RelayError::Exists);
        }
        let slot = Slot {
            address: adm.address,
            group: adm.group,
            established: false,
        };
        req.check(
            &owner.ed25519,
            &create_body(new),
            now,
            &mut guard.nonces,
            slot,
        )?;
        self.create_with_caps(owner, new.kind, new.ttl, new.expires_at, new.caps, now)
    }

    pub fn fetch_signed(
        &self,
        req: &SignedRequest,
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<Vec<Message>> {
        let ticket = self.authorize_fetch(req, now, adm, guard)?;
        self.fetch_ticket(&ticket, now)
    }

    /// Checks a signed fetch once and returns a ticket, so a long poll can look again
    /// without a second signature (a signature works once).
    pub fn authorize_fetch(
        &self,
        req: &SignedRequest,
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<FetchTicket> {
        self.owner_request(req, Op::Fetch, b"", now, adm, guard)?;
        Ok(FetchTicket(req.mailbox))
    }

    pub fn fetch_ticket(&self, ticket: &FetchTicket, now: u64) -> Result<Vec<Message>> {
        self.fetch(&ticket.0, now)
    }

    /// Whether anyone with the address may deliver (for the sender's rate limit).
    pub fn is_open(&self, id: &MailboxId, now: u64) -> Result<bool> {
        Ok(self.row(id, now)?.kind.is_open())
    }

    /// The signed body is the ids, 16 bytes each, in the order sent.
    pub fn ack_signed(
        &self,
        req: &SignedRequest,
        ids: &[MessageId],
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<usize> {
        if ids.len() > MAX_ACK_IDS {
            return Err(RelayError::Invalid("too many message ids in one request"));
        }
        self.owner_request(req, Op::Ack, &ids.concat(), now, adm, guard)?;
        self.ack(&req.mailbox, ids, now)
    }

    pub fn close_signed(
        &self,
        req: &SignedRequest,
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<()> {
        // Closing twice is fine, so a closed mailbox still answers its owner.
        let row = self.row(&req.mailbox, now)?;
        if req.op != Op::Close {
            return Err(RelayError::BadSignature);
        }
        counted(&adm, &req.mailbox, false)?;
        let slot = self.slot(&adm, &row, now);
        req.check(&row.owner, b"", now, &mut guard.nonces, slot)?;
        self.close(&req.mailbox, now)
    }

    pub fn stats_signed(
        &self,
        req: &SignedRequest,
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<Stats> {
        let row = self.row(&req.mailbox, now)?;
        if req.op != Op::Stats {
            return Err(RelayError::BadSignature);
        }
        counted(&adm, &req.mailbox, false)?;
        let slot = self.slot(&adm, &row, now);
        req.check(&row.owner, b"", now, &mut guard.nonces, slot)?;
        self.stats(&req.mailbox, now)
    }

    /// Delivers `body`, for a request that has been counted against its sender.
    pub fn deliver(
        &self,
        id: &MailboxId,
        body: &[u8],
        sender: Sender<'_>,
        now: u64,
        adm: Admitted,
        guard: &mut Guard,
    ) -> Result<()> {
        counted(&adm, id, false)?;
        let row = self.row(id, now)?;
        if row.closed {
            return Err(RelayError::Closed);
        }
        // Refuse what can be refused before the signature is checked, so a delivery that
        // can't be stored doesn't use a slot in the replay cache.
        if row.kind == Kind::Restricted && !matches!(sender, Sender::Granted { .. }) {
            return Err(RelayError::NoGrant);
        }
        let max_message = row
            .caps
            .max_message
            .unwrap_or(u64::MAX)
            .min(self.limits.message_bytes(row.kind) as u64);
        if body.is_empty() || body.len() as u64 > max_message {
            return Err(RelayError::TooLarge);
        }
        let (count, bytes) = self.totals(id, now, row.ttl)?;
        // A one-message mailbox latches on its first delivery: acknowledging or expiry
        // doesn't open it again.
        if row.kind == Kind::OneMessage && (row.delivered || count > 0) {
            return Err(RelayError::Full);
        }
        let cap = row
            .caps
            .max_messages
            .unwrap_or(u64::MAX)
            .min(self.limits.messages(row.kind));
        if count >= cap || bytes + body.len() as u64 > self.limits.bytes(row.kind) {
            return Err(RelayError::Full);
        }
        if let (Kind::Restricted, Sender::Granted { grant, request }) = (row.kind, sender) {
            grant.check(&row.owner, id, now)?;
            if request.op != Op::Deliver || request.mailbox != *id {
                return Err(RelayError::BadSignature);
            }
            let slot = self.slot(&adm, &row, now);
            request.check(&grant.sender, body, now, &mut guard.nonces, slot)?;
        }
        self.conn.execute(
            "INSERT INTO relay_message (id, mailbox, body, size, arrived_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                &new_message_id()?[..],
                &id.0[..],
                body,
                body.len() as i64,
                now as i64
            ],
        )?;
        self.conn.execute(
            "UPDATE relay_mailbox SET delivered = 1 WHERE id = ?1",
            [&id.0[..]],
        )?;
        Ok(())
    }

    fn totals(&self, id: &MailboxId, now: u64, ttl: u64) -> Result<(u64, u64)> {
        let (c, b): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM relay_message
             WHERE mailbox = ?1 AND arrived_at + ?2 > ?3",
            params![&id.0[..], ttl as i64, now as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((c as u64, b as u64))
    }

    /// The mailbox's messages, oldest first. Messages stay until acknowledged.
    fn fetch(&self, id: &MailboxId, now: u64) -> Result<Vec<Message>> {
        let row = self.row(id, now)?;
        if row.closed {
            return Err(RelayError::Closed);
        }
        self.conn.execute(
            "UPDATE relay_mailbox SET last_fetch = ?2 WHERE id = ?1",
            params![&id.0[..], now as i64],
        )?;
        let mut st = self.conn.prepare(
            "SELECT id, body, arrived_at FROM relay_message
             WHERE mailbox = ?1 AND arrived_at + ?2 > ?3 ORDER BY arrived_at, rowid",
        )?;
        let rows = st.query_map(params![&id.0[..], row.ttl as i64, now as i64], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for r in rows {
            let (mid, body, at) = r?;
            out.push(Message {
                id: mid
                    .try_into()
                    .map_err(|_| RelayError::Invalid("stored message id"))?,
                body,
                arrived_at: at as u64,
            });
        }
        Ok(out)
    }

    /// Deletes the acknowledged messages at once. Returns how many there were.
    fn ack(&self, id: &MailboxId, ids: &[MessageId], now: u64) -> Result<usize> {
        if self.row(id, now)?.closed {
            return Err(RelayError::Closed);
        }
        let mut n = 0;
        for m in ids {
            n += self.conn.execute(
                "DELETE FROM relay_message WHERE mailbox = ?1 AND id = ?2",
                params![&id.0[..], &m[..]],
            )?;
        }
        Ok(n)
    }

    /// Closes the mailbox and deletes everything in it. Closing twice is fine.
    fn close(&self, id: &MailboxId, now: u64) -> Result<()> {
        self.row(id, now)?;
        self.conn
            .execute("DELETE FROM relay_message WHERE mailbox = ?1", [&id.0[..]])?;
        self.conn.execute(
            "UPDATE relay_mailbox SET closed_at = COALESCE(closed_at, ?2) WHERE id = ?1",
            params![&id.0[..], now as i64],
        )?;
        Ok(())
    }

    fn stats(&self, id: &MailboxId, now: u64) -> Result<Stats> {
        let row = self.row(id, now)?;
        let (messages, bytes) = self.totals(id, now, row.ttl)?;
        let cap = row
            .caps
            .max_messages
            .unwrap_or(u64::MAX)
            .min(self.limits.messages(row.kind));
        Ok(Stats {
            messages,
            bytes,
            refusing: row.closed
                || (row.kind == Kind::OneMessage && row.delivered)
                || messages >= cap
                || bytes >= self.limits.bytes(row.kind),
        })
    }

    /// Removes what has run out: messages past their mailbox's TTL, mailboxes past their
    /// own end or idle for the limit (with their messages), and old closed rows. Run it
    /// on a timer.
    pub fn purge(&self, now: u64) -> Result<Purged> {
        let n = now as i64;
        let gone = "closed_at IS NULL AND (expires_at <= ?1 OR last_fetch + ?2 <= ?1)";
        self.conn.execute(
            &format!(
                "INSERT OR IGNORE INTO relay_tombstone SELECT id FROM relay_mailbox WHERE {gone}"
            ),
            params![n, self.limits.idle_secs as i64],
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO relay_tombstone SELECT id FROM relay_mailbox
             WHERE closed_at IS NOT NULL AND closed_at + ?2 <= ?1",
            params![n, CLOSED_KEEP_SECS as i64],
        )?;
        let messages = self.conn.execute(
            "DELETE FROM relay_message WHERE mailbox IN (SELECT id FROM relay_mailbox)
             AND arrived_at + (SELECT ttl_secs FROM relay_mailbox m WHERE m.id = mailbox) <= ?1",
            [n],
        )?;
        let mut messages = messages;
        messages += self.conn.execute(
            &format!(
                "DELETE FROM relay_message WHERE mailbox IN
                 (SELECT id FROM relay_mailbox WHERE {gone})"
            ),
            params![n, self.limits.idle_secs as i64],
        )?;
        let mut mailboxes = self.conn.execute(
            &format!("DELETE FROM relay_mailbox WHERE {gone}"),
            params![n, self.limits.idle_secs as i64],
        )?;
        mailboxes += self.conn.execute(
            "DELETE FROM relay_mailbox WHERE closed_at IS NOT NULL AND closed_at + ?2 <= ?1",
            params![n, CLOSED_KEEP_SECS as i64],
        )?;
        Ok(Purged {
            messages,
            mailboxes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_sync::DeviceKeys;

    /// The test's sender address.
    const ME: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 9));

    fn ip(t: &str) -> std::net::IpAddr {
        t.parse().unwrap()
    }

    /// An IPv6 address whose /64 is these 8 bytes.
    fn v6(prefix: [u8; 8]) -> std::net::IpAddr {
        let mut b = [0u8; 16];
        b[..8].copy_from_slice(&prefix);
        std::net::IpAddr::V6(std::net::Ipv6Addr::from(b))
    }

    fn dt(
        s: &Store<'_>,
        id: &MailboxId,
        body: &[u8],
        sender: Sender<'_>,
        now: u64,
        g: &mut Guard,
    ) -> Result<()> {
        let open = s.is_open(id, now)?;
        let adm = g.admit(ME, *id, open, now)?;
        s.deliver(id, body, sender, now, adm, g)
    }

    fn cs(
        s: &Store<'_>,
        req: &SignedRequest,
        owner: &PublicIdentity,
        new: &NewMailbox,
        now: u64,
        g: &mut Guard,
    ) -> Result<MailboxId> {
        let adm = g.admit_create(ME, req.mailbox, now)?;
        s.create_signed(
            req,
            &NewMailbox {
                owner: *owner,
                ..*new
            },
            now,
            adm,
            g,
        )
    }

    fn fetch_t(
        s: &Store<'_>,
        req: &SignedRequest,
        now: u64,
        g: &mut Guard,
    ) -> Result<Vec<Message>> {
        let adm = g.admit(ME, req.mailbox, false, now)?;
        s.fetch_signed(req, now, adm, g)
    }

    fn ack_t(
        s: &Store<'_>,
        req: &SignedRequest,
        ids: &[MessageId],
        now: u64,
        g: &mut Guard,
    ) -> Result<usize> {
        let adm = g.admit(ME, req.mailbox, false, now)?;
        s.ack_signed(req, ids, now, adm, g)
    }

    fn close_t(s: &Store<'_>, req: &SignedRequest, now: u64, g: &mut Guard) -> Result<()> {
        let adm = g.admit(ME, req.mailbox, false, now)?;
        s.close_signed(req, now, adm, g)
    }

    fn stats_t(s: &Store<'_>, req: &SignedRequest, now: u64, g: &mut Guard) -> Result<Stats> {
        let adm = g.admit(ME, req.mailbox, false, now)?;
        s.stats_signed(req, now, adm, g)
    }

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        dn_store::migrate::run_migrations(&mut c, &[crate::migration_set()]).unwrap();
        c
    }

    fn keys() -> DeviceKeys {
        DeviceKeys::generate().unwrap()
    }

    #[test]
    fn an_open_mailbox_takes_deliveries_until_acknowledged() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let id = s
            .create(&owner.public(), Kind::Open, None, None, 100)
            .unwrap();
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        dt(&s, &id, b"one", Sender::Anyone, 110, &mut n).unwrap();
        dt(&s, &id, b"two", Sender::Anyone, 120, &mut n).unwrap();
        let got = s.fetch(&id, 130).unwrap();
        assert_eq!(
            got.iter().map(|m| m.body.clone()).collect::<Vec<_>>(),
            vec![b"one".to_vec(), b"two".to_vec()]
        );
        // Fetching doesn't delete; acknowledging does, at once.
        assert_eq!(s.fetch(&id, 131).unwrap().len(), 2);
        assert_eq!(s.ack(&id, &[got[0].id], 132).unwrap(), 1);
        assert_eq!(s.fetch(&id, 133).unwrap().len(), 1);
        assert_eq!(s.ack(&id, &[got[0].id], 134).unwrap(), 0);
    }

    #[test]
    fn the_id_follows_the_key_and_exists_once() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let id = s
            .create(&owner.public(), Kind::Open, None, None, 100)
            .unwrap();
        assert_eq!(id, MailboxId::of(&owner.public()));
        assert!(matches!(
            s.create(&owner.public(), Kind::Open, None, None, 101),
            Err(RelayError::Exists)
        ));
        assert!(matches!(
            s.create(&keys().public(), Kind::Open, Some(5), None, 101),
            Err(RelayError::Invalid(_))
        ));
        assert!(matches!(
            s.create(&keys().public(), Kind::Open, Some(31 * 86_400), None, 101),
            Err(RelayError::Invalid(_))
        ));
    }

    #[test]
    fn a_one_message_mailbox_takes_one_message_then_refuses() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let id = s
            .create(&keys().public(), Kind::OneMessage, None, Some(700), 100)
            .unwrap();
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        dt(&s, &id, b"hello", Sender::Anyone, 110, &mut n).unwrap();
        assert!(matches!(
            dt(&s, &id, b"again", Sender::Anyone, 111, &mut n),
            Err(RelayError::Full)
        ));
        assert_eq!(s.fetch(&id, 112).unwrap().len(), 1);
        assert!(s.stats(&id, 112).unwrap().refusing);
        // It ends at its own time.
        assert!(matches!(s.fetch(&id, 700), Err(RelayError::Closed)));
        assert_eq!(
            s.purge(700).unwrap(),
            Purged {
                messages: 1,
                mailboxes: 1
            }
        );
        assert!(matches!(s.fetch(&id, 701), Err(RelayError::Closed)));
    }

    #[test]
    fn closing_deletes_everything_and_later_deliveries_hear_closed() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let id = s
            .create(&keys().public(), Kind::Open, None, None, 100)
            .unwrap();
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        dt(&s, &id, b"x", Sender::Anyone, 101, &mut n).unwrap();
        s.close(&id, 102).unwrap();
        s.close(&id, 103).unwrap();
        let left: i64 = c
            .query_row("SELECT COUNT(*) FROM relay_message", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        for r in [
            dt(&s, &id, b"y", Sender::Anyone, 104, &mut n),
            s.fetch(&id, 104).map(|_| ()),
        ] {
            assert!(matches!(r, Err(RelayError::Closed)));
        }
        assert_eq!(RelayError::Closed.to_string(), "This mailbox is closed.");
        // The closed row is forgotten after 30 days.
        s.purge(102 + 30 * 86_400).unwrap();
        assert!(matches!(s.fetch(&id, 5_000_000), Err(RelayError::Closed)));
    }

    #[test]
    fn size_count_and_byte_limits_refuse_instead_of_losing() {
        let c = db();
        let l = Limits {
            open_message_bytes: 8,
            open_messages: 2,
            open_bytes: 10,
            ..Limits::default()
        };
        let s = Store::new(&c, &l);
        let id = s
            .create(&keys().public(), Kind::Open, None, None, 100)
            .unwrap();
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        assert!(matches!(
            dt(&s, &id, b"123456789", Sender::Anyone, 101, &mut n),
            Err(RelayError::TooLarge)
        ));
        assert!(matches!(
            dt(&s, &id, b"", Sender::Anyone, 101, &mut n),
            Err(RelayError::TooLarge)
        ));
        dt(&s, &id, b"12345678", Sender::Anyone, 101, &mut n).unwrap();
        assert!(matches!(
            dt(&s, &id, b"123", Sender::Anyone, 102, &mut n),
            Err(RelayError::Full)
        ));
        let one = s.fetch(&id, 103).unwrap();
        s.ack(&id, &[one[0].id], 103).unwrap();
        dt(&s, &id, b"123", Sender::Anyone, 104, &mut n).unwrap();
        dt(&s, &id, b"456", Sender::Anyone, 105, &mut n).unwrap();
        assert!(matches!(
            dt(&s, &id, b"7", Sender::Anyone, 106, &mut n),
            Err(RelayError::Full)
        ));
        assert!(s.stats(&id, 107).unwrap().refusing);
    }

    #[test]
    fn messages_end_at_their_ttl_and_idle_mailboxes_close() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let id = s
            .create(&keys().public(), Kind::Open, Some(86_400), None, 0)
            .unwrap();
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        dt(&s, &id, b"x", Sender::Anyone, 10, &mut n).unwrap();
        assert_eq!(s.fetch(&id, 86_409).unwrap().len(), 1);
        assert_eq!(s.fetch(&id, 86_410).unwrap().len(), 0);
        assert_eq!(s.purge(86_410).unwrap().messages, 1);
        // Last fetched at 86_410; idle for 90 days then.
        s.purge(86_410 + 90 * 86_400).unwrap();
        assert!(matches!(
            s.fetch(&id, 86_410 + 90 * 86_400),
            Err(RelayError::Closed)
        ));
    }

    #[test]
    fn a_restricted_mailbox_takes_only_a_granted_signed_delivery() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let sender = keys();
        let id = s
            .create(&owner.public(), Kind::Restricted, None, None, 1000)
            .unwrap();
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        assert!(matches!(
            dt(&s, &id, b"hi", Sender::Anyone, 1001, &mut n),
            Err(RelayError::NoGrant)
        ));
        let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, 5000);
        let req = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1001).unwrap();
        let by = |g, r| Sender::Granted {
            grant: g,
            request: r,
        };
        dt(&s, &id, b"hi", by(&grant, &req), 1001, &mut n).unwrap();
        // The same signed request is not accepted twice.
        assert!(matches!(
            dt(&s, &id, b"hi", by(&grant, &req), 1002, &mut n),
            Err(RelayError::Replay)
        ));
        // Another body under the same signature fails.
        let req2 = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1003).unwrap();
        assert!(matches!(
            dt(&s, &id, b"other", by(&grant, &req2), 1003, &mut n),
            Err(RelayError::BadSignature)
        ));
        // A grant for someone else's key, an expired grant and a stranger's request fail.
        let stranger = keys();
        let req3 = SignedRequest::sign(&stranger, Op::Deliver, id, b"hi", 1004).unwrap();
        assert!(dt(&s, &id, b"hi", by(&grant, &req3), 1004, &mut n).is_err());
        let late = DeliveryGrant::issue(&owner, sender.public().ed25519, 1005);
        let req4 = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1005).unwrap();
        assert!(matches!(
            dt(&s, &id, b"hi", by(&late, &req4), 1005, &mut n),
            Err(RelayError::BadGrant)
        ));
        // A grant the sender made for itself doesn't count.
        let own = DeliveryGrant::issue(&sender, sender.public().ed25519, 5000);
        let req5 = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1006).unwrap();
        assert!(matches!(
            dt(&s, &id, b"hi", by(&own, &req5), 1006, &mut n),
            Err(RelayError::BadGrant)
        ));
        // A fetch request can't be used as a delivery.
        let fetch = SignedRequest::sign(&sender, Op::Fetch, id, b"hi", 1007).unwrap();
        assert!(dt(&s, &id, b"hi", by(&grant, &fetch), 1007, &mut n).is_err());
        assert_eq!(s.fetch(&id, 1008).unwrap().len(), 1);
    }

    #[test]
    fn a_one_message_mailbox_stays_shut_after_its_message_is_acknowledged() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let id = s
            .create(&keys().public(), Kind::OneMessage, None, Some(700), 100)
            .unwrap();
        assert!(matches!(
            s.create(&keys().public(), Kind::OneMessage, None, None, 100),
            Err(RelayError::Invalid(_))
        ));
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        dt(&s, &id, b"first", Sender::Anyone, 110, &mut n).unwrap();
        let m = s.fetch(&id, 111).unwrap();
        s.ack(&id, &[m[0].id], 112).unwrap();
        assert!(matches!(
            dt(&s, &id, b"second", Sender::Anyone, 113, &mut n),
            Err(RelayError::Full)
        ));
        assert!(s.stats(&id, 114).unwrap().refusing);
    }

    #[test]
    fn a_purged_mailbox_can_not_be_created_again() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        s.create(&owner.public(), Kind::Open, None, Some(500), 100)
            .unwrap();
        s.purge(500).unwrap();
        assert!(matches!(
            s.create(&owner.public(), Kind::Open, None, None, 501),
            Err(RelayError::Exists)
        ));
    }

    #[test]
    fn a_key_of_someone_elses_x25519_does_not_make_their_mailbox() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let victim = keys().public();
        // The attacker knows the victim's X25519 key and brings an Ed25519 key of their own.
        let squat = PublicIdentity {
            ed25519: keys().public().ed25519,
            x25519: victim.x25519,
        };
        let squatted = s.create(&squat, Kind::Open, None, None, 100).unwrap();
        assert_ne!(squatted, MailboxId::of(&victim));
        // The victim's own mailbox is free, and the squatter's isn't it.
        let mine = s.create(&victim, Kind::Open, None, None, 101).unwrap();
        assert_eq!(mine, MailboxId::of(&victim));
        assert_ne!(mine, squatted);
    }

    #[test]
    fn owner_requests_are_checked_for_operation_mailbox_body_and_key() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let id = MailboxId::of(&owner.public());
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        let open = NewMailbox {
            caps: Caps::default(),
            owner: owner.public(),
            kind: Kind::Open,
            ttl: None,
            expires_at: None,
        };
        let create = SignedRequest::sign(&owner, Op::Create, id, &create_body(&open), 100).unwrap();
        // The signature covers the settings: another kind under it fails.
        assert!(
            cs(
                &s,
                &create,
                &owner.public(),
                &NewMailbox {
                    caps: Caps::default(),
                    owner: owner.public(),
                    kind: Kind::Restricted,
                    ..open
                },
                100,
                &mut n
            )
            .is_err()
        );
        cs(&s, &create, &owner.public(), &open, 100, &mut n).unwrap();
        dt(&s, &id, b"a", Sender::Anyone, 101, &mut n).unwrap();

        let fetch = |t, who: &DeviceKeys, op| SignedRequest::sign(who, op, id, b"", t).unwrap();
        // A fetch can't be used as a close or a stats request, and a stranger can't fetch.
        let f = fetch(102, &owner, Op::Fetch);
        assert!(close_t(&s, &f, 102, &mut n).is_err());
        assert!(stats_t(&s, &f, 102, &mut n).is_err());
        assert!(fetch_t(&s, &fetch(102, &keys(), Op::Fetch), 102, &mut n).is_err());
        // The mailbox in the request is the one the owner key is looked up for.
        let mut other = fetch(102, &owner, Op::Fetch);
        other.mailbox = MailboxId([7; 32]);
        assert!(fetch_t(&s, &other, 102, &mut n).is_err());
        let got = fetch_t(&s, &f, 102, &mut n).unwrap();
        assert_eq!(got.len(), 1);
        // The ack's signature covers the ids.
        let ack = SignedRequest::sign(&owner, Op::Ack, id, &got[0].id, 103).unwrap();
        assert!(ack_t(&s, &ack, &[[0; 16]], 103, &mut n).is_err());
        assert_eq!(ack_t(&s, &ack, &[got[0].id], 103, &mut n).unwrap(), 1);
        assert!(
            !stats_t(&s, &fetch(104, &owner, Op::Stats), 104, &mut n)
                .unwrap()
                .refusing
        );
        close_t(&s, &fetch(105, &owner, Op::Close), 105, &mut n).unwrap();
        // A stranger can't close or reopen it, and the owner can close it again.
        close_t(&s, &fetch(106, &owner, Op::Close), 106, &mut n).unwrap();
        assert!(close_t(&s, &fetch(107, &keys(), Op::Close), 107, &mut n).is_err());
    }

    #[test]
    fn a_request_that_cannot_work_uses_no_slot_in_the_replay_cache() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let id = MailboxId::of(&owner.public());
        let mut n = Guard::new(&Limits::default(), 0).unwrap();
        // A Create with a lifetime out of range, and one for an id that exists.
        let bad = NewMailbox {
            caps: Caps::default(),
            owner: owner.public(),
            kind: Kind::Open,
            ttl: Some(5),
            expires_at: None,
        };
        let req = SignedRequest::sign(&owner, Op::Create, id, &create_body(&bad), 100).unwrap();
        assert!(cs(&s, &req, &owner.public(), &bad, 100, &mut n).is_err());
        let ok = NewMailbox {
            caps: Caps::default(),
            owner: owner.public(),
            kind: Kind::Open,
            ttl: None,
            expires_at: None,
        };
        let req = SignedRequest::sign(&owner, Op::Create, id, &create_body(&ok), 100).unwrap();
        cs(&s, &req, &owner.public(), &ok, 100, &mut n).unwrap();
        let again = SignedRequest::sign(&owner, Op::Create, id, &create_body(&ok), 101).unwrap();
        assert!(matches!(
            cs(&s, &again, &owner.public(), &ok, 101, &mut n),
            Err(RelayError::Exists)
        ));
        assert_eq!(
            n.nonces.len(),
            1,
            "only the Create that worked is remembered"
        );

        // A grant holder's delivery that is refused for size or room uses none either.
        let sender = keys();
        let r = keys();
        let rid = s
            .create(&r.public(), Kind::Restricted, None, None, 100)
            .unwrap();
        let grant = DeliveryGrant::issue(&r, sender.public().ed25519, 5000);
        let big = vec![0u8; l.restricted_message_bytes + 1];
        let req = SignedRequest::sign(&sender, Op::Deliver, rid, &big, 101).unwrap();
        assert!(matches!(
            dt(
                &s,
                &rid,
                &big,
                Sender::Granted {
                    grant: &grant,
                    request: &req
                },
                101,
                &mut n
            ),
            Err(RelayError::TooLarge)
        ));
        assert_eq!(n.nonces.len(), 1);
    }

    /// A restricted mailbox's own limits: a message over the size or past the count is refused,
    /// nothing is evicted, and nothing goes above the Relay's own.
    #[test]
    fn a_restricted_mailbox_has_its_own_limits_set_at_create() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let sender = keys();
        let caps = Caps {
            max_message: Some(10),
            max_messages: Some(2),
        };
        let id = s
            .create_with_caps(
                &owner.public(),
                Kind::Restricted,
                Some(3600),
                None,
                caps,
                1000,
            )
            .unwrap();
        let mut n = Guard::new(&l, 0).unwrap();
        let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, 9000);
        let mut put = |body: &[u8], now: u64| {
            let req = SignedRequest::sign(&sender, Op::Deliver, id, body, now).unwrap();
            dt(
                &s,
                &id,
                body,
                Sender::Granted {
                    grant: &grant,
                    request: &req,
                },
                now,
                &mut n,
            )
        };
        assert!(matches!(put(&[0; 11], 1001), Err(RelayError::TooLarge)));
        put(&[1; 10], 1002).unwrap();
        put(&[2; 3], 1003).unwrap();
        assert!(matches!(put(b"x", 1004), Err(RelayError::Full)));
        // The two that are there stay, oldest first.
        let got = s.fetch(&id, 1005).unwrap();
        assert_eq!(
            got.iter().map(|m| m.body.len()).collect::<Vec<_>>(),
            [10, 3]
        );
        // Stats report the mailbox's own count: two of two.
        let st = s.stats(&id, 1005).unwrap();
        assert_eq!((st.messages, st.refusing), (2, true));
        // After the hour they are gone and there is room again.
        assert!(s.fetch(&id, 1002 + 3600).unwrap().len() <= 1);
        // Limits above the Relay's own, or on another kind, are refused; a short TTL is for
        // restricted mailboxes only.
        let big = Caps {
            max_message: Some(l.restricted_message_bytes as u64 + 1),
            max_messages: None,
        };
        let o2 = keys();
        assert!(
            s.create_with_caps(&o2.public(), Kind::Restricted, None, None, big, 1000)
                .is_err()
        );
        let zero = Caps {
            max_message: None,
            max_messages: Some(0),
        };
        assert!(
            s.create_with_caps(&o2.public(), Kind::Restricted, None, None, zero, 1000)
                .is_err()
        );
        assert!(
            s.create_with_caps(&o2.public(), Kind::Open, None, None, caps, 1000)
                .is_err()
        );
        assert!(
            s.create_with_caps(
                &o2.public(),
                Kind::Open,
                Some(3600),
                None,
                Caps::default(),
                1000
            )
            .is_err()
        );
        assert!(
            s.create_with_caps(
                &o2.public(),
                Kind::Restricted,
                Some(59),
                None,
                Caps::default(),
                1000
            )
            .is_err()
        );
    }

    /// The limits are in the signed body: a Relay between can't change them.
    #[test]
    fn the_limits_are_part_of_what_the_owner_signs() {
        let a = NewMailbox {
            owner: keys().public(),
            kind: Kind::Restricted,
            ttl: Some(3600),
            expires_at: None,
            caps: Caps {
                max_message: Some(10),
                max_messages: Some(2),
            },
        };
        let b = NewMailbox {
            caps: Caps {
                max_message: Some(10),
                max_messages: Some(3),
            },
            ..a
        };
        assert_ne!(create_body(&a), create_body(&b));
    }

    #[test]
    fn one_address_makes_few_mailboxes_and_holds_a_fixed_share_of_the_replay_cache() {
        let c = db();
        let l = Limits {
            creates_per_hour: 3,
            nonces_per_address: 5,
            ..Limits::default()
        };
        let s = Store::new(&c, &l);
        let mut g = Guard::new(&l, 100).unwrap();
        let new = |k: &DeviceKeys| NewMailbox {
            caps: Caps::default(),
            owner: k.public(),
            kind: Kind::Open,
            ttl: None,
            expires_at: None,
        };
        let make = |g: &mut Guard, who: std::net::IpAddr, k: &DeviceKeys| {
            let id = MailboxId::of(&k.public());
            let req = SignedRequest::sign(k, Op::Create, id, &create_body(&new(k)), 100).unwrap();
            let adm = g.admit_create(who, id, 100)?;
            s.create_signed(&req, &new(k), 100, adm, g)
        };
        // Throwaway keys behind one address: three mailboxes, then no more this hour.
        let keys3: Vec<_> = (0..3).map(|_| keys()).collect();
        for k in &keys3 {
            make(&mut g, ip("203.0.113.1"), k).unwrap();
        }
        assert!(matches!(
            make(&mut g, ip("203.0.113.1"), &keys()),
            Err(RelayError::RateLimited)
        ));
        // Another address is unaffected.
        make(&mut g, ip("203.0.113.2"), &keys()).unwrap();
        // The creates above hold slots in the cache: 3 for the first address (its cap is 5),
        // and what is left for it is what two more owner requests can use.
        let id = MailboxId::of(&keys3[0].public());
        let mut ok = 0;
        for _ in 0..4 {
            let req = SignedRequest::sign(&keys3[0], Op::Stats, id, b"", 100).unwrap();
            let adm = g.admit(ip("203.0.113.1"), id, false, 100).unwrap();
            if s.stats_signed(&req, 100, adm, &mut g).is_ok() {
                ok += 1;
            }
        }
        assert_eq!(ok, 2, "5 slots per address, 3 already used");
        // Other addresses still get their requests through.
        let req = SignedRequest::sign(&keys3[0], Op::Stats, id, b"", 100).unwrap();
        let adm = g.admit(ip("198.51.100.5"), id, false, 100).unwrap();
        s.stats_signed(&req, 100, adm, &mut g).unwrap();
    }

    #[test]
    fn a_whole_network_block_of_new_mailboxes_can_not_lock_out_an_existing_owner() {
        let c = db();
        let l = Limits {
            nonce_cap: 40,
            nonce_reserve: 10,
            nonce_reserve_per_group: 10,
            nonces_per_group: 12,
            nonces_per_address: 4,
            ..Limits::default()
        };
        let s = Store::new(&c, &l);
        let mut g = Guard::new(&l, 0).unwrap();
        // An owner whose mailbox is old.
        let owner = keys();
        let oid = s
            .create(&owner.public(), Kind::Open, None, None, 0)
            .unwrap();
        let now = 10_000;
        let stats =
            |g: &mut Guard, who: std::net::IpAddr, k: &DeviceKeys, id: MailboxId, t: u64| {
                let req = SignedRequest::sign(k, Op::Stats, id, b"", t).unwrap();
                let adm = g.admit(who, id, false, t)?;
                s.stats_signed(&req, t, adm, g)
            };
        // Three /48s, each with many /64s, each /64 with a new mailbox of its own. A /64
        // (8 bytes) is [block, block, block, block, block, block, n, n].
        for block in 0..3u8 {
            let mut served = 0;
            for net in 0..20u8 {
                let who = v6([block, block, block, block, block, block, net, net]);
                let k = keys();
                let id = s.create(&k.public(), Kind::Open, None, None, now).unwrap();
                for _ in 0..4 {
                    if stats(&mut g, who, &k, id, now).is_ok() {
                        served += 1;
                    }
                }
            }
            // A block gets its share (12) and no more, however many /64s it spreads over;
            // the third finds only what is left of the 30 slots open to new mailboxes.
            assert_eq!(served, if block < 2 { 12 } else { 6 }, "block {block}");
        }
        // New mailboxes are shut out now, but the old owner is served from the reserve.
        let who = v6([200, 200, 200, 200, 200, 200, 1, 1]);
        stats(&mut g, who, &owner, oid, now).unwrap();
    }

    #[test]
    fn a_request_counted_for_one_mailbox_does_not_open_another() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let mut g = Guard::new(&l, 100).unwrap();
        let (a, b) = (keys(), keys());
        let ida = s.create(&a.public(), Kind::Open, None, None, 100).unwrap();
        let idb = s.create(&b.public(), Kind::Open, None, None, 100).unwrap();
        let req = SignedRequest::sign(&a, Op::Stats, ida, b"", 100).unwrap();
        let adm = g.admit(ME, idb, false, 100).unwrap();
        assert!(matches!(
            s.stats_signed(&req, 100, adm, &mut g),
            Err(RelayError::Invalid(_))
        ));
    }

    #[test]
    fn the_tables_hold_no_sender_or_address() {
        let c = db();
        let cols: Vec<String> = ["relay_mailbox", "relay_message"]
            .iter()
            .flat_map(|t| {
                let mut st = c.prepare(&format!("PRAGMA table_info({t})")).unwrap();
                st.query_map([], |r| r.get::<_, String>(1))
                    .unwrap()
                    .map(|x| x.unwrap())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(
            !cols
                .iter()
                .any(|c| c.contains("addr") || c.contains("sender") || c.contains("ip"))
        );
    }
}
