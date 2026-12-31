// SPDX-License-Identifier: Elastic-2.0
//! What the Node keeps of the Connect servers a desktop gave it, and applying a verified
//! message to it (design note "Connect on the Node", sections 1 and 5).
//!
//! One row per server, keyed by its catalogue entry id. The row keeps the signed message and
//! its signature, so what the Node runs is checked again from what was signed, never from a
//! copy of the entry that could be edited. `nonce` is the row's **revision**: the next
//! message for the server must name it in `replaces`, so two desktops can't overwrite each
//! other unseen ([`dn_sync_engine::signed::apply`] checks it in the writing transaction).
//!
//! The tables are `connect_`-prefixed; `dn-store` composes [`migrations`].

use crate::hex;
use crate::server::Verified;
use dn_sync::identity::DeviceId;
use dn_sync_engine::signed::{self, ApplyRefusal, Nonce};
use rusqlite::{Connection, OptionalExtension, params};

/// The tables, append-only.
pub fn migrations() -> &'static [&'static str] {
    &[
        "CREATE TABLE connect_servers (
            server TEXT PRIMARY KEY,
            serial INTEGER NOT NULL,
            client_id TEXT,
            tools_off TEXT NOT NULL,
            signer TEXT NOT NULL,
            signed_at INTEGER NOT NULL,
            nonce BLOB NOT NULL,
            applied_at INTEGER NOT NULL,
            message BLOB NOT NULL,
            signature BLOB NOT NULL
        );
        CREATE TABLE connect_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            last_serial INTEGER NOT NULL
        );",
        // The server revision a held call was held against: what the person allowed is
        // that tool of that stored message, and a replaced server runs nothing held.
        "CREATE TABLE connect_held_revision (
            approval TEXT PRIMARY KEY,
            server TEXT NOT NULL,
            revision BLOB NOT NULL
        );",
    ]
}

/// Records the revision of `server` a held call was held against.
pub fn bind_held(
    conn: &Connection,
    approval: &str,
    server: &str,
    revision: &[u8; 16],
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO connect_held_revision (approval, server, revision)
         VALUES (?1, ?2, ?3)",
        params![approval, server, revision.as_slice()],
    )
    .map(|_| ())
}

/// The server and revision a held call was held against; none if it was never bound.
pub fn held_revision(
    conn: &Connection,
    approval: &str,
) -> rusqlite::Result<Option<(String, Vec<u8>)>> {
    conn.query_row(
        "SELECT server, revision FROM connect_held_revision WHERE approval = ?1",
        [approval],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// A server as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredServer {
    /// The catalogue entry's id.
    pub server: String,
    /// The serial of the catalogue it was taken from.
    pub serial: u64,
    pub client_id: Option<String>,
    /// Tools the person turned off, sorted.
    pub tools_off: Vec<String>,
    /// The desktop that signed the message, lowercase hex.
    pub signer: String,
    pub signed_at: i64,
    /// The revision: the message's nonce.
    pub nonce: [u8; 16],
    /// Unix milliseconds, the Node's clock.
    pub applied_at: i64,
    /// The signed message and its signature, as received.
    pub message: Vec<u8>,
    pub signature: Vec<u8>,
}

/// Why a message wasn't applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The envelope's apply refused it (replay, superseded, a signer who left).
    Apply(ApplyRefusal),
    /// Its catalogue is older than one already applied.
    OldCatalogue { serial: u64, last: u64 },
    /// A removal for a server the Node doesn't have.
    UnknownServer(String),
    /// The device list or the store couldn't be read; the cause is for the log.
    Unavailable(String),
    /// A sign-in callback the Node's own check refused ([`crate::signin::check_callback`]).
    Refused(crate::Refusal),
}

impl From<ApplyRefusal> for ApplyError {
    fn from(r: ApplyRefusal) -> Self {
        match r {
            ApplyRefusal::Storage(e) => Self::Unavailable(e),
            r => Self::Apply(r),
        }
    }
}

impl From<rusqlite::Error> for ApplyError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Unavailable(e.to_string())
    }
}

impl ApplyError {
    /// The code on the paired channel; `None` when the Node couldn't check (`unavailable`).
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Apply(r) => r.code(),
            Self::OldCatalogue { .. } => Some("old_catalogue"),
            Self::UnknownServer(_) => Some("unknown_server"),
            Self::Refused(r) => Some(r.code()),
            Self::Unavailable(_) => None,
        }
    }
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Apply(r) => r.fmt(f),
            Self::OldCatalogue { serial, last } => write!(
                f,
                "its catalogue is serial {serial}, and the Node applied {last} already"
            ),
            Self::UnknownServer(s) => write!(f, "the Node has no server `{s}`"),
            Self::Unavailable(e) => write!(f, "the Node's store failed: {e}"),
            Self::Refused(r) => r.fmt(f),
        }
    }
}

impl std::error::Error for ApplyError {}

/// The serial of the newest catalogue applied, 0 when none.
pub fn last_serial(conn: &Connection) -> rusqlite::Result<u64> {
    Ok(conn
        .query_row(
            "SELECT last_serial FROM connect_state WHERE id = 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .map_or(0, |n| u64::try_from(n).unwrap_or(0)))
}

/// The revision of `server`: the nonce of the message that made it what it is.
pub fn revision(conn: &Connection, server: &str) -> rusqlite::Result<Option<[u8; 16]>> {
    conn.query_row(
        "SELECT nonce FROM connect_servers WHERE server = ?1",
        [server],
        |r| r.get::<_, Vec<u8>>(0),
    )
    .optional()?
    .map(|n| {
        <[u8; 16]>::try_from(n.as_slice()).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Blob,
                "a revision that isn't 16 bytes".into(),
            )
        })
    })
    .transpose()
}

/// One server as stored, if the Node has it.
pub fn get(conn: &Connection, server: &str) -> rusqlite::Result<Option<StoredServer>> {
    Ok(list(conn)?.into_iter().find(|s| s.server == server))
}

/// Every server, by id.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<StoredServer>> {
    let mut stmt = conn.prepare(
        "SELECT server, serial, client_id, tools_off, signer, signed_at, nonce, applied_at,
                message, signature
         FROM connect_servers ORDER BY server",
    )?;
    let rows = stmt.query_map([], |r| {
        let bad = |what: &str| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, what.into())
        };
        let tools_off: String = r.get(3)?;
        let nonce: Vec<u8> = r.get(6)?;
        Ok(StoredServer {
            server: r.get(0)?,
            serial: u64::try_from(r.get::<_, i64>(1)?).map_err(|_| bad("a negative serial"))?,
            client_id: r.get(2)?,
            tools_off: serde_json::from_str(&tools_off).map_err(|_| bad("tools_off"))?,
            signer: r.get(4)?,
            signed_at: r.get(5)?,
            nonce: <[u8; 16]>::try_from(nonce.as_slice()).map_err(|_| bad("a revision"))?,
            applied_at: r.get(7)?,
            message: r.get(8)?,
            signature: r.get(9)?,
        })
    })?;
    rows.collect()
}

/// Applies a verified `dn-connect-server v1` message: in one transaction the signer's
/// membership again, `replaces` against the server's revision, the nonce, a serial not below
/// the last applied, and the row replaced whole. `in_force` runs after the commit.
pub fn apply_server(
    conn: &Connection,
    message: &[u8],
    signature: &[u8],
    v: &Verified,
    now_ms: i64,
    in_force: impl FnOnce(),
) -> Result<(), ApplyError> {
    let signer = v.envelope.signer.to_hex();
    let mut unreadable = None;
    let result = signed::apply::<ApplyError>(
        conn,
        &Nonce {
            signer: &signer,
            nonce: v.envelope.nonce,
            replaces: v.envelope.replaces,
        },
        now_ms,
        |tx| {
            holds::<crate::server::ConnectServer>(
                tx,
                v.envelope.signer,
                v.envelope.signed_at,
                &mut unreadable,
            )
        },
        |tx| revision(tx, &v.entry.id),
        |tx| {
            let last = last_serial(tx)?;
            if v.serial < last {
                return Err(ApplyError::OldCatalogue {
                    serial: v.serial,
                    last,
                });
            }
            tx.execute(
                "INSERT OR REPLACE INTO connect_servers
                 (server, serial, client_id, tools_off, signer, signed_at, nonce, applied_at,
                  message, signature)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    v.entry.id,
                    i64::try_from(v.serial).unwrap_or(i64::MAX),
                    v.client_id,
                    serde_json::to_string(&v.tools_off).unwrap_or_else(|_| "[]".into()),
                    signer,
                    v.envelope.signed_at,
                    v.envelope.nonce.as_slice(),
                    now_ms,
                    message,
                    signature
                ],
            )?;
            tx.execute(
                "INSERT INTO connect_state (id, last_serial) VALUES (1, ?1)
                 ON CONFLICT (id) DO UPDATE SET last_serial = MAX(last_serial, ?1)",
                [i64::try_from(v.serial).unwrap_or(i64::MAX)],
            )?;
            Ok(())
        },
        in_force,
    );
    unreadable_or(result, unreadable)
}

/// Applies a verified `dn-connect-remove v1`: the same transaction, the row deleted. A server
/// the Node doesn't have is [`ApplyError::UnknownServer`] and spends no nonce.
pub fn apply_remove(
    conn: &Connection,
    envelope: &signed::Envelope,
    server: &str,
    now_ms: i64,
    in_force: impl FnOnce(),
) -> Result<(), ApplyError> {
    let signer = envelope.signer.to_hex();
    let mut unreadable = None;
    let result = signed::apply::<ApplyError>(
        conn,
        &Nonce {
            signer: &signer,
            nonce: envelope.nonce,
            replaces: envelope.replaces,
        },
        now_ms,
        |tx| {
            holds::<crate::remove::ConnectRemove>(
                tx,
                envelope.signer,
                envelope.signed_at,
                &mut unreadable,
            )
        },
        |tx| revision(tx, server),
        |tx| {
            if tx.execute("DELETE FROM connect_servers WHERE server = ?1", [server])? == 0 {
                return Err(ApplyError::UnknownServer(server.to_owned()));
            }
            Ok(())
        },
        in_force,
    );
    unreadable_or(result, unreadable)
}

/// What [`apply_remove`] would say about the revision and the nonce, read-only and without
/// spending anything: a removal that names an older revision is `Superseded`, one whose nonce
/// was already used is `Replayed`. The Node asks before it ends a sign-in, so a stale or
/// replayed removal can't wipe the current tokens and then be refused.
pub fn check_remove(
    conn: &Connection,
    envelope: &signed::Envelope,
    server: &str,
    now_ms: i64,
) -> Result<(), ApplyError> {
    if revision(conn, server)? != envelope.replaces {
        return Err(ApplyRefusal::Superseded.into());
    }
    // Nonces past their expiry are pruned by an apply, so they don't count here either.
    let recorded: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sync_signed_nonces
         WHERE signer = ?1 AND nonce = ?2 AND expires_at >= ?3)",
        rusqlite::params![envelope.signer.to_hex(), envelope.nonce.as_slice(), now_ms],
        |r| r.get(0),
    )?;
    if recorded {
        return Err(ApplyRefusal::Replayed.into());
    }
    Ok(())
}

/// Applies a verified `dn-connect-signin v1`: only its nonce is recorded, so a start is used
/// once. Nothing else is written; the pending sign-in lives in the Node's memory.
pub fn apply_signin(
    conn: &Connection,
    envelope: &signed::Envelope,
    now_ms: i64,
) -> Result<(), ApplyError> {
    let signer = envelope.signer.to_hex();
    let mut unreadable = None;
    let result = signed::apply::<ApplyError>(
        conn,
        &Nonce {
            signer: &signer,
            nonce: envelope.nonce,
            replaces: None,
        },
        now_ms,
        |tx| {
            holds::<crate::signin::ConnectSignin>(
                tx,
                envelope.signer,
                envelope.signed_at,
                &mut unreadable,
            )
        },
        |_| Ok(None),
        |_| Ok(()),
        || {},
    );
    unreadable_or(result, unreadable)
}

/// Applies a verified `dn-connect-callback v1`: its nonce is recorded and `check` runs, in
/// the one transaction. `check` is where the Node takes the pending sign-in out of its
/// memory and runs [`crate::signin::check_callback`] on it, so a callback is used once: a
/// replay finds its nonce spent, and a second callback finds no pending sign-in. A refusal
/// from `check` rolls the nonce back; the pending sign-in stays gone.
pub fn apply_callback(
    conn: &Connection,
    envelope: &signed::Envelope,
    now_ms: i64,
    check: impl FnOnce() -> Result<(), crate::Refusal>,
) -> Result<(), ApplyError> {
    let signer = envelope.signer.to_hex();
    let mut unreadable = None;
    let result = signed::apply::<ApplyError>(
        conn,
        &Nonce {
            signer: &signer,
            nonce: envelope.nonce,
            replaces: None,
        },
        now_ms,
        |tx| {
            holds::<crate::signin::ConnectCallback>(
                tx,
                envelope.signer,
                envelope.signed_at,
                &mut unreadable,
            )
        },
        |_| Ok(None),
        |_| check().map_err(ApplyError::Refused),
        || {},
    );
    unreadable_or(result, unreadable)
}

/// [`signed::signer_holds`], keeping a read error out of the "left the group" answer.
fn holds<K: signed::Kind>(
    tx: &Connection,
    signer: DeviceId,
    signed_at: i64,
    unreadable: &mut Option<String>,
) -> bool {
    match signed::signer_holds::<K>(tx, signer, signed_at) {
        Ok(holds) => holds,
        Err(e) => {
            *unreadable = Some(e);
            false
        }
    }
}

fn unreadable_or(
    result: Result<(), ApplyError>,
    unreadable: Option<String>,
) -> Result<(), ApplyError> {
    match (result, unreadable) {
        (Err(ApplyError::Apply(ApplyRefusal::NotAMember)), Some(e)) => {
            Err(ApplyError::Unavailable(e))
        }
        (r, _) => r,
    }
}

/// The revision as the Node shows it to a device.
pub fn revision_hex(nonce: &[u8; 16]) -> String {
    hex(nonce)
}
