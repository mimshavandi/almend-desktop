//! What an artifact may do beyond rendering (ADR-0024 §4): the person's answer per artifact and
//! item (`artifact_grants`), and an artifact's own key-value storage (`artifact_storage`).
//!
//! This is the store only. The bridge checks each request against the render it came from and
//! the grants before it gets here (apps/desktop). A value carries the origins of the version that
//! wrote it (ADR-0022); [`crate::remove_by_origin`] deletes it, key and all.

use crate::error::{ArtifactError, Result};
use crate::store::WriteTx;
use dn_core::Id;
use dn_core::artifact::ArtifactCapability;
use dn_core::origin::Origins;
use rusqlite::{Connection, OptionalExtension, params};

/// An artifact's storage: keys and values together (bytes).
pub const MAX_STORAGE_BYTES: usize = 5 * 1024 * 1024;
/// Longest key (bytes).
pub const MAX_KEY_BYTES: usize = 512;

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Raises an artifact's storage epoch: renders opened before it can't use storage any more.
pub(crate) fn end_renders(conn: &Connection, artifact_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO artifact_storage_state (artifact_id, epoch)
         SELECT ?1, 1 WHERE EXISTS (SELECT 1 FROM artifact_artifacts WHERE id = ?1)
         ON CONFLICT (artifact_id) DO UPDATE SET epoch = epoch + 1",
        [artifact_id],
    )?;
    Ok(())
}

/// The person's answer for one item of one artifact.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Grant {
    pub capability: ArtifactCapability,
    pub allowed: bool,
    /// A version the model wrote paused this answer: it counts as no until the person keeps it
    /// ("Keep its permissions?") or turns it off.
    pub paused: bool,
    /// RFC 3339.
    pub decided_at: String,
}

fn capability_key(c: ArtifactCapability) -> &'static str {
    match c {
        ArtifactCapability::Storage => "storage",
        ArtifactCapability::Model => "model",
        ArtifactCapability::FilesOpen => "files.open",
        ArtifactCapability::FilesSave => "files.save",
        ArtifactCapability::Network => "network",
    }
}

fn parse_capability(s: &str) -> Result<ArtifactCapability> {
    match s {
        "storage" => Ok(ArtifactCapability::Storage),
        "model" => Ok(ArtifactCapability::Model),
        "files.open" => Ok(ArtifactCapability::FilesOpen),
        "files.save" => Ok(ArtifactCapability::FilesSave),
        "network" => Ok(ArtifactCapability::Network),
        other => Err(ArtifactError::Corrupt(format!("capability `{other}`"))),
    }
}

/// Grants and storage over a connection the app owns. Migrations must have run.
pub struct ArtifactData<'c> {
    conn: &'c Connection,
}

impl<'c> ArtifactData<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    fn ensure_exists(&self, id: Id) -> Result<()> {
        self.conn
            .query_row(
                "SELECT 1 FROM artifact_artifacts WHERE id = ?1 AND deleted_at IS NULL",
                [id.to_string()],
                |_| Ok(()),
            )
            .optional()?
            .ok_or(ArtifactError::NotFound { id })
    }

    /// The person's answers for an artifact, by item.
    pub fn grants(&self, id: Id) -> Result<Vec<Grant>> {
        let mut st = self.conn.prepare(
            "SELECT capability, allowed, decided_at, paused FROM artifact_grants WHERE artifact_id = ?1 ORDER BY capability",
        )?;
        let rows = st
            .query_map([id.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(c, allowed, decided_at, paused)| {
                Ok(Grant {
                    capability: parse_capability(&c)?,
                    allowed,
                    paused,
                    decided_at,
                })
            })
            .collect()
    }

    /// Whether the person allowed `capability` for this artifact (no answer is no).
    pub fn is_allowed(&self, id: Id, capability: ArtifactCapability) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT allowed AND NOT paused FROM artifact_grants WHERE artifact_id = ?1 AND capability = ?2",
                params![id.to_string(), capability_key(capability)],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Whether the person has yet to answer for `capability`: no answer was given, or a version
    /// the model wrote paused it and "Keep its permissions?" is open. A call that finds this
    /// waits for the answer; a "no" is not this.
    pub fn is_undecided(&self, id: Id, capability: ArtifactCapability) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT paused FROM artifact_grants WHERE artifact_id = ?1 AND capability = ?2",
                params![id.to_string(), capability_key(capability)],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(true))
    }

    /// Record the person's answer (Allow, Don't allow, Turn off, or Undo).
    pub fn set_grant(
        &self,
        id: Id,
        capability: ArtifactCapability,
        allowed: bool,
    ) -> Result<Grant> {
        self.ensure_exists(id)?;
        let decided_at: String = self.conn.query_row(
            &format!(
                "INSERT INTO artifact_grants (artifact_id, capability, allowed, decided_at)
                 VALUES (?1, ?2, ?3, {NOW})
                 ON CONFLICT (artifact_id, capability) DO UPDATE
                    SET allowed = excluded.allowed, paused = 0, decided_at = excluded.decided_at
                 RETURNING decided_at"
            ),
            params![id.to_string(), capability_key(capability), allowed],
            |r| r.get(0),
        )?;
        Ok(Grant {
            capability,
            allowed,
            paused: false,
            decided_at,
        })
    }

    /// "Keep its permissions": restore exactly the answers a model's version paused, and
    /// nothing else. Returns what was restored.
    pub fn keep_paused(&self, id: Id) -> Result<Vec<ArtifactCapability>> {
        self.resolve_paused(id, true)
    }

    /// "Turn them off": the paused answers become no. Returns what was turned off.
    pub fn turn_off_paused(&self, id: Id) -> Result<Vec<ArtifactCapability>> {
        self.resolve_paused(id, false)
    }

    fn resolve_paused(&self, id: Id, keep: bool) -> Result<Vec<ArtifactCapability>> {
        self.ensure_exists(id)?;
        let mut st = self.conn.prepare(&format!(
            "UPDATE artifact_grants SET paused = 0, allowed = ?2, decided_at = {NOW}
             WHERE artifact_id = ?1 AND paused = 1 RETURNING capability"
        ))?;
        let rows = st
            .query_map(params![id.to_string(), keep], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter().map(|c| parse_capability(c)).collect()
    }

    /// The storage's epoch: a render records it when it opens, and may use storage only while
    /// it is unchanged. It goes up when a removal touches the artifact and on [`Self::clear`],
    /// so code that still holds removed data in memory can't write it back.
    pub fn epoch(&self, id: Id) -> Result<i64> {
        Ok(self
            .conn
            .query_row(
                "SELECT epoch FROM artifact_storage_state WHERE artifact_id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// Every origin this artifact's storage holds or has held (the store's sticky origins and
    /// those of values present), so what code reads from it can be treated as carrying them.
    pub fn storage_origins(&self, id: Id) -> Result<Origins> {
        let corrupt = |e: String| ArtifactError::Corrupt(format!("storage origins: {e}"));
        let sticky: Option<String> = self
            .conn
            .query_row(
                "SELECT origins FROM artifact_storage_state WHERE artifact_id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let mut all = Origins::from_json(sticky.as_deref()).map_err(|e| corrupt(e.to_string()))?;
        let mut st = self.conn.prepare(
            "SELECT origins FROM artifact_storage WHERE artifact_id = ?1 AND origins IS NOT NULL",
        )?;
        for stored in st.query_map([id.to_string()], |r| r.get::<_, String>(0))? {
            let present = Origins::from_json(Some(&stored?)).map_err(|e| corrupt(e.to_string()))?;
            all = all.union(&present);
        }
        Ok(all)
    }

    pub fn get(&self, id: Id, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM artifact_storage WHERE artifact_id = ?1 AND key = ?2",
                params![id.to_string(), key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Store `value` under `key`, tagged with the writing version's `origins` **and every origin
    /// this artifact's storage has held**: code can read a tagged value and write it back under
    /// any key, or delete it and write it back, so the store is tainted as a whole (ADR-0022)
    /// and stays so until a removal of that origin or [`Self::clear`]. A removal then deletes
    /// everything written while it was there. Refused (and nothing changes) when the
    /// artifact's storage would go over [`MAX_STORAGE_BYTES`].
    pub fn set(&self, id: Id, key: &str, value: &str, origins: &Origins) -> Result<()> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(ArtifactError::InvalidStorage(format!(
                "a key must be 1 to {MAX_KEY_BYTES} bytes"
            )));
        }
        self.ensure_exists(id)?;
        let tx = WriteTx::begin(self.conn)?;
        let others: i64 = tx.conn.query_row(
            "SELECT COALESCE(SUM(LENGTH(CAST(key AS BLOB)) + LENGTH(CAST(value AS BLOB))), 0)
             FROM artifact_storage WHERE artifact_id = ?1 AND key != ?2",
            params![id.to_string(), key],
            |r| r.get(0),
        )?;
        let total = others as usize + key.len() + value.len();
        if total > MAX_STORAGE_BYTES {
            return Err(ArtifactError::StorageFull {
                max: MAX_STORAGE_BYTES,
                needed: total,
            });
        }
        // The store's origins include this key's own, so an overwrite keeps them too, and the
        // sticky ones of values already deleted.
        let sticky: Option<String> = tx
            .conn
            .query_row(
                "SELECT origins FROM artifact_storage_state WHERE artifact_id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let mut tagged = origins.union(
            &Origins::from_json(sticky.as_deref())
                .map_err(|e| ArtifactError::Corrupt(format!("storage origins: {e}")))?,
        );
        let mut st = tx.conn.prepare(
            "SELECT origins FROM artifact_storage WHERE artifact_id = ?1 AND origins IS NOT NULL",
        )?;
        for stored in st.query_map([id.to_string()], |r| r.get::<_, String>(0))? {
            let present = Origins::from_json(Some(&stored?))
                .map_err(|e| ArtifactError::Corrupt(format!("storage origins: {e}")))?;
            tagged = tagged.union(&present);
        }
        drop(st);
        tx.conn.execute(
            &format!(
                "INSERT INTO artifact_storage (artifact_id, key, value, origins, updated_at)
                 VALUES (?1, ?2, ?3, ?4, {NOW})
                 ON CONFLICT (artifact_id, key) DO UPDATE
                    SET value = excluded.value, origins = excluded.origins, updated_at = excluded.updated_at"
            ),
            params![id.to_string(), key, value, tagged.to_json()],
        )?;
        if !tagged.is_empty() {
            tx.conn.execute(
                "INSERT INTO artifact_storage_state (artifact_id, origins) VALUES (?1, ?2)
                 ON CONFLICT (artifact_id) DO UPDATE SET origins = excluded.origins",
                params![id.to_string(), tagged.to_json()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns whether the key was there.
    pub fn delete(&self, id: Id, key: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM artifact_storage WHERE artifact_id = ?1 AND key = ?2",
            params![id.to_string(), key],
        )? > 0)
    }

    pub fn keys(&self, id: Id) -> Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare("SELECT key FROM artifact_storage WHERE artifact_id = ?1 ORDER BY key")?;
        let keys = st
            .query_map([id.to_string()], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(keys)
    }

    /// Bytes used, keys and values together.
    pub fn usage(&self, id: Id) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(LENGTH(CAST(key AS BLOB)) + LENGTH(CAST(value AS BLOB))), 0)
             FROM artifact_storage WHERE artifact_id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    /// Clear storage: everything the artifact stored, and its origins. Renders opened before
    /// can't use storage any more. Returns how many keys went.
    pub fn clear(&self, id: Id) -> Result<usize> {
        let tx = WriteTx::begin(self.conn)?;
        let n = tx.conn.execute(
            "DELETE FROM artifact_storage WHERE artifact_id = ?1",
            [id.to_string()],
        )?;
        tx.conn.execute(
            "UPDATE artifact_storage_state SET origins = NULL WHERE artifact_id = ?1",
            [id.to_string()],
        )?;
        end_renders(tx.conn, &id.to_string())?;
        tx.commit()?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::db;
    use crate::{ArtifactStore, OpContext, origins_present, remove_by_origin};
    use dn_core::artifact::ArtifactType;
    use dn_core::origin::{OriginId, Removal, Stamp};

    fn artifact(conn: &Connection, conv: Id, caps: &[ArtifactCapability]) -> Id {
        ArtifactStore::new(conn)
            .create(
                conv,
                &ArtifactType::React,
                "App",
                "export default () => null;",
                &[],
                caps,
                &OpContext::model(None),
            )
            .unwrap()
            .artifact_id
    }

    fn gmail() -> Origins {
        Origins::one(
            OriginId::mcp("gmail").unwrap(),
            Stamp {
                generation: 0,
                first_at_ms: 1,
            },
        )
    }

    #[test]
    fn grants_start_unanswered_and_record_each_answer() {
        let c = db();
        let id = artifact(&c, Id::new(), &[ArtifactCapability::Storage]);
        let d = ArtifactData::new(&c);
        assert!(d.grants(id).unwrap().is_empty());
        assert!(
            !d.is_allowed(id, ArtifactCapability::Storage).unwrap(),
            "no answer is no"
        );
        assert!(
            d.set_grant(id, ArtifactCapability::Storage, true)
                .unwrap()
                .allowed
        );
        assert!(d.is_allowed(id, ArtifactCapability::Storage).unwrap());
        d.set_grant(id, ArtifactCapability::Storage, false).unwrap();
        assert!(
            !d.is_allowed(id, ArtifactCapability::Storage).unwrap(),
            "turned off"
        );
        assert_eq!(d.grants(id).unwrap().len(), 1);
        assert!(matches!(
            d.set_grant(Id::new(), ArtifactCapability::Storage, true),
            Err(ArtifactError::NotFound { .. })
        ));
    }

    #[test]
    fn storage_keeps_values_per_artifact_within_the_limit() {
        let c = db();
        let conv = Id::new();
        let (a, b) = (artifact(&c, conv, &[]), artifact(&c, conv, &[]));
        let d = ArtifactData::new(&c);
        d.set(a, "habits", "[1,2]", &Origins::new()).unwrap();
        d.set(a, "theme", "dark", &Origins::new()).unwrap();
        assert_eq!(d.get(a, "habits").unwrap().as_deref(), Some("[1,2]"));
        assert_eq!(
            d.get(b, "habits").unwrap(),
            None,
            "another artifact's storage"
        );
        assert_eq!(d.keys(a).unwrap(), ["habits", "theme"]);
        assert_eq!(d.usage(a).unwrap(), "habits[1,2]themedark".len());
        d.set(a, "theme", "light", &Origins::new()).unwrap();
        assert_eq!(d.get(a, "theme").unwrap().as_deref(), Some("light"));
        assert!(d.delete(a, "theme").unwrap());
        assert!(!d.delete(a, "theme").unwrap());
        // The key's own rules.
        assert!(d.set(a, "", "x", &Origins::new()).is_err());
        assert!(
            d.set(a, &"k".repeat(MAX_KEY_BYTES + 1), "x", &Origins::new())
                .is_err()
        );
        // Keys and values count; a value that doesn't fit is refused and nothing changes.
        let big = "x".repeat(MAX_STORAGE_BYTES - "habits[1,2]".len() - "big".len());
        d.set(a, "big", &big, &Origins::new()).unwrap();
        assert_eq!(d.usage(a).unwrap(), MAX_STORAGE_BYTES);
        assert!(matches!(
            d.set(a, "more", "y", &Origins::new()),
            Err(ArtifactError::StorageFull { .. })
        ));
        assert_eq!(d.get(a, "more").unwrap(), None);
        // Replacing a value counts only the new one.
        d.set(a, "big", "small", &Origins::new()).unwrap();
        assert_eq!(d.clear(a).unwrap(), 2);
        assert!(d.keys(a).unwrap().is_empty());
        assert!(matches!(
            d.set(Id::new(), "k", "v", &Origins::new()),
            Err(ArtifactError::NotFound { .. })
        ));
    }

    #[test]
    fn storage_and_grants_go_with_the_artifact() {
        let c = db();
        let conv = Id::new();
        let id = artifact(&c, conv, &[ArtifactCapability::Storage]);
        let d = ArtifactData::new(&c);
        d.set_grant(id, ArtifactCapability::Storage, true).unwrap();
        d.set(id, "k", "v", &Origins::new()).unwrap();
        ArtifactStore::new(&c).delete_conversation(conv).unwrap();
        let left: i64 = c
            .query_row("SELECT (SELECT COUNT(*) FROM artifact_grants) + (SELECT COUNT(*) FROM artifact_storage)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    /// A value read from tagged storage can be written back by any version, under any key:
    /// v2 (made from mail) stores it, the person restores v1 (untagged), v1 copies it to a new
    /// key, and revoking mail removes both.
    #[test]
    fn an_untagged_version_copying_tagged_data_is_tagged_too() {
        let c = db();
        let conv = Id::new();
        let s = ArtifactStore::new(&c);
        let v1 = s
            .create(
                conv,
                &ArtifactType::React,
                "App",
                "x",
                &[],
                &[ArtifactCapability::Storage],
                &OpContext::user(),
            )
            .unwrap();
        let id = v1.artifact_id;
        let v2 = s
            .rewrite(
                conv,
                id,
                None,
                "y",
                None,
                &OpContext::model(None).with_origins(gmail()),
            )
            .unwrap();
        let d = ArtifactData::new(&c);
        let v2_origins = s.version_origins(id, v2.version.n).unwrap();
        assert!(!v2_origins.is_empty());
        d.set(id, "lease", "ends May SECRET", &v2_origins).unwrap();
        let v3 = s.rollback(conv, id, 1, &OpContext::user()).unwrap();
        let v3_origins = s.version_origins(id, v3.version.n).unwrap();
        assert!(v3_origins.is_empty(), "the restored v1 is untagged");
        let copied = d.get(id, "lease").unwrap().unwrap();
        d.set(id, "copy", &copied, &v3_origins).unwrap();
        // Overwriting the tagged key from the untagged version keeps its tag too.
        d.set(id, "lease", "overwritten", &v3_origins).unwrap();
        remove_by_origin(
            &c,
            &Removal::Revoke {
                origin: OriginId::mcp("gmail").unwrap(),
                up_to_generation: 0,
            },
        )
        .unwrap();
        assert!(d.keys(id).unwrap().is_empty(), "{:?}", d.keys(id).unwrap());
        // Once nothing tagged is left, new writes are untagged again.
        d.set(id, "fresh", "v", &v3_origins).unwrap();
        assert!(
            origins_present(&c).unwrap().is_empty(),
            "the redacted v2 and the new key are untagged"
        );
        assert_eq!(d.keys(id).unwrap(), ["fresh"]);
    }

    #[test]
    fn a_removal_deletes_tagged_values_keys_and_all() {
        let c = db();
        let id = artifact(&c, Id::new(), &[]);
        let d = ArtifactData::new(&c);
        // Written before anything tagged was there: it stays.
        d.set(id, "mine", "kept", &Origins::new()).unwrap();
        d.set(id, "from-mail SECRET", "Lease ends May", &gmail())
            .unwrap();
        assert!(
            origins_present(&c)
                .unwrap()
                .iter()
                .any(|(o, _)| o.as_str() == "mcp:gmail")
        );
        let n = remove_by_origin(
            &c,
            &Removal::Revoke {
                origin: OriginId::mcp("gmail").unwrap(),
                up_to_generation: 0,
            },
        )
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(d.keys(id).unwrap(), ["mine"]);
        assert!(origins_present(&c).unwrap().is_empty());
    }

    fn revoke_gmail(c: &Connection) {
        remove_by_origin(
            c,
            &Removal::Revoke {
                origin: OriginId::mcp("gmail").unwrap(),
                up_to_generation: 0,
            },
        )
        .unwrap();
    }

    /// Ordinary "clear and save state": an untagged version reads everything, deletes it and
    /// writes it back. The store still remembers the mail origin, so the revoke removes it.
    #[test]
    fn deleting_and_writing_back_keeps_the_tag() {
        let c = db();
        let id = artifact(&c, Id::new(), &[]);
        let d = ArtifactData::new(&c);
        d.set(id, "state", "lease ends May SECRET", &gmail())
            .unwrap();
        let held = d.get(id, "state").unwrap().unwrap();
        assert!(d.delete(id, "state").unwrap());
        d.set(id, "state", &held, &Origins::new()).unwrap();
        assert!(
            origins_present(&c)
                .unwrap()
                .iter()
                .any(|(o, _)| o.as_str() == "mcp:gmail")
        );
        let before = d.epoch(id).unwrap();
        revoke_gmail(&c);
        assert!(d.keys(id).unwrap().is_empty());
        assert!(d.epoch(id).unwrap() > before, "live renders end");
        // The tag goes with the removal: new writes are untagged again.
        d.set(id, "fresh", "v", &Origins::new()).unwrap();
        assert!(origins_present(&c).unwrap().is_empty());
    }

    #[test]
    fn clearing_storage_forgets_its_origins_and_ends_renders() {
        let c = db();
        let id = artifact(&c, Id::new(), &[]);
        let d = ArtifactData::new(&c);
        assert_eq!(d.epoch(id).unwrap(), 0);
        d.set(id, "k", "v", &gmail()).unwrap();
        assert_eq!(d.clear(id).unwrap(), 1);
        assert_eq!(d.epoch(id).unwrap(), 1);
        d.set(id, "k", "v", &Origins::new()).unwrap();
        assert!(origins_present(&c).unwrap().is_empty());
        // A removal that touches nothing here doesn't end its renders.
        revoke_gmail(&c);
        assert_eq!(d.epoch(id).unwrap(), 1);
        // Clearing an artifact that doesn't exist is still nothing.
        assert_eq!(d.clear(Id::new()).unwrap(), 0);
    }

    fn gmail_at(day: i64) -> Origins {
        Origins::one(
            OriginId::mcp("gmail").unwrap(),
            Stamp {
                generation: 0,
                first_at_ms: day * 86_400_000,
            },
        )
    }

    /// An expiry removes the oldest mail value, not the newer one: the store still remembers
    /// mail, so writing the newer one back from an untagged version keeps it tagged.
    #[test]
    fn a_partial_removal_keeps_the_origin_while_anything_still_carries_it() {
        let c = db();
        let id = artifact(&c, Id::new(), &[]);
        let d = ArtifactData::new(&c);
        // Two artifacts' worth of values, written at day 1 and at day 29 (each alone in its
        // artifact's store, so each keeps its own stamp).
        let other = artifact(&c, Id::new(), &[]);
        d.set(id, "old", "day 1", &gmail_at(1)).unwrap();
        d.set(other, "new", "day 29", &gmail_at(29)).unwrap();
        let expire = |day: i64| Removal::Expire {
            origin: OriginId::mcp("gmail").unwrap(),
            before_ms: day * 86_400_000,
        };
        remove_by_origin(&c, &expire(1)).unwrap();
        assert!(d.keys(id).unwrap().is_empty());
        // `id`'s store has nothing from mail left: its writes are untagged again.
        d.set(id, "fresh", "v", &Origins::new()).unwrap();
        // `other` is untouched: read, delete, write back untagged, and it is still mail.
        let held = d.get(other, "new").unwrap().unwrap();
        d.delete(other, "new").unwrap();
        d.set(other, "new", &held, &Origins::new()).unwrap();
        remove_by_origin(&c, &expire(29)).unwrap();
        assert!(d.keys(other).unwrap().is_empty());
        assert_eq!(d.keys(id).unwrap(), ["fresh"]);

        // In one store: B (day 29) is written first, then A (day 1). Expiring day 1 deletes A
        // only, and the store keeps mail at B's stamp, so B written back untagged is still
        // mail when day 29 expires.
        let one = artifact(&c, Id::new(), &[]);
        d.set(one, "b", "day 29", &gmail_at(29)).unwrap();
        d.set(one, "a", "day 1", &gmail_at(1)).unwrap();
        remove_by_origin(&c, &expire(1)).unwrap();
        assert_eq!(d.keys(one).unwrap(), ["b"]);
        let held = d.get(one, "b").unwrap().unwrap();
        d.delete(one, "b").unwrap();
        d.set(one, "b", &held, &Origins::new()).unwrap();
        remove_by_origin(&c, &expire(29)).unwrap();
        assert!(d.keys(one).unwrap().is_empty(), "written back, still mail");
    }

    /// The migration fills the store's origins from the values already there.
    #[test]
    fn the_migration_backfills_the_stores_origins() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        // The backfill is the migration before the model-use table, the paused flag, the images, the
        // sites, the design column, the library's delete column and the installed apps. The two
        // before the installed apps are applied too: creating a version needs them.
        let migrations = crate::store::migrations();
        let all = &migrations[..migrations.len() - 7];
        for m in all[..all.len() - 1]
            .iter()
            .chain(&migrations[migrations.len() - 3..migrations.len() - 1])
        {
            c.execute_batch(m).unwrap();
        }
        let id = artifact(&c, Id::new(), &[]);
        c.execute(
            "INSERT INTO artifact_storage (artifact_id, key, value, origins, updated_at)
             VALUES (?1, 'k', 'v', ?2, 't')",
            params![id.to_string(), gmail_at(3).to_json()],
        )
        .unwrap();
        c.execute_batch(all[all.len() - 1]).unwrap();
        let d = ArtifactData::new(&c);
        let held = d.get(id, "k").unwrap().unwrap();
        d.delete(id, "k").unwrap();
        d.set(id, "k", &held, &Origins::new()).unwrap();
        remove_by_origin(
            &c,
            &Removal::Expire {
                origin: OriginId::mcp("gmail").unwrap(),
                before_ms: 3 * 86_400_000,
            },
        )
        .unwrap();
        assert!(d.keys(id).unwrap().is_empty());
    }
}
