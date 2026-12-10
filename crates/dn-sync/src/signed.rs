//! The nonce table of the signed messages a paired device sends a Node (ADR-0014 §6a's
//! envelope), shared by every message kind, and the transaction that applies one.
//!
//! A nonce is keyed by (`signer`, `nonce`) whatever the message's label, so one can't be
//! used under two labels, and the caps count every kind together. Checking the message
//! itself (label, canonical bytes, signature, signer, clock) is the caller's; this module
//! only records nonces and runs the caller's writes in the same transaction.

use rusqlite::{Connection, TransactionBehavior, params};

pub(crate) const MIGRATION: &str = "
-- The nonces of signed messages applied in the last 20 minutes (ADR-0014 §6a), every
-- message kind in one table: a pair (signer, nonce) is used once, whatever the label.
CREATE TABLE sync_signed_nonces (
    signer      TEXT    NOT NULL,
    nonce       BLOB    NOT NULL,
    recorded_at INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    PRIMARY KEY (signer, nonce)
);
CREATE INDEX sync_signed_nonces_signer_expiry ON sync_signed_nonces (signer, expires_at);
CREATE INDEX sync_signed_nonces_expiry ON sync_signed_nonces (expires_at);
";

/// How long a nonce is kept after it's recorded: two 10-minute windows.
pub const NONCE_KEPT_MS: i64 = 20 * 60 * 1000;
/// Live nonces one signer may hold, all message kinds together.
pub const NONCES_PER_SIGNER: i64 = 128;
/// Live nonces in all.
pub const NONCES_TOTAL: i64 = 4096;

/// What [`apply`] needs from a verified message's envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nonce<'a> {
    /// The signer's device id, lowercase hex.
    pub signer: &'a str,
    pub nonce: [u8; 16],
    /// The last applied nonce the signer was shown, or `None` when it was shown none.
    pub replaces: Option<[u8; 16]>,
}

/// Why a message wasn't applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyRefusal {
    /// The signer isn't a device id in its one canonical form (32 lowercase hex digits).
    Malformed,
    /// The caller's membership check failed inside the transaction.
    NotAMember,
    /// `replaces` isn't the caller's last applied nonce.
    Superseded,
    /// The pair (signer, nonce) was recorded already, under any label.
    Replayed,
    /// The signer, or the Node, holds as many live nonces as it may; room frees up at
    /// `room_at_ms` (Unix milliseconds, the Node's clock).
    TooMany { room_at_ms: i64 },
    /// The database failed.
    Storage(String),
}

impl ApplyRefusal {
    /// The refusal code on the paired channel; `None` for a database failure, which has none.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Malformed => Some("malformed"),
            Self::NotAMember => Some("not_a_member"),
            Self::Superseded => Some("superseded"),
            Self::Replayed => Some("replayed"),
            Self::TooMany { .. } => Some("too_many"),
            Self::Storage(_) => None,
        }
    }
}

impl std::fmt::Display for ApplyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed => f.write_str("the signer isn't a device id in its canonical form"),
            Self::NotAMember => f.write_str("the device that signed it isn't a member any more"),
            Self::Superseded => f.write_str("another device changed this meanwhile"),
            Self::Replayed => f.write_str("this message was applied already"),
            Self::TooMany { room_at_ms } => write!(
                f,
                "too many signed messages were applied in the last 20 minutes; room frees up \
                 at {room_at_ms} (Unix ms)"
            ),
            Self::Storage(e) => write!(f, "the Node's database failed: {e}"),
        }
    }
}

impl std::error::Error for ApplyRefusal {}

impl From<rusqlite::Error> for ApplyRefusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

/// Deletes nonces past `expires_at`. The Node runs it at start; [`apply`] runs it before
/// each insert.
pub fn prune_nonces(conn: &Connection, now_ms: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM sync_signed_nonces WHERE expires_at <= ?1",
        [now_ms],
    )
}

/// Applies a verified message in one `BEGIN IMMEDIATE` transaction, in this order:
/// - the signer must be in its canonical form ([`ApplyRefusal::Malformed`]);
/// - `still_valid` (the caller checks membership and the pairing floor again, through the
///   same `conn`: it runs inside the transaction, so it must not lock the connection again)
///   refuses with [`ApplyRefusal::NotAMember`];
/// - `replaces` must equal what `last_nonce` reads (the caller's own record of the last
///   applied nonce, `None` if there's none) ([`ApplyRefusal::Superseded`]);
/// - expired nonces are pruned; the pair (signer, nonce) mustn't be recorded under any label
///   ([`ApplyRefusal::Replayed`]); the signer and the Node must have room
///   ([`ApplyRefusal::TooMany`], a live nonce is never evicted).
///
/// Then it records the nonce for [`NONCE_KEPT_MS`], runs `write` and commits. All of it, or
/// none: an error from `write` rolls back the nonce too.
pub fn apply<E: From<ApplyRefusal>>(
    conn: &Connection,
    nonce: &Nonce<'_>,
    now_ms: i64,
    still_valid: impl FnOnce() -> bool,
    last_nonce: impl FnOnce(&Connection) -> rusqlite::Result<Option<[u8; 16]>>,
    write: impl FnOnce(&Connection) -> Result<(), E>,
) -> Result<(), E> {
    let r = |e: rusqlite::Error| E::from(ApplyRefusal::from(e));
    let tx =
        rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(r)?;
    // The signer is how a removed device's rows are found and how the per-signer cap counts:
    // only its one canonical form, so neither can be dodged by writing it another way.
    if nonce.signer.len() != 32
        || !nonce
            .signer
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ApplyRefusal::Malformed.into());
    }
    if !still_valid() {
        return Err(ApplyRefusal::NotAMember.into());
    }
    if last_nonce(&tx).map_err(r)? != nonce.replaces {
        return Err(ApplyRefusal::Superseded.into());
    }
    prune_nonces(&tx, now_ms).map_err(r)?;
    let recorded: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sync_signed_nonces WHERE signer = ?1 AND nonce = ?2)",
            params![nonce.signer, nonce.nonce.as_slice()],
            |r| r.get(0),
        )
        .map_err(r)?;
    if recorded {
        return Err(ApplyRefusal::Replayed.into());
    }
    // Each cap with the time its first live nonce expires.
    let live = |sql: &str, p: &[&dyn rusqlite::ToSql]| {
        tx.query_row(sql, p, |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
        })
    };
    let signer_live = live(
        "SELECT COUNT(*), MIN(expires_at) FROM sync_signed_nonces WHERE signer = ?1",
        &[&nonce.signer],
    )
    .map_err(r)?;
    let all_live = live(
        "SELECT COUNT(*), MIN(expires_at) FROM sync_signed_nonces",
        &[],
    )
    .map_err(r)?;
    for ((count, first_expiry), cap) in [(signer_live, NONCES_PER_SIGNER), (all_live, NONCES_TOTAL)]
    {
        if count >= cap {
            return Err(ApplyRefusal::TooMany {
                room_at_ms: first_expiry.unwrap_or(now_ms),
            }
            .into());
        }
    }
    tx.execute(
        "INSERT INTO sync_signed_nonces (signer, nonce, recorded_at, expires_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            nonce.signer,
            nonce.nonce.as_slice(),
            now_ms,
            now_ms + NONCE_KEPT_MS
        ],
    )
    .map_err(r)?;
    write(&tx)?;
    tx.commit().map_err(r)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", crate::migrations())])
            .unwrap()
    }

    /// A short name stands for a device id: repeated to its 32 hex digits.
    fn device(name: &str) -> String {
        name.repeat(32 / name.len())
    }

    fn nonces(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM sync_signed_nonces", [], |r| r.get(0))
            .unwrap()
    }

    /// Applies `nonce` with a caller table `t` holding the last nonce, as a message kind
    /// would: `write` stores the new last nonce.
    fn put(
        c: &Connection,
        signer: &str,
        n: u128,
        replaces: Option<u128>,
        now: i64,
    ) -> Result<(), ApplyRefusal> {
        let signer = device(signer);
        let nonce = Nonce {
            signer: &signer,
            nonce: n.to_be_bytes(),
            replaces: replaces.map(u128::to_be_bytes),
        };
        apply(
            c,
            &nonce,
            now,
            || true,
            |tx| {
                use rusqlite::OptionalExtension;
                tx.query_row("SELECT nonce FROM t", [], |r| r.get::<_, Vec<u8>>(0))
                    .optional()
                    .map(|v| v.map(|v| v.try_into().unwrap()))
            },
            |tx| {
                tx.execute("DELETE FROM t", [])?;
                tx.execute(
                    "INSERT INTO t (nonce) VALUES (?1)",
                    [n.to_be_bytes().as_slice()],
                )?;
                Ok(())
            },
        )
    }

    fn with_table() -> Connection {
        let c = db();
        c.execute_batch("CREATE TABLE t (nonce BLOB NOT NULL)")
            .unwrap();
        c
    }

    fn fill(c: &Connection, signer: &str, count: i64, base: u128, expires_from: i64) {
        for i in 0..count {
            c.execute(
                "INSERT INTO sync_signed_nonces (signer, nonce, recorded_at, expires_at)
                 VALUES (?1, ?2, 0, ?3)",
                params![
                    signer,
                    (base + i as u128).to_be_bytes().as_slice(),
                    expires_from + i
                ],
            )
            .unwrap();
        }
    }

    #[test]
    fn a_nonce_applies_once_and_replaces_must_name_the_last() {
        let c = with_table();
        put(&c, "aa", 1, None, 10).unwrap();
        assert_eq!(put(&c, "aa", 2, None, 11), Err(ApplyRefusal::Superseded));
        assert_eq!(put(&c, "aa", 1, Some(1), 11), Err(ApplyRefusal::Replayed));
        // Another signer may draw the same bytes.
        put(&c, "bb", 1, Some(1), 11).unwrap();
        assert_eq!(nonces(&c), 2);
        assert_eq!(
            put(&c, "AA", 3, Some(1), 12),
            Err(ApplyRefusal::Malformed),
            "only the canonical signer"
        );
    }

    #[test]
    fn a_failing_membership_check_or_write_leaves_nothing() {
        let c = with_table();
        let signer = device("aa");
        let n = Nonce {
            signer: &signer,
            nonce: [1; 16],
            replaces: None,
        };
        let none = |_: &Connection| Ok(None);
        let e = apply::<ApplyRefusal>(&c, &n, 10, || false, none, |_| Ok(())).unwrap_err();
        assert_eq!(e.code(), Some("not_a_member"));
        let e = apply(
            &c,
            &n,
            10,
            || true,
            none,
            |_| Err(ApplyRefusal::Storage("the caller's write failed".into())),
        )
        .unwrap_err();
        assert_eq!(e.code(), None);
        assert_eq!(nonces(&c), 0, "the write's failure rolled the nonce back");
        apply::<ApplyRefusal>(&c, &n, 10, || true, none, |_| Ok(())).unwrap();
        assert_eq!(nonces(&c), 1);
    }

    /// The caps: 128 per signer and 4,096 in all, refused with when room frees up, and no
    /// live nonce is evicted.
    #[test]
    fn at_a_cap_a_nonce_is_refused_and_none_is_evicted() {
        let c = with_table();
        let now = 1_000;
        fill(&c, &device("aa"), NONCES_PER_SIGNER, 1_000_000, now + 500);
        assert_eq!(
            put(&c, "aa", 1, None, now),
            Err(ApplyRefusal::TooMany {
                room_at_ms: now + 500
            })
        );
        assert_eq!(nonces(&c), NONCES_PER_SIGNER);
        put(&c, "bb", 1, None, now).unwrap();
        let mut filled = NONCES_PER_SIGNER + 1;
        let mut s = 0;
        while filled < NONCES_TOTAL {
            let n = (NONCES_TOTAL - filled).min(NONCES_PER_SIGNER - 1);
            fill(
                &c,
                &format!("s{s}"),
                n,
                2_000_000 + filled as u128,
                now + 100,
            );
            filled += n;
            s += 1;
        }
        let e = put(&c, "cc", 2, Some(1), now).unwrap_err();
        assert_eq!(
            (e.code(), e),
            (
                Some("too_many"),
                ApplyRefusal::TooMany {
                    room_at_ms: now + 100
                }
            )
        );
        assert_eq!(nonces(&c), NONCES_TOTAL);
        // Once the oldest expire, there's room again: they're pruned before the insert.
        put(&c, "cc", 2, Some(1), now + 100).unwrap();
        assert!(prune_nonces(&c, now + 10_000).unwrap() > 0);
        assert_eq!(nonces(&c), 2, "bb's and cc's are kept for 20 minutes");
        assert_eq!(prune_nonces(&c, now + 100 + NONCE_KEPT_MS).unwrap(), 2);
    }
}
