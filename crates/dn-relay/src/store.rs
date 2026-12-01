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
    closed_at INTEGER
);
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
                "SELECT owner_ed25519, kind, ttl_secs, expires_at, closed_at
                 FROM relay_mailbox WHERE id = ?1",
                [&id.0[..]],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                    ))
                },
            )
            .optional()?
            .ok_or(RelayError::NoMailbox)?;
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
        })
    }

    /// The owner's Ed25519 key, so the caller can check a signed request before acting.
    pub fn owner_key(&self, id: &MailboxId, now: u64) -> Result<[u8; 32]> {
        let row = self.row(id, now)?;
        if row.closed {
            return Err(RelayError::Closed);
        }
        Ok(row.owner)
    }

    /// Creates a mailbox. The id is the hash of the X25519 key only (ADR-0016 §1), and the
    /// Relay can't check that the creator holds that key: someone who knows an id can create
    /// the mailbox first under their own Ed25519 key. They can't read what is sealed to the
    /// owner, but they could refuse or delete it, so ids are shared only where needed. The id
    /// must be the hash of `owner`'s X25519 key, and the request
    /// that asked for it is checked by the caller against `owner.ed25519`. `ttl` is
    /// seconds, within the Relay's range; `expires_at` deletes the mailbox itself then
    /// (a pairing offer's).
    pub fn create(
        &self,
        owner: &PublicIdentity,
        kind: Kind,
        ttl: Option<u64>,
        expires_at: Option<u64>,
        now: u64,
    ) -> Result<MailboxId> {
        let id = MailboxId::of(&owner.x25519);
        let ttl = ttl.unwrap_or(self.limits.default_ttl);
        if ttl < self.limits.min_ttl || ttl > self.limits.max_ttl {
            return Err(RelayError::Invalid("the message lifetime is out of range"));
        }
        if expires_at.is_some_and(|t| t <= now) {
            return Err(RelayError::Invalid("the mailbox would already be gone"));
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
        if row.kind == Kind::Restricted {
            let Sender::Granted { grant, request } = sender else {
                return Err(RelayError::NoGrant);
            };
            grant.check(&row.owner, id, now)?;
            if request.op != Op::Deliver || request.mailbox != *id {
                return Err(RelayError::BadSignature);
            }
            request.check(&grant.sender, body, now, nonces)?;
        }
        if body.is_empty() || body.len() > self.limits.message_bytes(row.kind) {
            return Err(RelayError::TooLarge);
        }
        let (count, bytes) = self.totals(id, now, row.ttl)?;
        let cap = if row.kind == Kind::OneMessage {
            1
        } else {
            self.limits.messages(row.kind)
        };
        if count >= cap || bytes + body.len() as u64 > self.limits.bytes(row.kind) {
            return Err(RelayError::Full);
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
    pub fn fetch(&self, id: &MailboxId, now: u64) -> Result<Vec<Message>> {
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
    pub fn ack(&self, id: &MailboxId, ids: &[MessageId], now: u64) -> Result<usize> {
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
    pub fn close(&self, id: &MailboxId, now: u64) -> Result<()> {
        self.row(id, now)?;
        self.conn
            .execute("DELETE FROM relay_message WHERE mailbox = ?1", [&id.0[..]])?;
        self.conn.execute(
            "UPDATE relay_mailbox SET closed_at = COALESCE(closed_at, ?2) WHERE id = ?1",
            params![&id.0[..], now as i64],
        )?;
        Ok(())
    }

    pub fn stats(&self, id: &MailboxId, now: u64) -> Result<Stats> {
        let row = self.row(id, now)?;
        let (messages, bytes) = self.totals(id, now, row.ttl)?;
        let cap = if row.kind == Kind::OneMessage {
            1
        } else {
            self.limits.messages(row.kind)
        };
        Ok(Stats {
            messages,
            bytes,
            refusing: row.closed || messages >= cap || bytes >= self.limits.bytes(row.kind),
        })
    }

    /// Removes what has run out: messages past their mailbox's TTL, mailboxes past their
    /// own end or idle for the limit (with their messages), and old closed rows. Run it
    /// on a timer.
    pub fn purge(&self, now: u64) -> Result<Purged> {
        let n = now as i64;
        let messages = self.conn.execute(
            "DELETE FROM relay_message WHERE mailbox IN (SELECT id FROM relay_mailbox)
             AND arrived_at + (SELECT ttl_secs FROM relay_mailbox m WHERE m.id = mailbox) <= ?1",
            [n],
        )?;
        let gone = "closed_at IS NULL AND (expires_at <= ?1 OR last_fetch + ?2 <= ?1)";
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
        assert_eq!(id, MailboxId::of(&owner.public().x25519));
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
        assert!(matches!(s.fetch(&id, 701), Err(RelayError::NoMailbox)));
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
        assert!(matches!(
            s.fetch(&id, 5_000_000),
            Err(RelayError::NoMailbox)
        ));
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
            Err(RelayError::NoMailbox)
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
