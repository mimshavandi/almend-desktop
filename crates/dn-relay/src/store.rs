//! Mailboxes and messages in SQLite (ADR-0016 §1, §5, §6). The tables hold ciphertext, a
//! random message id, its size and when it arrived, and per-mailbox limits. Nothing else:
//! no sender, no address.

use crate::limits::{Kind, Limits};
use crate::request::{DeliveryGrant, NonceCache, Op, SignedRequest};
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

/// A closed mailbox keeps its row this long, so a late delivery still hears "closed".
const CLOSED_KEEP_SECS: u64 = 30 * 86_400;

/// What a `Create` request asks for. Its signature covers all of it.
#[derive(Clone, Copy, Debug)]
pub struct NewMailbox {
    pub kind: Kind,
    /// Seconds a message is kept; the Relay's default when `None`.
    pub ttl: Option<u64>,
    /// Unix seconds when the mailbox ends by itself (a pairing offer's).
    pub expires_at: Option<u64>,
}

/// The body a `Create` request signs.
pub fn create_body(m: &NewMailbox) -> Vec<u8> {
    let mut v = vec![m.kind.code() as u8];
    for t in [m.ttl, m.expires_at] {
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
                "SELECT owner_ed25519, kind, ttl_secs, expires_at, closed_at, delivered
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
        })
    }

    /// The owner's Ed25519 key, so the caller can check a signed request before acting.
    fn owner_key(&self, id: &MailboxId, now: u64) -> Result<[u8; 32]> {
        let row = self.row(id, now)?;
        if row.closed {
            return Err(RelayError::Closed);
        }
        Ok(row.owner)
    }

    /// The settings a Create may ask for, checked before anything is spent on the request.
    /// Returns the message lifetime to use.
    fn validate_new(
        &self,
        kind: Kind,
        ttl: Option<u64>,
        expires_at: Option<u64>,
        now: u64,
    ) -> Result<u64> {
        if kind == Kind::OneMessage && expires_at.is_none() {
            return Err(RelayError::Invalid(
                "a one-message mailbox needs an end time",
            ));
        }
        let ttl = ttl.unwrap_or(self.limits.default_ttl);
        if ttl < self.limits.min_ttl || ttl > self.limits.max_ttl {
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
    fn create(
        &self,
        owner: &PublicIdentity,
        kind: Kind,
        ttl: Option<u64>,
        expires_at: Option<u64>,
        now: u64,
    ) -> Result<MailboxId> {
        let id = MailboxId::of(owner);
        let ttl = self.validate_new(kind, ttl, expires_at, now)?;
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
             (id, owner_ed25519, kind, ttl_secs, created_at, expires_at, last_fetch)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?5)",
            params![
                &id.0[..],
                &owner.ed25519[..],
                kind.code(),
                ttl as i64,
                now as i64,
                expires_at.map(|t| t as i64)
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
        id: &MailboxId,
        body: &[u8],
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<()> {
        if req.op != op || req.mailbox != *id {
            return Err(RelayError::BadSignature);
        }
        let owner = self.owner_key(id, now)?;
        req.check(&owner, body, now, nonces)
    }

    /// Creates a mailbox for `owner` on a `Create` request signed by `owner`'s Ed25519 key
    /// over exactly these settings.
    pub fn create_signed(
        &self,
        req: &SignedRequest,
        owner: &PublicIdentity,
        new: &NewMailbox,
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<MailboxId> {
        let id = MailboxId::of(owner);
        if req.op != Op::Create || req.mailbox != id {
            return Err(RelayError::BadSignature);
        }
        // Everything that can be refused without the signature is refused first, so a Create
        // that was never going to work doesn't use up a slot in the replay cache.
        self.validate_new(new.kind, new.ttl, new.expires_at, now)?;
        if self.taken(&id)? {
            return Err(RelayError::Exists);
        }
        req.check(&owner.ed25519, &create_body(new), now, nonces)?;
        self.create(owner, new.kind, new.ttl, new.expires_at, now)
    }

    pub fn fetch_signed(
        &self,
        req: &SignedRequest,
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<Vec<Message>> {
        let ticket = self.authorize_fetch(req, now, nonces)?;
        self.fetch_ticket(&ticket, now)
    }

    /// Checks a signed fetch once and returns a ticket, so a long poll can look again
    /// without a second signature (a signature works once).
    pub fn authorize_fetch(
        &self,
        req: &SignedRequest,
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<FetchTicket> {
        self.owner_request(req, Op::Fetch, &req.mailbox, b"", now, nonces)?;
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
        nonces: &mut NonceCache,
    ) -> Result<usize> {
        if ids.len() > MAX_ACK_IDS {
            return Err(RelayError::Invalid("too many message ids in one request"));
        }
        self.owner_request(req, Op::Ack, &req.mailbox, &ids.concat(), now, nonces)?;
        self.ack(&req.mailbox, ids, now)
    }

    pub fn close_signed(
        &self,
        req: &SignedRequest,
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<()> {
        // Closing twice is fine, so a closed mailbox still answers its owner.
        let owner = self.row(&req.mailbox, now)?.owner;
        if req.op != Op::Close {
            return Err(RelayError::BadSignature);
        }
        req.check(&owner, b"", now, nonces)?;
        self.close(&req.mailbox, now)
    }

    pub fn stats_signed(
        &self,
        req: &SignedRequest,
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<Stats> {
        let owner = self.row(&req.mailbox, now)?.owner;
        if req.op != Op::Stats {
            return Err(RelayError::BadSignature);
        }
        req.check(&owner, b"", now, nonces)?;
        self.stats(&req.mailbox, now)
    }

    /// Delivers `body`. The caller has already counted the sender's rate (`RateLimiter`).
    pub fn deliver(
        &self,
        id: &MailboxId,
        body: &[u8],
        sender: Sender<'_>,
        now: u64,
        nonces: &mut NonceCache,
    ) -> Result<()> {
        let row = self.row(id, now)?;
        if row.closed {
            return Err(RelayError::Closed);
        }
        // Refuse what can be refused before the signature is checked, so a delivery that
        // can't be stored doesn't use a slot in the replay cache.
        if row.kind == Kind::Restricted && !matches!(sender, Sender::Granted { .. }) {
            return Err(RelayError::NoGrant);
        }
        if body.is_empty() || body.len() > self.limits.message_bytes(row.kind) {
            return Err(RelayError::TooLarge);
        }
        let (count, bytes) = self.totals(id, now, row.ttl)?;
        // A one-message mailbox latches on its first delivery: acknowledging or expiry
        // doesn't open it again.
        if row.kind == Kind::OneMessage && (row.delivered || count > 0) {
            return Err(RelayError::Full);
        }
        let cap = self.limits.messages(row.kind);
        if count >= cap || bytes + body.len() as u64 > self.limits.bytes(row.kind) {
            return Err(RelayError::Full);
        }
        if let (Kind::Restricted, Sender::Granted { grant, request }) = (row.kind, sender) {
            grant.check(&row.owner, id, now)?;
            if request.op != Op::Deliver || request.mailbox != *id {
                return Err(RelayError::BadSignature);
            }
            request.check(&grant.sender, body, now, nonces)?;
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
        let cap = self.limits.messages(row.kind);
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
        let mut n = NonceCache::default();
        s.deliver(&id, b"one", Sender::Anyone, 110, &mut n).unwrap();
        s.deliver(&id, b"two", Sender::Anyone, 120, &mut n).unwrap();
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
        let mut n = NonceCache::default();
        s.deliver(&id, b"hello", Sender::Anyone, 110, &mut n)
            .unwrap();
        assert!(matches!(
            s.deliver(&id, b"again", Sender::Anyone, 111, &mut n),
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
        let mut n = NonceCache::default();
        s.deliver(&id, b"x", Sender::Anyone, 101, &mut n).unwrap();
        s.close(&id, 102).unwrap();
        s.close(&id, 103).unwrap();
        let left: i64 = c
            .query_row("SELECT COUNT(*) FROM relay_message", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        for r in [
            s.deliver(&id, b"y", Sender::Anyone, 104, &mut n),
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
        let mut n = NonceCache::default();
        assert!(matches!(
            s.deliver(&id, b"123456789", Sender::Anyone, 101, &mut n),
            Err(RelayError::TooLarge)
        ));
        assert!(matches!(
            s.deliver(&id, b"", Sender::Anyone, 101, &mut n),
            Err(RelayError::TooLarge)
        ));
        s.deliver(&id, b"12345678", Sender::Anyone, 101, &mut n)
            .unwrap();
        assert!(matches!(
            s.deliver(&id, b"123", Sender::Anyone, 102, &mut n),
            Err(RelayError::Full)
        ));
        let one = s.fetch(&id, 103).unwrap();
        s.ack(&id, &[one[0].id], 103).unwrap();
        s.deliver(&id, b"123", Sender::Anyone, 104, &mut n).unwrap();
        s.deliver(&id, b"456", Sender::Anyone, 105, &mut n).unwrap();
        assert!(matches!(
            s.deliver(&id, b"7", Sender::Anyone, 106, &mut n),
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
        let mut n = NonceCache::default();
        s.deliver(&id, b"x", Sender::Anyone, 10, &mut n).unwrap();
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
        let mut n = NonceCache::default();
        assert!(matches!(
            s.deliver(&id, b"hi", Sender::Anyone, 1001, &mut n),
            Err(RelayError::NoGrant)
        ));
        let grant = DeliveryGrant::issue(&owner, sender.public().ed25519, 5000);
        let req = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1001).unwrap();
        let by = |g, r| Sender::Granted {
            grant: g,
            request: r,
        };
        s.deliver(&id, b"hi", by(&grant, &req), 1001, &mut n)
            .unwrap();
        // The same signed request is not accepted twice.
        assert!(matches!(
            s.deliver(&id, b"hi", by(&grant, &req), 1002, &mut n),
            Err(RelayError::Replay)
        ));
        // Another body under the same signature fails.
        let req2 = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1003).unwrap();
        assert!(matches!(
            s.deliver(&id, b"other", by(&grant, &req2), 1003, &mut n),
            Err(RelayError::BadSignature)
        ));
        // A grant for someone else's key, an expired grant and a stranger's request fail.
        let stranger = keys();
        let req3 = SignedRequest::sign(&stranger, Op::Deliver, id, b"hi", 1004).unwrap();
        assert!(
            s.deliver(&id, b"hi", by(&grant, &req3), 1004, &mut n)
                .is_err()
        );
        let late = DeliveryGrant::issue(&owner, sender.public().ed25519, 1005);
        let req4 = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1005).unwrap();
        assert!(matches!(
            s.deliver(&id, b"hi", by(&late, &req4), 1005, &mut n),
            Err(RelayError::BadGrant)
        ));
        // A grant the sender made for itself doesn't count.
        let own = DeliveryGrant::issue(&sender, sender.public().ed25519, 5000);
        let req5 = SignedRequest::sign(&sender, Op::Deliver, id, b"hi", 1006).unwrap();
        assert!(matches!(
            s.deliver(&id, b"hi", by(&own, &req5), 1006, &mut n),
            Err(RelayError::BadGrant)
        ));
        // A fetch request can't be used as a delivery.
        let fetch = SignedRequest::sign(&sender, Op::Fetch, id, b"hi", 1007).unwrap();
        assert!(
            s.deliver(&id, b"hi", by(&grant, &fetch), 1007, &mut n)
                .is_err()
        );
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
        let mut n = NonceCache::default();
        s.deliver(&id, b"first", Sender::Anyone, 110, &mut n)
            .unwrap();
        let m = s.fetch(&id, 111).unwrap();
        s.ack(&id, &[m[0].id], 112).unwrap();
        assert!(matches!(
            s.deliver(&id, b"second", Sender::Anyone, 113, &mut n),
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
        let mut n = NonceCache::default();
        let open = NewMailbox {
            kind: Kind::Open,
            ttl: None,
            expires_at: None,
        };
        let create = SignedRequest::sign(&owner, Op::Create, id, &create_body(&open), 100).unwrap();
        // The signature covers the settings: another kind under it fails.
        assert!(
            s.create_signed(
                &create,
                &owner.public(),
                &NewMailbox {
                    kind: Kind::Restricted,
                    ..open
                },
                100,
                &mut n
            )
            .is_err()
        );
        s.create_signed(&create, &owner.public(), &open, 100, &mut n)
            .unwrap();
        s.deliver(&id, b"a", Sender::Anyone, 101, &mut n).unwrap();

        let fetch = |t, who: &DeviceKeys, op| SignedRequest::sign(who, op, id, b"", t).unwrap();
        // A fetch can't be used as a close or a stats request, and a stranger can't fetch.
        let f = fetch(102, &owner, Op::Fetch);
        assert!(s.close_signed(&f, 102, &mut n).is_err());
        assert!(s.stats_signed(&f, 102, &mut n).is_err());
        assert!(
            s.fetch_signed(&fetch(102, &keys(), Op::Fetch), 102, &mut n)
                .is_err()
        );
        // The mailbox in the request is the one the owner key is looked up for.
        let mut other = fetch(102, &owner, Op::Fetch);
        other.mailbox = MailboxId([7; 32]);
        assert!(s.fetch_signed(&other, 102, &mut n).is_err());
        let got = s.fetch_signed(&f, 102, &mut n).unwrap();
        assert_eq!(got.len(), 1);
        // The ack's signature covers the ids.
        let ack = SignedRequest::sign(&owner, Op::Ack, id, &got[0].id, 103).unwrap();
        assert!(s.ack_signed(&ack, &[[0; 16]], 103, &mut n).is_err());
        assert_eq!(s.ack_signed(&ack, &[got[0].id], 103, &mut n).unwrap(), 1);
        assert!(
            !s.stats_signed(&fetch(104, &owner, Op::Stats), 104, &mut n)
                .unwrap()
                .refusing
        );
        s.close_signed(&fetch(105, &owner, Op::Close), 105, &mut n)
            .unwrap();
        // A stranger can't close or reopen it, and the owner can close it again.
        s.close_signed(&fetch(106, &owner, Op::Close), 106, &mut n)
            .unwrap();
        assert!(
            s.close_signed(&fetch(107, &keys(), Op::Close), 107, &mut n)
                .is_err()
        );
    }

    #[test]
    fn a_request_that_cannot_work_uses_no_slot_in_the_replay_cache() {
        let (c, l) = (db(), Limits::default());
        let s = Store::new(&c, &l);
        let owner = keys();
        let id = MailboxId::of(&owner.public());
        let mut n = NonceCache::default();
        // A Create with a lifetime out of range, and one for an id that exists.
        let bad = NewMailbox {
            kind: Kind::Open,
            ttl: Some(5),
            expires_at: None,
        };
        let req = SignedRequest::sign(&owner, Op::Create, id, &create_body(&bad), 100).unwrap();
        assert!(
            s.create_signed(&req, &owner.public(), &bad, 100, &mut n)
                .is_err()
        );
        let ok = NewMailbox {
            kind: Kind::Open,
            ttl: None,
            expires_at: None,
        };
        let req = SignedRequest::sign(&owner, Op::Create, id, &create_body(&ok), 100).unwrap();
        s.create_signed(&req, &owner.public(), &ok, 100, &mut n)
            .unwrap();
        let again = SignedRequest::sign(&owner, Op::Create, id, &create_body(&ok), 101).unwrap();
        assert!(matches!(
            s.create_signed(&again, &owner.public(), &ok, 101, &mut n),
            Err(RelayError::Exists)
        ));
        assert_eq!(n.len(), 1, "only the Create that worked is remembered");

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
            s.deliver(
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
        assert_eq!(n.len(), 1);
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
