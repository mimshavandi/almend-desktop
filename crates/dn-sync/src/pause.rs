//! Pause all background jobs on a Node, as a signed message from a paired desktop
//! (ADR-0014 §6a, "Pause all background jobs on a Node"): `dn-node-pause v1`, a kind of the
//! shared envelope ([`crate::signed`]) with one field of its own, `paused`.
//!
//! The Node verifies with [`verify`] (the envelope's steps, then the clock bounds) and
//! applies with [`apply`]: the latest signature wins, an unpause is the only thing that can
//! be superseded, and the whole of it is one transaction with the nonce and the membership
//! check. Putting the pause in force (the jobs scheduler's flag) is the caller's, through
//! `in_force`, once the commit succeeded.

use crate::devices::DeviceKind;
use crate::identity::{DeviceId, DeviceKeys};
use crate::signed::{self, ApplyRefusal, Ctx, Envelope, Kind, Nonce, Refusal};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::json;

/// The most a pause message may be.
pub const MAX_MESSAGE: usize = 1024;
/// How far ahead of the Node's clock `signed_at` may be: one desktop with a fast clock
/// mustn't be able to pin the state and block every other device's later message.
pub const AHEAD_MS: i64 = 5 * 60 * 1000;

/// `dn-node-pause v1`, signed by a desktop.
pub struct SetPaused;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    paused: bool,
}

impl Kind for SetPaused {
    const LABEL: &'static str = "dn-node-pause";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = bool;
    fn parse(fields: serde_json::Value) -> Result<bool, String> {
        serde_json::from_value::<Wire>(fields)
            .map(|w| w.paused)
            .map_err(|e| e.to_string())
    }
}

/// A pause message as a desktop sends it, and its signature. `replaces` is always `null`:
/// pause has no chain, the latest signature wins.
pub fn sign_pause(
    keys: &DeviceKeys,
    node: DeviceId,
    paused: bool,
    signed_at: i64,
    nonce: [u8; 16],
) -> Result<(Vec<u8>, [u8; 64]), String> {
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let body = json!({
        "node": node.to_hex(), "signer": keys.id().to_hex(),
        "signed_at": signed_at, "nonce": hex(&nonce),
        "replaces": null, "paused": paused,
    });
    signed::sign::<SetPaused>(keys, &body)
}

/// Why a pause message wasn't applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PauseRefusal {
    /// Steps 1 to 4 of the shared envelope.
    Envelope(Refusal),
    /// `replaces` was written as a nonce: pause has no chain.
    Chained,
    /// `signed_at` is more than 5 minutes ahead of the Node's clock.
    Ahead,
    /// `signed_at` is older than the freshness window.
    Stale,
    /// An unpause no later than the last applied message.
    Superseded,
    /// The shared apply's refusals (membership, replay, caps, storage).
    Apply(ApplyRefusal),
}

impl PauseRefusal {
    /// The refusal code on the paired channel; `None` for a database failure.
    pub fn code(&self) -> Option<&'static str> {
        Some(match self {
            Self::Envelope(Refusal::Malformed(_)) | Self::Chained => "malformed",
            Self::Envelope(Refusal::WrongNode) => "wrong_node",
            Self::Envelope(Refusal::NotAMember | Refusal::BeforePairing { .. }) => "not_a_member",
            Self::Envelope(Refusal::SignerKind(_)) => "signer_kind",
            Self::Envelope(Refusal::BadSignature) => "bad_signature",
            Self::Envelope(Refusal::Clock { .. }) | Self::Ahead => "clock",
            Self::Envelope(Refusal::Unavailable(_)) => return None,
            Self::Stale => "stale",
            Self::Superseded => "superseded",
            Self::Apply(a) => return a.code(),
        })
    }
}

impl std::fmt::Display for PauseRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Envelope(r) => r.fmt(f),
            Self::Chained => f.write_str("a pause message has no `replaces`"),
            Self::Ahead => {
                f.write_str("it was signed more than 5 minutes ahead of the Node's clock")
            }
            Self::Stale => f.write_str("it was signed more than 10 minutes ago"),
            Self::Superseded => f.write_str("another device changed this meanwhile"),
            Self::Apply(a) => a.fmt(f),
        }
    }
}

impl std::error::Error for PauseRefusal {}

impl From<ApplyRefusal> for PauseRefusal {
    fn from(a: ApplyRefusal) -> Self {
        Self::Apply(a)
    }
}

impl From<rusqlite::Error> for PauseRefusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Apply(ApplyRefusal::Storage(e.to_string()))
    }
}

/// Steps 1 to 4 of the envelope, then the clock bounds, then the field: `Ok` is the
/// envelope and what the message sets.
pub fn verify(
    message: &[u8],
    signature: &[u8],
    ctx: &Ctx<'_>,
) -> Result<(Envelope, bool), PauseRefusal> {
    let opened = signed::open_envelope::<SetPaused>(message).map_err(PauseRefusal::Envelope)?;
    signed::check_signer::<SetPaused>(&opened.envelope, message, signature, ctx)
        .map_err(PauseRefusal::Envelope)?;
    let at = opened.envelope.signed_at;
    if at > ctx.now_ms.saturating_add(AHEAD_MS) {
        return Err(PauseRefusal::Ahead);
    }
    if at < ctx.now_ms.saturating_sub(signed::WINDOW_MS) {
        return Err(PauseRefusal::Stale);
    }
    let (envelope, paused) = opened
        .payload::<SetPaused>()
        .map_err(PauseRefusal::Envelope)?;
    if envelope.replaces.is_some() {
        return Err(PauseRefusal::Chained);
    }
    Ok((envelope, paused))
}

pub(crate) const MIGRATION: &str = "
-- The Node's pause switch, as the last applied pause message set it (one row).
-- `ordered_at` is the highest `signed_at` applied: an unpause no later than it is refused.
CREATE TABLE sync_pause (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    paused     INTEGER NOT NULL,
    ordered_at INTEGER NOT NULL,
    signer     TEXT    NOT NULL,
    signed_at  INTEGER NOT NULL
);
";

/// What the last applied pause message set, and who and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PauseState {
    pub paused: bool,
    /// The device that set it (hex) and when it signed (Unix ms).
    pub signer: String,
    pub signed_at: i64,
}

/// The state, or `None` if no pause message was ever applied.
pub fn state(conn: &Connection) -> rusqlite::Result<Option<PauseState>> {
    conn.query_row(
        "SELECT paused, signer, signed_at FROM sync_pause WHERE id = 1",
        [],
        |r| {
            Ok(PauseState {
                paused: r.get::<_, i64>(0)? != 0,
                signer: r.get(1)?,
                signed_at: r.get(2)?,
            })
        },
    )
    .optional()
}

/// Applies a verified message in one transaction (steps of [`signed::apply`]: membership
/// again, the nonce, the caps), with the ordering rules:
/// - a message later than every applied one sets the state;
/// - one that isn't later still pauses if the state is unpaused, and succeeds without
///   change if it is paused already: pausing twice is harmless;
/// - an unpause that isn't later is [`PauseRefusal::Superseded`].
///
/// `set_flag(tx, paused)` runs inside the transaction, every time the message succeeds, with
/// the state to hold: if it fails, nothing is committed and the refusal is a storage
/// failure, so a desktop is never told "paused" while jobs keep running. `in_force(paused)`
/// runs once the commit succeeded, while `conn` is still borrowed. Returns the state now
/// held: who set it and when, which for an idempotent pause is the earlier message's.
pub fn apply(
    conn: &Connection,
    envelope: &Envelope,
    paused: bool,
    now_ms: i64,
    set_flag: impl FnOnce(&Connection, bool) -> Result<(), String>,
    in_force: impl FnOnce(bool),
) -> Result<PauseState, PauseRefusal> {
    let signer = envelope.signer.to_hex();
    let result = std::cell::RefCell::new(None);
    let unreadable = std::cell::RefCell::new(None);
    let nonce = Nonce {
        signer: &signer,
        nonce: envelope.nonce,
        replaces: None,
    };
    let applied = signed::apply::<PauseRefusal>(
        conn,
        &nonce,
        now_ms,
        |tx| match signed::signer_holds::<SetPaused>(tx, envelope.signer, envelope.signed_at) {
            Ok(holds) => holds,
            Err(e) => {
                *unreadable.borrow_mut() = Some(e);
                false
            }
        },
        |_| Ok(None),
        |tx| {
            let current = state_and_order(tx)?;
            let at = envelope.signed_at;
            let (now_paused, write) = match current {
                None => (paused, true),
                Some((_, ordered)) if at > ordered => (paused, true),
                Some((cur, _)) if paused && !cur => (true, true),
                Some((cur, _)) if paused && cur => (true, false),
                Some(_) => return Err(PauseRefusal::Superseded),
            };
            let held = if write {
                let ordered = current.map_or(at, |(_, o)| o.max(at));
                tx.execute(
                    "INSERT OR REPLACE INTO sync_pause (id, paused, ordered_at, signer, signed_at)
                     VALUES (1, ?1, ?2, ?3, ?4)",
                    params![i64::from(now_paused), ordered, signer, at],
                )?;
                PauseState {
                    paused: now_paused,
                    signer: signer.clone(),
                    signed_at: at,
                }
            } else {
                state(tx)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?
            };
            set_flag(tx, now_paused).map_err(|e| PauseRefusal::Apply(ApplyRefusal::Storage(e)))?;
            *result.borrow_mut() = Some(held);
            Ok(())
        },
        || in_force(paused_now(&result)),
    );
    match (applied, unreadable.into_inner()) {
        (Ok(()), _) => {
            Ok(result
                .into_inner()
                .ok_or(PauseRefusal::Apply(ApplyRefusal::Storage(
                    "applied with no state".into(),
                )))?)
        }
        (Err(_), Some(cause)) => Err(PauseRefusal::Apply(ApplyRefusal::Storage(cause))),
        (Err(e), None) => Err(e),
    }
}

fn paused_now(r: &std::cell::RefCell<Option<PauseState>>) -> bool {
    r.borrow().as_ref().is_some_and(|s| s.paused)
}

fn state_and_order(conn: &Connection) -> rusqlite::Result<Option<(bool, i64)>> {
    conn.query_row(
        "SELECT paused, ordered_at FROM sync_pause WHERE id = 1",
        [],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)),
    )
    .optional()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceList;
    use dn_store::MigrationSet;

    const NOW: i64 = 1_800_000_000_000;

    struct W {
        conn: Connection,
        node: DeviceKeys,
        laptop: DeviceKeys,
        office: DeviceKeys,
    }

    fn world() -> W {
        let conn =
            dn_store::open_in_memory(&[MigrationSet::new("sync", crate::migrations())]).unwrap();
        let node = DeviceKeys::generate().unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        let office = DeviceKeys::generate().unwrap();
        DeviceList::add(&conn, &node.public(), "Node", DeviceKind::Node, None, 0).unwrap();
        DeviceList::add(
            &conn,
            &laptop.public(),
            "Laptop",
            DeviceKind::Desktop,
            None,
            1,
        )
        .unwrap();
        DeviceList::add(
            &conn,
            &office.public(),
            "Office",
            DeviceKind::Desktop,
            None,
            1,
        )
        .unwrap();
        W {
            conn,
            node,
            laptop,
            office,
        }
    }

    fn send(w: &W, by: &DeviceKeys, paused: bool, at: i64, n: u8) -> Result<bool, PauseRefusal> {
        let (m, s) = sign_pause(by, w.node.id(), paused, at, [n; 16]).unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        let (env, p) = verify(&m, &s, &ctx)?;
        apply(&w.conn, &env, p, NOW, |_, _| Ok(()), |_| {}).map(|s| s.paused)
    }

    #[test]
    fn a_desktop_pauses_and_resumes_and_the_state_says_who() {
        let w = world();
        assert_eq!(state(&w.conn).unwrap(), None);
        assert_eq!(send(&w, &w.laptop, true, NOW - 1000, 1), Ok(true));
        let s = state(&w.conn).unwrap().unwrap();
        assert_eq!(
            (s.paused, s.signer.as_str()),
            (true, w.laptop.id().to_hex().as_str())
        );
        assert_eq!(send(&w, &w.office, false, NOW, 2), Ok(false));
        assert!(!state(&w.conn).unwrap().unwrap().paused);
    }

    #[test]
    fn in_force_runs_after_the_commit_with_the_state_now_held() {
        let w = world();
        let (m, s) = sign_pause(&w.laptop, w.node.id(), true, NOW, [1; 16]).unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        let (env, p) = verify(&m, &s, &ctx).unwrap();
        let mut seen = None;
        apply(&w.conn, &env, p, NOW, |_, _| Ok(()), |v| seen = Some(v)).unwrap();
        assert_eq!(seen, Some(true));
        // A refused one never runs it.
        let (m, s) = sign_pause(&w.laptop, w.node.id(), false, NOW - 5000, [2; 16]).unwrap();
        let (env, p) = verify(&m, &s, &ctx).unwrap();
        let mut ran = false;
        assert_eq!(
            apply(&w.conn, &env, p, NOW, |_, _| Ok(()), |_| ran = true).map(|s| s.paused),
            Err(PauseRefusal::Superseded)
        );
        assert!(!ran);
    }

    #[test]
    fn only_an_unpause_can_be_superseded() {
        let w = world();
        send(&w, &w.laptop, true, NOW - 1000, 1).unwrap();
        // An older resume can't undo a newer pause, nor one signed at the same moment.
        assert_eq!(
            send(&w, &w.office, false, NOW - 2000, 2),
            Err(PauseRefusal::Superseded)
        );
        assert_eq!(
            send(&w, &w.office, false, NOW - 1000, 3),
            Err(PauseRefusal::Superseded)
        );
        assert!(state(&w.conn).unwrap().unwrap().paused);
        // Resume later, then an older pause still pauses (pausing twice is harmless).
        send(&w, &w.office, false, NOW - 500, 4).unwrap();
        assert_eq!(send(&w, &w.laptop, true, NOW - 3000, 5), Ok(true));
        assert!(state(&w.conn).unwrap().unwrap().paused);
        // ... but the order is kept: an unpause between them is still behind the latest.
        assert_eq!(
            send(&w, &w.office, false, NOW - 600, 6),
            Err(PauseRefusal::Superseded)
        );
        // A pause when already paused succeeds without change.
        assert_eq!(send(&w, &w.laptop, true, NOW - 4000, 7), Ok(true));
    }

    #[test]
    fn the_clock_is_bounded_both_ways() {
        let w = world();
        assert_eq!(
            send(&w, &w.laptop, true, NOW + AHEAD_MS + 1, 1),
            Err(PauseRefusal::Ahead)
        );
        assert!(send(&w, &w.laptop, true, NOW + AHEAD_MS, 2).is_ok());
        assert_eq!(
            send(&w, &w.laptop, true, NOW - signed::WINDOW_MS - 1, 3),
            Err(PauseRefusal::Stale)
        );
        assert_eq!(PauseRefusal::Ahead.code(), Some("clock"));
        assert_eq!(PauseRefusal::Stale.code(), Some("stale"));
    }

    #[test]
    fn a_fast_clock_cant_pin_the_state_by_much() {
        // The furthest ahead a message may be is 5 minutes, so an unpause from another
        // desktop is refused only for those few minutes, never for a day.
        let w = world();
        send(&w, &w.laptop, true, NOW + AHEAD_MS, 1).unwrap();
        assert_eq!(
            send(&w, &w.office, false, NOW, 2),
            Err(PauseRefusal::Superseded)
        );
        assert!(
            send(&w, &w.office, false, NOW + AHEAD_MS + 1, 3).is_err(),
            "too far ahead"
        );
    }

    #[test]
    fn who_may_send_it_and_what_must_be_in_it() {
        let w = world();
        // A removed device, a stranger, a Node and a phone can't.
        let stranger = DeviceKeys::generate().unwrap();
        assert!(matches!(
            send(&w, &stranger, true, NOW, 1),
            Err(PauseRefusal::Envelope(Refusal::NotAMember))
        ));
        let phone = DeviceKeys::generate().unwrap();
        DeviceList::add(
            &w.conn,
            &phone.public(),
            "Phone",
            DeviceKind::Phone,
            None,
            1,
        )
        .unwrap();
        assert!(matches!(
            send(&w, &phone, true, NOW, 2),
            Err(PauseRefusal::Envelope(Refusal::SignerKind(_)))
        ));
        // Another Node.
        let (m, s) = sign_pause(
            &w.laptop,
            DeviceKeys::generate().unwrap().id(),
            true,
            NOW,
            [3; 16],
        )
        .unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        assert_eq!(verify(&m, &s, &ctx).unwrap_err().code(), Some("wrong_node"));
        // `replaces` as a nonce, an extra field, a number for `paused`.
        let body = |extra: serde_json::Value| {
            let mut b = json!({"node": w.node.id().to_hex(), "signer": w.laptop.id().to_hex(),
                "signed_at": NOW, "nonce": "04".repeat(16), "replaces": null, "paused": true});
            for (k, v) in extra.as_object().unwrap() {
                b[k] = v.clone();
            }
            signed::sign::<SetPaused>(&w.laptop, &b).unwrap()
        };
        for bad in [
            json!({"replaces": "05".repeat(16)}),
            json!({"extra": 1}),
            json!({"paused": 1}),
        ] {
            let (m, s) = body(bad.clone());
            assert!(verify(&m, &s, &ctx).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_nonce_is_used_once_and_a_removed_signer_is_refused_at_apply_time() {
        let w = world();
        send(&w, &w.laptop, true, NOW - 100, 1).unwrap();
        assert_eq!(
            send(&w, &w.laptop, true, NOW - 100, 1),
            Err(PauseRefusal::Apply(ApplyRefusal::Replayed))
        );
        // Verified, then removed before it is applied.
        let (m, s) = sign_pause(&w.office, w.node.id(), false, NOW, [9; 16]).unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        let (env, p) = verify(&m, &s, &ctx).unwrap();
        DeviceList::remove(&w.conn, w.office.id(), NOW).unwrap();
        assert_eq!(
            apply(&w.conn, &env, p, NOW, |_, _| Ok(()), |_| {}).map(|s| s.paused),
            Err(PauseRefusal::Apply(ApplyRefusal::NotAMember))
        );
        assert!(state(&w.conn).unwrap().unwrap().paused);
        assert_eq!(
            PauseRefusal::Apply(ApplyRefusal::NotAMember).code(),
            Some("not_a_member")
        );
    }

    #[test]
    fn a_failing_flag_write_rolls_everything_back() {
        let w = world();
        let (m, s) = sign_pause(&w.laptop, w.node.id(), true, NOW, [1; 16]).unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        let (env, p) = verify(&m, &s, &ctx).unwrap();
        let mut ran = false;
        let r = apply(
            &w.conn,
            &env,
            p,
            NOW,
            |_, _| Err("disk full".into()),
            |_| ran = true,
        );
        assert!(matches!(
            r,
            Err(PauseRefusal::Apply(ApplyRefusal::Storage(_)))
        ));
        assert!(!ran);
        assert_eq!(state(&w.conn).unwrap(), None, "no state kept");
        // The nonce wasn't spent: the same message works once the write does.
        assert!(apply(&w.conn, &env, p, NOW, |_, _| Ok(()), |_| {}).is_ok());
    }

    #[test]
    fn an_idempotent_pause_answers_with_the_earlier_who_and_when() {
        let w = world();
        send(&w, &w.laptop, true, NOW - 1000, 1).unwrap();
        let (m, s) = sign_pause(&w.office, w.node.id(), true, NOW - 5000, [2; 16]).unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        let (env, p) = verify(&m, &s, &ctx).unwrap();
        let held = apply(
            &w.conn,
            &env,
            p,
            NOW,
            |_, v| {
                assert!(v);
                Ok(())
            },
            |_| {},
        )
        .unwrap();
        assert_eq!(held.signer, w.laptop.id().to_hex());
        assert_eq!(held.signed_at, NOW - 1000);
    }

    #[test]
    fn a_device_list_that_cant_be_read_isnt_not_a_member() {
        let w = world();
        let (m, s) = sign_pause(&w.laptop, w.node.id(), true, NOW, [1; 16]).unwrap();
        let ctx = Ctx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
        };
        let (env, p) = verify(&m, &s, &ctx).unwrap();
        w.conn
            .execute_batch("ALTER TABLE sync_devices RENAME TO gone")
            .unwrap();
        let r = apply(&w.conn, &env, p, NOW, |_, _| Ok(()), |_| {});
        assert!(
            matches!(r, Err(PauseRefusal::Apply(ApplyRefusal::Storage(_)))),
            "{r:?}"
        );
    }
}
