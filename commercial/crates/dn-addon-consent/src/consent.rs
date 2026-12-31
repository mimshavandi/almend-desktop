// SPDX-License-Identifier: Elastic-2.0
//! A Node's add-on consent, signed on a paired desktop (ADR-0014 §6a): storing a consent
//! that passed every earlier check (steps 7 and 8, in one transaction), and reading it back.
//!
//! Checking the message and its signature is the caller's; this module only stores. The
//! columns beside `message` and `signature` are a copy for lists: nothing grants from them.
//! The nonce is recorded in dn-sync's table that every signed message kind shares
//! ([`dn_sync_engine::signed`]); the consent is its first caller.

use dn_plugin_api::PluginId;
use dn_sync_engine::signed::{self, ApplyRefusal};
use rusqlite::{Connection, OptionalExtension, params};

/// A consent that passed checks 1 to 6, with the fields its message names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedConsent {
    pub plugin: PluginId,
    /// The signer's device id, lowercase hex.
    pub signer: String,
    /// Unix milliseconds, on the signer's clock.
    pub signed_at: i64,
    pub version: String,
    pub manifest_sha256: [u8; 32],
    pub nonce: [u8; 16],
    /// The last applied nonce the desktop was shown, or `None` when it was shown none.
    pub replaces: Option<[u8; 16]>,
    /// The signed bytes and the signature, as received.
    pub message: Vec<u8>,
    pub signature: Vec<u8>,
}

/// The consent in force for one add-on, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredConsent {
    pub plugin: PluginId,
    pub signer: String,
    pub signed_at: i64,
    pub version: String,
    pub manifest_sha256: [u8; 32],
    pub nonce: [u8; 16],
    pub message: Vec<u8>,
    pub signature: Vec<u8>,
    /// Unix milliseconds, on the Node's clock.
    pub applied_at: i64,
}

/// Why a consent wasn't applied. Nothing changed. The generic refusals of
/// [`dn_sync_engine::signed::apply`], said for a consent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsentRefusal {
    /// The signer isn't a device id in its one canonical form (32 lowercase hex digits).
    Malformed,
    /// The signer stopped being a current member, or `signed_at` is now before it joined.
    NotAMember,
    /// `replaces` isn't the add-on's last applied nonce: another desktop changed it meanwhile.
    Superseded,
    /// The nonce was recorded already (by any signed message kind).
    Replayed,
    /// The signer, or the Node, holds as many live nonces as it may; room frees up at
    /// `room_at_ms` (Unix milliseconds, the Node's clock).
    TooMany { room_at_ms: i64 },
    /// The database failed.
    Storage(String),
}

impl ConsentRefusal {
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

impl std::fmt::Display for ConsentRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed => f.write_str("the signer isn't a device id in its canonical form"),
            Self::NotAMember => f.write_str("the desktop that signed it isn't a member any more"),
            Self::Superseded => {
                f.write_str("another desktop changed this add-on's consent meanwhile")
            }
            Self::Replayed => f.write_str("this consent was applied already"),
            Self::TooMany { room_at_ms } => write!(
                f,
                "too many consents were applied in the last 20 minutes; room frees up at \
                 {room_at_ms} (Unix ms)"
            ),
            Self::Storage(e) => write!(f, "the Node's database failed: {e}"),
        }
    }
}

impl std::error::Error for ConsentRefusal {}

impl From<rusqlite::Error> for ConsentRefusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

impl From<ApplyRefusal> for ConsentRefusal {
    fn from(r: ApplyRefusal) -> Self {
        match r {
            ApplyRefusal::Malformed => Self::Malformed,
            ApplyRefusal::NotAMember => Self::NotAMember,
            ApplyRefusal::Superseded => Self::Superseded,
            ApplyRefusal::Replayed => Self::Replayed,
            ApplyRefusal::TooMany { room_at_ms } => Self::TooMany { room_at_ms },
            ApplyRefusal::Storage(e) => Self::Storage(e),
        }
    }
}

/// Steps 7 and 8, through [`dn_sync_engine::signed::apply`] (one `BEGIN IMMEDIATE` transaction):
/// `still_valid` (the caller checks membership and `added_at` again on the open transaction
/// it's handed, with [`dn_sync_engine::signed::signer_holds`]; it must not lock the connection
/// again) refuses with [`ConsentRefusal::NotAMember`]; `replaces` must be the tombstone's
/// nonce, `None` only for an add-on that never had a consent; the nonce mustn't be recorded;
/// the signer and the Node must have room. Then it records the nonce, replaces the consent
/// in force and writes the tombstone. All of it, or none.
///
/// `in_force` replaces the add-on's live grants (and what goes with them) with the ones
/// this consent grants. It runs only after the commit succeeded, and before this returns,
/// while `conn` is still borrowed: a caller that holds the connection's lock holds it
/// through both, so a removal of the signer (which drops the grants under the same lock)
/// comes before the commit, and refuses it, or after the live grants are replaced, and
/// drops them. Never between.
pub fn apply_consent(
    conn: &Connection,
    consent: &SignedConsent,
    now_ms: i64,
    still_valid: impl FnOnce(&Connection) -> bool,
    in_force: impl FnOnce(),
) -> Result<(), ConsentRefusal> {
    let nonce = signed::Nonce {
        signer: &consent.signer,
        nonce: consent.nonce,
        replaces: consent.replaces,
    };
    signed::apply(
        conn,
        &nonce,
        now_ms,
        still_valid,
        |tx| last_nonce(tx, &consent.plugin),
        |tx| {
            tx.execute(
                "INSERT OR REPLACE INTO app_addon_signed_consent (plugin_id, signer, signed_at,
                    version, manifest_sha256, nonce, message, signature, applied_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    consent.plugin.as_str(),
                    consent.signer,
                    consent.signed_at,
                    consent.version,
                    consent.manifest_sha256.as_slice(),
                    consent.nonce.as_slice(),
                    consent.message,
                    consent.signature,
                    now_ms,
                ],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO app_addon_consent_tombstone (plugin_id, nonce)
                 VALUES (?1, ?2)",
                params![consent.plugin.as_str(), consent.nonce.as_slice()],
            )?;
            Ok(())
        },
        in_force,
    )
}

/// The consent in force for `plugin`, as stored. A stored value of the wrong size is an
/// error, never skipped.
pub fn signed_consent(
    conn: &Connection,
    plugin: &PluginId,
) -> rusqlite::Result<Option<StoredConsent>> {
    conn.query_row(
        "SELECT signer, signed_at, version, manifest_sha256, nonce, message, signature,
            applied_at
         FROM app_addon_signed_consent WHERE plugin_id = ?1",
        [plugin.as_str()],
        |r| {
            Ok(StoredConsent {
                plugin: plugin.clone(),
                signer: r.get(0)?,
                signed_at: r.get(1)?,
                version: r.get(2)?,
                manifest_sha256: fixed(r.get(3)?, 3)?,
                nonce: fixed(r.get(4)?, 4)?,
                message: r.get(5)?,
                signature: r.get(6)?,
                applied_at: r.get(7)?,
            })
        },
    )
    .optional()
}

/// The nonce of the last consent applied for `plugin` (its tombstone), kept after "Delete
/// all"; `None` if it never had one.
pub fn last_nonce(conn: &Connection, plugin: &PluginId) -> rusqlite::Result<Option<[u8; 16]>> {
    conn.query_row(
        "SELECT nonce FROM app_addon_consent_tombstone WHERE plugin_id = ?1",
        [plugin.as_str()],
        |r| fixed(r.get(0)?, 0),
    )
    .optional()
}

fn fixed<const N: usize>(v: Vec<u8>, col: usize) -> rusqlite::Result<[u8; N]> {
    let len = v.len();
    v.try_into().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            col,
            rusqlite::types::Type::Blob,
            format!("{len} bytes where {N} were expected").into(),
        )
    })
}

/// A device removed from a Node: deletes every consent in force that `signer` (its device
/// id, lowercase hex) signed, and returns the add-ons it was for, whose grants the Node then
/// sets to none (ADR-0014 §6a). The Node runs it in the transaction that removes the device.
/// The nonces and tombstones stay, so none of its consents can be applied again.
pub fn forget_signer(conn: &Connection, signer: &str) -> rusqlite::Result<Vec<PluginId>> {
    let mut stmt =
        conn.prepare("DELETE FROM app_addon_signed_consent WHERE signer = ?1 RETURNING plugin_id")?;
    let ids = stmt
        .query_map([signer], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // A stored id that no longer parses was never a loaded add-on, so it has no grants to
    // zero, and it must not keep a lost device from being removed.
    Ok(ids
        .into_iter()
        .filter_map(|id| PluginId::new(&id).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_addons::store;
    use dn_sync_engine::signed::{NONCE_KEPT_MS, NONCES_PER_SIGNER, NONCES_TOTAL, prune_nonces};

    fn db() -> Connection {
        dn_store::open_in_memory(&[
            dn_store::MigrationSet::new("sync", dn_sync::migrations()),
            dn_store::MigrationSet::new("app_addons", store::migrations()),
        ])
        .unwrap()
    }

    fn id(s: &str) -> PluginId {
        PluginId::new(s).unwrap()
    }

    /// A short name stands for a device id: repeated to its 32 hex digits.
    fn device(name: &str) -> String {
        name.repeat(32 / name.len())
    }

    fn consent(plugin: &str, signer: &str, nonce: u128, replaces: Option<u128>) -> SignedConsent {
        SignedConsent {
            plugin: id(plugin),
            signer: device(signer),
            signed_at: 1_000,
            version: "1.0.0".into(),
            manifest_sha256: [7; 32],
            nonce: nonce.to_be_bytes(),
            replaces: replaces.map(u128::to_be_bytes),
            message: b"dn-addon-consent v1\n{}".to_vec(),
            signature: vec![1; 64],
        }
    }

    fn nonces(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM sync_signed_nonces", [], |r| r.get(0))
            .unwrap()
    }

    /// The signer is how a removed device's consents are found and how its cap counts, so
    /// only the canonical form passes.
    #[test]
    fn a_signer_must_be_a_canonical_device_id() {
        let c = db();
        for bad in [
            "AA".repeat(16),
            "aa".into(),
            "a".repeat(33),
            "zz".repeat(16),
        ] {
            let mut x = consent("diary", "aa", 1, None);
            x.signer = bad;
            let e = apply_consent(&c, &x, 10, |_| true, || {}).unwrap_err();
            assert_eq!(e, ConsentRefusal::Malformed);
            assert_eq!(e.code(), Some("malformed"));
        }
        assert_eq!(nonces(&c), 0);
    }

    #[test]
    fn a_consent_applies_once_and_its_replay_is_refused() {
        let c = db();
        let first = consent("diary", "aa", 1, None);
        apply_consent(&c, &first, 10, |_| true, || {}).unwrap();
        let stored = signed_consent(&c, &id("diary")).unwrap().unwrap();
        assert_eq!(stored.nonce, first.nonce);
        assert_eq!(stored.message, first.message);
        assert_eq!(stored.applied_at, 10);
        assert_eq!(last_nonce(&c, &id("diary")).unwrap(), Some(first.nonce));
        // The same bytes again: `replaces` no longer matches.
        assert_eq!(
            apply_consent(&c, &first, 11, |_| true, || {}),
            Err(ConsentRefusal::Superseded)
        );
        // A consent naming the tombstone but reusing a recorded nonce.
        let reused = consent("diary", "aa", 1, Some(1));
        let e = apply_consent(&c, &reused, 12, |_| true, || {}).unwrap_err();
        assert_eq!((e.code(), e), (Some("replayed"), ConsentRefusal::Replayed));
        // The next one follows the last applied.
        apply_consent(&c, &consent("diary", "aa", 2, Some(1)), 13, |_| true, || {}).unwrap();
        assert_eq!(
            last_nonce(&c, &id("diary")).unwrap(),
            Some(2u128.to_be_bytes())
        );
    }

    #[test]
    fn a_wrong_replaces_is_superseded_and_null_passes_only_for_a_first_consent() {
        let c = db();
        let e = apply_consent(&c, &consent("diary", "aa", 1, Some(9)), 10, |_| true, || {})
            .unwrap_err();
        assert_eq!(e.code(), Some("superseded"));
        apply_consent(&c, &consent("diary", "aa", 1, None), 10, |_| true, || {}).unwrap();
        assert_eq!(
            apply_consent(&c, &consent("diary", "aa", 2, Some(9)), 11, |_| true, || {}),
            Err(ConsentRefusal::Superseded)
        );
        // Delete all clears the consent in force, never the tombstone or the nonces: a null
        // `replaces` is still refused.
        store::delete_all(&c).unwrap();
        assert_eq!(signed_consent(&c, &id("diary")).unwrap(), None);
        assert_eq!(
            last_nonce(&c, &id("diary")).unwrap(),
            Some(1u128.to_be_bytes())
        );
        assert_eq!(nonces(&c), 1);
        assert_eq!(
            apply_consent(&c, &consent("diary", "aa", 3, None), 12, |_| true, || {}),
            Err(ConsentRefusal::Superseded)
        );
        // So is deleting the one add-on.
        apply_consent(&c, &consent("diary", "aa", 3, Some(1)), 12, |_| true, || {}).unwrap();
        store::delete_plugin(&c, "diary").unwrap();
        assert_eq!(signed_consent(&c, &id("diary")).unwrap(), None);
        assert_eq!(
            last_nonce(&c, &id("diary")).unwrap(),
            Some(3u128.to_be_bytes())
        );
        assert_eq!(nonces(&c), 2);
        // Another add-on's first consent still passes with null.
        apply_consent(&c, &consent("brief", "aa", 4, None), 13, |_| true, || {}).unwrap();
    }

    #[test]
    fn a_failing_membership_check_leaves_nothing() {
        let c = db();
        let e =
            apply_consent(&c, &consent("diary", "aa", 1, None), 10, |_| false, || {}).unwrap_err();
        assert_eq!(e.code(), Some("not_a_member"));
        assert_eq!(signed_consent(&c, &id("diary")).unwrap(), None);
        assert_eq!(last_nonce(&c, &id("diary")).unwrap(), None);
        assert_eq!(nonces(&c), 0);
        // The add-on can still have its first consent.
        apply_consent(&c, &consent("diary", "aa", 1, None), 10, |_| true, || {}).unwrap();
    }

    /// A stored id that no longer parses never keeps a device from being removed.
    #[test]
    fn a_bad_stored_plugin_id_does_not_block_removal() {
        let c = db();
        apply_consent(&c, &consent("diary", "aa", 1, None), 10, |_| true, || {}).unwrap();
        c.execute(
            "INSERT INTO app_addon_signed_consent (plugin_id, signer, signed_at, version,
                manifest_sha256, nonce, message, signature, applied_at)
             VALUES ('Bad Id!', ?1, 0, '1', x'00', x'00', x'00', x'00', 0)",
            [device("aa")],
        )
        .unwrap();
        let gone = forget_signer(&c, &device("aa")).unwrap();
        assert_eq!(gone, vec![id("diary")]);
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM app_addon_signed_consent", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            0
        );
    }

    /// A removed device's consents go, and only its own; the nonces and tombstones stay, so
    /// none of them can be applied again.
    #[test]
    fn forgetting_a_signer_deletes_only_its_consents() {
        let c = db();
        apply_consent(&c, &consent("diary", "aa", 1, None), 10, |_| true, || {}).unwrap();
        apply_consent(&c, &consent("brief", "aa", 2, None), 10, |_| true, || {}).unwrap();
        apply_consent(&c, &consent("notes", "bb", 3, None), 10, |_| true, || {}).unwrap();
        let mut gone = forget_signer(&c, &device("aa")).unwrap();
        gone.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        assert_eq!(gone, vec![id("brief"), id("diary")]);
        assert_eq!(signed_consent(&c, &id("diary")).unwrap(), None);
        assert_eq!(signed_consent(&c, &id("brief")).unwrap(), None);
        assert_eq!(
            signed_consent(&c, &id("notes")).unwrap().unwrap().signer,
            device("bb")
        );
        assert_eq!(nonces(&c), 3);
        for (plugin, nonce) in [("diary", 1u128), ("brief", 2), ("notes", 3)] {
            assert_eq!(
                last_nonce(&c, &id(plugin)).unwrap(),
                Some(nonce.to_be_bytes())
            );
        }
        // The same consent again is refused: its tombstone and its nonce are kept.
        assert_eq!(
            apply_consent(&c, &consent("diary", "aa", 1, None), 11, |_| true, || {}),
            Err(ConsentRefusal::Superseded)
        );
        assert_eq!(
            apply_consent(&c, &consent("diary", "aa", 1, Some(1)), 11, |_| true, || {}),
            Err(ConsentRefusal::Replayed)
        );
        // A signer with none is nothing to forget.
        assert!(forget_signer(&c, "cc").unwrap().is_empty());
    }

    /// Fills `signer`'s nonces directly, expiring from `expires_from` on, one ms apart.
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
    fn at_a_cap_a_consent_is_refused_and_no_live_nonce_is_evicted() {
        let c = db();
        let now = 1_000;
        fill(&c, &device("aa"), NONCES_PER_SIGNER, 1_000_000, now + 500);
        let e =
            apply_consent(&c, &consent("diary", "aa", 1, None), now, |_| true, || {}).unwrap_err();
        assert_eq!(
            e,
            ConsentRefusal::TooMany {
                room_at_ms: now + 501
            }
        );
        assert_eq!(e.code(), Some("too_many"));
        assert_eq!(nonces(&c), NONCES_PER_SIGNER);
        assert_eq!(last_nonce(&c, &id("diary")).unwrap(), None);
        // Another signer has room, until the Node's total is reached.
        apply_consent(&c, &consent("diary", "bb", 1, None), now, |_| true, || {}).unwrap();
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
        assert_eq!(nonces(&c), NONCES_TOTAL);
        let e =
            apply_consent(&c, &consent("brief", "cc", 2, None), now, |_| true, || {}).unwrap_err();
        assert_eq!(
            e,
            ConsentRefusal::TooMany {
                room_at_ms: now + 101
            }
        );
        assert_eq!(nonces(&c), NONCES_TOTAL);
        assert_eq!(signed_consent(&c, &id("brief")).unwrap(), None);
    }

    #[test]
    fn nonces_past_their_expiry_are_pruned_before_the_insert() {
        let c = db();
        fill(&c, &device("aa"), NONCES_PER_SIGNER, 1_000_000, 500);
        // Past 500 the oldest has expired: room for one.
        apply_consent(&c, &consent("diary", "aa", 1, None), 501, |_| true, || {}).unwrap();
        assert_eq!(nonces(&c), NONCES_PER_SIGNER);
        let expires: i64 = c
            .query_row(
                "SELECT expires_at FROM sync_signed_nonces WHERE nonce = ?1",
                [1u128.to_be_bytes().as_slice()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(expires, 501 + NONCE_KEPT_MS);
        assert_eq!(
            prune_nonces(&c, 502 + NONCE_KEPT_MS).unwrap(),
            NONCES_PER_SIGNER as usize
        );
        assert_eq!(nonces(&c), 0);
    }
}
