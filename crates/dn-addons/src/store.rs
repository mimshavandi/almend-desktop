//! The add-ons' tables in the app database (ADR-0013 §3, §5): who owns what, what the
//! person allowed, and each add-on's settings namespace.
//!
//! **Ownership** is checked against `app_addon_owned`, never by comparing name prefixes:
//! a tool id, job, skill or secret name belongs to the one add-on that claimed it, and a
//! second claim is refused.

use dn_core::Id;
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use dn_plugin_api::{ChatScope, Consent, Permission, PluginId, PluginManifest};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

pub fn migrations() -> &'static [&'static str] {
    &[
        "CREATE TABLE app_addon_owned (
            kind      TEXT NOT NULL,
            key       TEXT NOT NULL,
            plugin_id TEXT NOT NULL,
            PRIMARY KEY (kind, key)
        );
        CREATE INDEX app_addon_owned_plugin ON app_addon_owned (plugin_id);
        CREATE TABLE app_addon_state (
            plugin_id        TEXT PRIMARY KEY,
            enabled          INTEGER NOT NULL DEFAULT 1,
            -- The permissions the person was asked about, as a JSON list: a new version
            -- that asks for one not in this list needs consent again.
            asked            TEXT NOT NULL DEFAULT '[]',
            asked_version    TEXT,
            chats_all        INTEGER NOT NULL DEFAULT 0,
            chats_projects   TEXT NOT NULL DEFAULT '[]',
            knowledge        TEXT NOT NULL DEFAULT '[]'
        );
        CREATE TABLE app_addon_permissions (
            plugin_id  TEXT NOT NULL,
            permission TEXT NOT NULL,
            PRIMARY KEY (plugin_id, permission)
        );
        CREATE TABLE app_addon_settings (
            plugin_id TEXT NOT NULL,
            key       TEXT NOT NULL,
            value     TEXT NOT NULL,
            PRIMARY KEY (plugin_id, key)
        );",
        // Whether the add-on may use only models on this computer (#272, #349). On by default
        // until the owner decides otherwise.
        "ALTER TABLE app_addon_state ADD COLUMN models_local_only INTEGER NOT NULL DEFAULT 1;",
        // Using a cloud model needs the person's consent, which this version can't ask for
        // yet: an "off" stored before that rule is put back on.
        "UPDATE app_addon_state SET models_local_only = 1;",
        // Model receipts (ADR-0013 §10.3): which model wrote text an add-on's view shows, and
        // what it wrote, so a view can show under the model's badge only text from that run.
        // Kept for as long as the add-on's data, and only ever resolved for its own add-on.
        "CREATE TABLE app_addon_receipts (
            receipt_id TEXT PRIMARY KEY,
            plugin_id  TEXT NOT NULL,
            model      TEXT NOT NULL,
            answer     TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );
        CREATE INDEX app_addon_receipts_plugin ON app_addon_receipts (plugin_id);",
        // Which services with their own rules (Gmail, Google Calendar; ADR-0022) the person let
        // each add-on read, asked on its consent screen. None means the add-on gets none of
        // their content.
        "CREATE TABLE app_addon_origin_grants (
            plugin_id  TEXT    NOT NULL,
            origin     TEXT    NOT NULL,
            granted_at INTEGER NOT NULL,
            PRIMARY KEY (plugin_id, origin)
        );",
        // Content an add-on's own database still holds from a service it no longer may read
        // (its grant was taken away, or the add-on left the build): recorded with the grant's
        // change, cleared once the file's rows are gone, retried until then (#600).
        "CREATE TABLE app_addon_pending_removals (
            plugin_id TEXT NOT NULL,
            origin    TEXT NOT NULL,
            PRIMARY KEY (plugin_id, origin)
        );",
        // What a receipt's run had read (ADR-0022 Amendment A): its answer is a copy of that
        // content, and goes with it.
        "ALTER TABLE app_addon_receipts ADD COLUMN origins TEXT;",
        // A Node's add-on consent, signed on a paired desktop (ADR-0014 §6a; see `consent`):
        // the consent in force per add-on, the nonces of consents applied in the last 20
        // minutes, and each add-on's last applied nonce. "Delete all" clears only the first.
        "CREATE TABLE app_addon_signed_consent (
            plugin_id       TEXT    PRIMARY KEY,
            signer          TEXT    NOT NULL,
            signed_at       INTEGER NOT NULL,
            version         TEXT    NOT NULL,
            manifest_sha256 BLOB    NOT NULL,
            nonce           BLOB    NOT NULL,
            message         BLOB    NOT NULL,
            signature       BLOB    NOT NULL,
            applied_at      INTEGER NOT NULL
        );
        CREATE TABLE app_addon_consent_nonces (
            signer      TEXT    NOT NULL,
            nonce       BLOB    NOT NULL,
            recorded_at INTEGER NOT NULL,
            expires_at  INTEGER NOT NULL,
            PRIMARY KEY (signer, nonce)
        );
        CREATE INDEX app_addon_consent_nonces_signer_expiry
            ON app_addon_consent_nonces (signer, expires_at);
        CREATE INDEX app_addon_consent_nonces_expiry ON app_addon_consent_nonces (expires_at);
        CREATE TABLE app_addon_consent_tombstone (
            plugin_id TEXT PRIMARY KEY,
            nonce     BLOB NOT NULL
        );",
        // The consent nonces moved to dn-sync's `sync_signed_nonces`, shared by every signed
        // message kind. The table the first version of the entry above made is dropped; a
        // migration is never edited once it may have run.
        "DROP TABLE IF EXISTS app_addon_consent_nonces;",
        // What a "Local models only: off" consent covered. 1 is the first wording, which named
        // the Chat model's provider only; every row made before this column is 1. 2 is the
        // wording that names the Chat and the Background model's providers.
        "ALTER TABLE app_addon_state ADD COLUMN cloud_consent_version INTEGER NOT NULL DEFAULT 1;",
        // The build a grant was given for (its manifest's hash): another build asks again
        // (ADR-0022 amendment 11). A grant from before this column has none, so it is asked
        // again once.
        "ALTER TABLE app_addon_origin_grants ADD COLUMN manifest_sha256 BLOB;",
        // The providers the person was shown when they allowed cloud models, per slot (NULL:
        // that slot was a model on this computer, or none was chosen). Version 1 rows have
        // none: they covered the Chat model's provider, whichever it was, and no Background
        // model in the cloud.
        "ALTER TABLE app_addon_state ADD COLUMN cloud_chat_provider TEXT;
         ALTER TABLE app_addon_state ADD COLUMN cloud_background_provider TEXT;",
    ]
}

/// Lets `plugin` read content from `origin`, recorded at `at_ms` for the build whose
/// manifest hash is `manifest_sha256`. A grant already there keeps its first time and build.
pub fn grant_origin(
    conn: &Connection,
    plugin: &PluginId,
    origin: &OriginId,
    at_ms: i64,
    manifest_sha256: &[u8; 32],
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_addon_origin_grants (plugin_id, origin, granted_at, manifest_sha256)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (plugin_id, origin) DO NOTHING",
        params![
            plugin.as_str(),
            origin.as_str(),
            at_ms,
            manifest_sha256.as_slice()
        ],
    )?;
    Ok(())
}

/// The origins `plugin` holds a grant for that were not given for the build with this
/// manifest hash (ADR-0022 amendment 11): they are taken away and asked again.
pub fn stale_origin_grants(
    conn: &Connection,
    plugin: &PluginId,
    manifest_sha256: &[u8; 32],
) -> Result<Vec<OriginId>, String> {
    let mut st = conn
        .prepare(
            "SELECT origin FROM app_addon_origin_grants
             WHERE plugin_id = ?1 AND (manifest_sha256 IS NULL OR manifest_sha256 != ?2)
             ORDER BY origin",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(params![plugin.as_str(), manifest_sha256.as_slice()], |r| {
            r.get::<_, String>(0)
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let o = row.map_err(|e| e.to_string())?;
        out.push(OriginId::new(&o).map_err(|e| format!("a stored origin grant `{o}`: {e}"))?);
    }
    Ok(out)
}

/// Takes the grant away. Returns whether there was one (the host then removes the add-on's
/// copies of that origin's content).
pub fn revoke_origin(
    conn: &Connection,
    plugin: &PluginId,
    origin: &OriginId,
) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "DELETE FROM app_addon_origin_grants WHERE plugin_id = ?1 AND origin = ?2",
        params![plugin.as_str(), origin.as_str()],
    )? > 0)
}

/// Whether `plugin` may read content from `origin`.
pub fn has_origin_grant(
    conn: &Connection,
    plugin: &PluginId,
    origin: &OriginId,
) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM app_addon_origin_grants WHERE plugin_id = ?1 AND origin = ?2)",
        params![plugin.as_str(), origin.as_str()],
        |r| r.get(0),
    )
}

/// The origins `plugin` may read, with when each was granted (ms), by origin. A stored value
/// that isn't a valid origin id is an error, never skipped.
pub fn origin_grants(conn: &Connection, plugin: &PluginId) -> Result<Vec<(OriginId, i64)>, String> {
    let mut st = conn
        .prepare(
            "SELECT origin, granted_at FROM app_addon_origin_grants WHERE plugin_id = ?1
             ORDER BY origin",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([plugin.as_str()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (o, at) = row.map_err(|e| e.to_string())?;
        let id = OriginId::new(&o).map_err(|e| format!("a stored origin grant `{o}`: {e}"))?;
        out.push((id, at));
    }
    Ok(out)
}

/// "Local models only" for `plugin`: on unless the person turned it off.
pub fn models_local_only(conn: &Connection, plugin: &PluginId) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT models_local_only FROM app_addon_state WHERE plugin_id = ?1",
            [plugin.as_str()],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(true))
}

/// The version of the wording the add-on's cloud consent was given under (1: the Chat
/// model's provider only). Meaningful only while "Local models only" is off.
pub fn cloud_consent_version(conn: &Connection, plugin: &PluginId) -> rusqlite::Result<i64> {
    Ok(conn
        .query_row(
            "SELECT cloud_consent_version FROM app_addon_state WHERE plugin_id = ?1",
            [plugin.as_str()],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(1))
}

/// Keeps "Local models only" on for `plugin`. Nothing outside tests can turn it off: that
/// needs the person's consent ("Let ‹add-on› use a cloud model?"), which isn't built yet.
pub fn keep_models_local(conn: &Connection, plugin: &PluginId) -> rusqlite::Result<()> {
    write_models_local_only(conn, plugin, true)
}

/// The version of the cloud consent that names both providers (see
/// [`cloud_consent_version`]).
pub const CLOUD_CONSENT_BOTH: i64 = 2;

/// The providers a cloud consent covers, one per slot: a provider's id (its kind and
/// account or server, not its display name), or `None` for a slot with a model on this
/// computer or none chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudProviders {
    pub chat: Option<String>,
    pub background: Option<String>,
}

/// The consent's version and the providers it recorded (empty for version 1).
pub fn cloud_consent(
    conn: &Connection,
    plugin: &PluginId,
) -> rusqlite::Result<(i64, CloudProviders)> {
    Ok(conn
        .query_row(
            "SELECT cloud_consent_version, cloud_chat_provider, cloud_background_provider
             FROM app_addon_state WHERE plugin_id = ?1",
            [plugin.as_str()],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    CloudProviders {
                        chat: r.get(1)?,
                        background: r.get(2)?,
                    },
                ))
            },
        )
        .optional()?
        .unwrap_or((1, CloudProviders::default())))
}

/// Turns "Local models only" off for `plugin`, recording the providers the person was shown.
/// Only [`super::Addons::set_models_local_only`] calls it, after the person confirmed the
/// one-time consent dialog; `providers` are the ones bound to that consent when it began.
pub fn allow_cloud_models(
    conn: &Connection,
    plugin: &PluginId,
    providers: &CloudProviders,
) -> rusqlite::Result<()> {
    write_models_local_only(conn, plugin, false)?;
    conn.execute(
        "UPDATE app_addon_state SET cloud_consent_version = ?2,
             cloud_chat_provider = ?3, cloud_background_provider = ?4 WHERE plugin_id = ?1",
        params![
            plugin.as_str(),
            CLOUD_CONSENT_BOTH,
            providers.chat,
            providers.background
        ],
    )?;
    Ok(())
}

/// Sets the switch either way, for tests (also the app's, through `test-util`).
#[cfg(any(test, feature = "test-util"))]
pub fn set_models_local_only(
    conn: &Connection,
    plugin: &PluginId,
    on: bool,
) -> rusqlite::Result<()> {
    write_models_local_only(conn, plugin, on)
}

fn write_models_local_only(conn: &Connection, plugin: &PluginId, on: bool) -> rusqlite::Result<()> {
    ensure_state(conn, plugin)?;
    conn.execute(
        "UPDATE app_addon_state SET models_local_only = ?2 WHERE plugin_id = ?1",
        params![plugin.as_str(), on],
    )?;
    Ok(())
}

/// What a claim is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owned {
    Tool,
    Job,
    Skill,
    Secret,
}

impl Owned {
    fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Job => "job",
            Self::Skill => "skill",
            Self::Secret => "secret",
        }
    }
}

/// Claims `key` for `plugin`. Refuses a key another add-on owns; claiming one's own again
/// is fine.
pub fn claim(conn: &Connection, kind: Owned, key: &str, plugin: &PluginId) -> Result<(), String> {
    match owner(conn, kind, key).map_err(|e| e.to_string())? {
        Some(o) if o != plugin.as_str() => Err(format!(
            "the {} `{key}` already belongs to the add-on `{o}`",
            kind.as_str()
        )),
        Some(_) => Ok(()),
        None => conn
            .execute(
                "INSERT INTO app_addon_owned (kind, key, plugin_id) VALUES (?1, ?2, ?3)",
                params![kind.as_str(), key, plugin.as_str()],
            )
            .map(|_| ())
            .map_err(|e| e.to_string()),
    }
}

/// Who owns `key`, if anyone.
pub fn owner(conn: &Connection, kind: Owned, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT plugin_id FROM app_addon_owned WHERE kind = ?1 AND key = ?2",
        params![kind.as_str(), key],
        |r| r.get(0),
    )
    .optional()
}

/// Everything of `kind` that `plugin` owns.
pub fn owned(conn: &Connection, kind: Owned, plugin: &PluginId) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare(
        "SELECT key FROM app_addon_owned WHERE kind = ?1 AND plugin_id = ?2 ORDER BY key",
    )?;
    st.query_map(params![kind.as_str(), plugin.as_str()], |r| r.get(0))?
        .collect()
}

/// Every add-on that owns anything, whether or not it is in this build any more.
pub fn known_plugins(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare(
        "SELECT plugin_id FROM app_addon_owned UNION SELECT plugin_id FROM app_addon_state
         ORDER BY 1",
    )?;
    st.query_map([], |r| r.get(0))?.collect()
}

/// The stored state of an add-on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddonState {
    pub enabled: bool,
    pub asked: BTreeSet<Permission>,
    pub asked_version: Option<String>,
    pub allowed: BTreeSet<Permission>,
    pub chats: ChatScope,
    pub knowledge: Vec<Id>,
}

fn perm_name(p: Permission) -> &'static str {
    p.as_str()
}

fn perm_parse(s: &str) -> Option<Permission> {
    Permission::ALL.into_iter().find(|p| p.as_str() == s)
}

fn ids_json(v: &[Id]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

fn ids_parse(s: &str) -> rusqlite::Result<Vec<Id>> {
    serde_json::from_str(s).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub fn state(conn: &Connection, plugin: &PluginId) -> rusqlite::Result<AddonState> {
    let row = conn
        .query_row(
            "SELECT enabled, asked, asked_version, chats_all, chats_projects, knowledge
             FROM app_addon_state WHERE plugin_id = ?1",
            [plugin.as_str()],
            |r| {
                Ok((
                    r.get::<_, bool>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )
        .optional()?;
    let mut st =
        conn.prepare("SELECT permission FROM app_addon_permissions WHERE plugin_id = ?1")?;
    let allowed: BTreeSet<Permission> = st
        .query_map([plugin.as_str()], |r| r.get::<_, String>(0))?
        .filter_map(|r| r.ok().and_then(|s| perm_parse(&s)))
        .collect();
    Ok(match row {
        None => AddonState {
            enabled: true,
            asked: BTreeSet::new(),
            asked_version: None,
            allowed,
            chats: ChatScope::Projects(Vec::new()),
            knowledge: Vec::new(),
        },
        Some((enabled, asked, asked_version, all, projects, knowledge)) => {
            let asked: Vec<String> = serde_json::from_str(&asked).unwrap_or_default();
            AddonState {
                enabled,
                asked: asked.iter().filter_map(|s| perm_parse(s)).collect(),
                asked_version,
                allowed,
                chats: if all {
                    ChatScope::All
                } else {
                    ChatScope::Projects(ids_parse(&projects)?)
                },
                knowledge: ids_parse(&knowledge)?,
            }
        }
    })
}

fn ensure_state(conn: &Connection, plugin: &PluginId) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO app_addon_state (plugin_id) VALUES (?1)",
        [plugin.as_str()],
    )?;
    Ok(())
}

pub fn set_enabled(conn: &Connection, plugin: &PluginId, on: bool) -> rusqlite::Result<()> {
    ensure_state(conn, plugin)?;
    conn.execute(
        "UPDATE app_addon_state SET enabled = ?2 WHERE plugin_id = ?1",
        params![plugin.as_str(), on],
    )?;
    Ok(())
}

/// The permissions `manifest` asks for that the person hasn't been asked about yet.
pub fn not_asked(st: &AddonState, manifest: &PluginManifest) -> Vec<Permission> {
    Permission::ALL
        .into_iter()
        .filter(|p| manifest.asks_for(*p) && !st.asked.contains(p))
        .collect()
}

/// Saves the person's answer for the permissions in `asked`: those in `consent` are allowed
/// (with its scopes), the rest of `asked` aren't. Permissions answered earlier and not in
/// `asked` keep their answer.
pub fn save_consent(
    conn: &Connection,
    manifest: &PluginManifest,
    asked: &[Permission],
    consent: &Consent,
) -> rusqlite::Result<()> {
    let plugin = &manifest.id;
    let tx = conn.unchecked_transaction()?;
    ensure_state(&tx, plugin)?;
    let prev = state(&tx, plugin)?;
    let mut all_asked = prev.asked.clone();
    for p in asked {
        all_asked.insert(*p);
        if consent.permissions.contains(p) {
            tx.execute(
                "INSERT OR IGNORE INTO app_addon_permissions (plugin_id, permission)
                 VALUES (?1, ?2)",
                params![plugin.as_str(), perm_name(*p)],
            )?;
        } else {
            tx.execute(
                "DELETE FROM app_addon_permissions WHERE plugin_id = ?1 AND permission = ?2",
                params![plugin.as_str(), perm_name(*p)],
            )?;
        }
    }
    let asked_json: Vec<&str> = all_asked.iter().map(|p| p.as_str()).collect();
    let (all, projects) = match &consent.chats {
        ChatScope::All => (true, Vec::new()),
        ChatScope::Projects(p) => (false, p.clone()),
        _ => (false, Vec::new()),
    };
    // Scopes change only when the permission they belong to was part of this answer.
    let chats_answered = asked.contains(&Permission::ChatsRead);
    let knowledge_answered = asked.contains(&Permission::KnowledgeSearch);
    tx.execute(
        "UPDATE app_addon_state SET asked = ?2, asked_version = ?3,
            chats_all = CASE WHEN ?4 THEN ?5 ELSE chats_all END,
            chats_projects = CASE WHEN ?4 THEN ?6 ELSE chats_projects END,
            knowledge = CASE WHEN ?7 THEN ?8 ELSE knowledge END
         WHERE plugin_id = ?1",
        params![
            plugin.as_str(),
            serde_json::to_string(&asked_json).unwrap_or_else(|_| "[]".into()),
            manifest.version,
            chats_answered,
            all,
            ids_json(&projects),
            knowledge_answered,
            ids_json(&consent.knowledge_projects),
        ],
    )?;
    tx.commit()
}

/// Turns one permission that was asked about off, or back on. Turning on one that was never
/// asked about needs [`save_consent`] (the consent dialog).
pub fn set_permission(
    conn: &Connection,
    plugin: &PluginId,
    p: Permission,
    on: bool,
) -> Result<(), String> {
    let st = state(conn, plugin).map_err(|e| e.to_string())?;
    if on && !st.asked.contains(&p) {
        return Err(format!("`{}` needs the consent dialog first", p.as_str()));
    }
    let r = if on {
        conn.execute(
            "INSERT OR IGNORE INTO app_addon_permissions (plugin_id, permission) VALUES (?1, ?2)",
            params![plugin.as_str(), perm_name(p)],
        )
    } else {
        conn.execute(
            "DELETE FROM app_addon_permissions WHERE plugin_id = ?1 AND permission = ?2",
            params![plugin.as_str(), perm_name(p)],
        )
    };
    r.map(|_| ()).map_err(|e| e.to_string())
}

pub fn setting_get(
    conn: &Connection,
    plugin: &PluginId,
    key: &str,
) -> rusqlite::Result<Option<serde_json::Value>> {
    let v: Option<String> = conn
        .query_row(
            "SELECT value FROM app_addon_settings WHERE plugin_id = ?1 AND key = ?2",
            params![plugin.as_str(), key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
}

pub fn setting_set(
    conn: &Connection,
    plugin: &PluginId,
    key: &str,
    value: &serde_json::Value,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_addon_settings (plugin_id, key, value) VALUES (?1, ?2, ?3)
         ON CONFLICT (plugin_id, key) DO UPDATE SET value = excluded.value",
        params![plugin.as_str(), key, value.to_string()],
    )?;
    Ok(())
}

pub fn setting_remove(conn: &Connection, plugin: &PluginId, key: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM app_addon_settings WHERE plugin_id = ?1 AND key = ?2",
        params![plugin.as_str(), key],
    )?;
    Ok(())
}

/// Records a model run of `plugin` under `receipt`: the model, its answer, and `origins`,
/// what the run had read (ADR-0022 Amendment A). The answer is a copy of that content: a
/// revocation, the age rule or the grant taken away removes the receipt, and its block then
/// draws as "the model that wrote it isn't known".
pub fn add_receipt(
    conn: &Connection,
    plugin: &PluginId,
    receipt: Id,
    model: &dn_core::model::ModelRef,
    answer: &str,
    origins: &Origins,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_addon_receipts (receipt_id, plugin_id, model, answer, origins)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            receipt.to_string(),
            plugin.as_str(),
            model.to_string(),
            answer,
            origins.to_json()
        ],
    )?;
    Ok(())
}

/// Removes the receipts holding content of the removed origin (ADR-0022 §3).
pub fn remove_receipts_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let rows: Vec<(String, String)> = conn
        .prepare(
            "SELECT receipt_id, origins FROM app_addon_receipts WHERE origins IS NOT NULL AND \
             EXISTS (SELECT 1 FROM json_each(app_addon_receipts.origins) WHERE json_each.key = ?1)",
        )?
        .query_map([removal.origin().as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut removed = 0;
    for (id, stored) in rows {
        if Origins::from_json(Some(&stored))
            .map_err(sql)?
            .matches(removal)
        {
            removed +=
                conn.execute("DELETE FROM app_addon_receipts WHERE receipt_id = ?1", [id])?;
        }
    }
    Ok(removed)
}

/// Removes `plugin`'s receipts holding content of `origin`, of any generation and time: its
/// grant for that origin was taken away (ADR-0022 Amendment A).
pub fn remove_plugin_receipts(
    conn: &Connection,
    plugin: &PluginId,
    origin: &OriginId,
) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM app_addon_receipts WHERE plugin_id = ?1 AND origins IS NOT NULL AND \
         EXISTS (SELECT 1 FROM json_each(app_addon_receipts.origins) WHERE json_each.key = ?2)",
        params![plugin.as_str(), origin.as_str()],
    )
}

/// Origins in the receipts, with their oldest time and lowest generation.
pub fn receipts_origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut all = Origins::new();
    let mut stmt =
        conn.prepare("SELECT origins FROM app_addon_receipts WHERE origins IS NOT NULL")?;
    for stored in stmt.query_map([], |r| r.get::<_, String>(0))? {
        all = all.union(&Origins::from_json(Some(&stored?)).map_err(sql)?);
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

fn sql(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(e.to_string().into())
}

/// The model and answer of `receipt`, if it belongs to `plugin` and is still kept. Another
/// add-on's receipt is `None`, exactly like one that doesn't exist.
pub fn receipt(
    conn: &Connection,
    plugin: &PluginId,
    receipt: Id,
) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT model, answer FROM app_addon_receipts WHERE receipt_id = ?1 AND plugin_id = ?2",
        params![receipt.to_string(), plugin.as_str()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// Removes everything stored for one add-on: ownership, state, consent and settings. A
/// Node's signed consent goes too; its nonces and tombstone stay (ADR-0014 §6a).
pub fn delete_plugin(conn: &Connection, plugin: &str) -> rusqlite::Result<()> {
    for table in [
        "app_addon_signed_consent",
        "app_addon_owned",
        "app_addon_state",
        "app_addon_permissions",
        "app_addon_settings",
        "app_addon_origin_grants",
        "app_addon_pending_removals",
        "app_addon_receipts",
    ] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE plugin_id = ?1"),
            [plugin],
        )?;
    }
    Ok(())
}

/// Forgets what the person allowed `plugin`: its consent, scopes, "local models only"
/// choice and grants. Its data stays. A later version under the same id asks again. Run it
/// in a transaction (the host removes what came with the grants in the same one).
/// Records that `plugin`'s own database must lose its content from `origin`.
pub fn add_pending_removal(
    conn: &Connection,
    plugin: &PluginId,
    origin: &OriginId,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_addon_pending_removals (plugin_id, origin) VALUES (?1, ?2)
         ON CONFLICT (plugin_id, origin) DO NOTHING",
        params![plugin.as_str(), origin.as_str()],
    )?;
    Ok(())
}

/// The removals still to do, as (add-on, origin). A stored value that isn't a valid id is
/// an error, never skipped.
pub fn pending_removals(conn: &Connection) -> Result<Vec<(PluginId, OriginId)>, String> {
    let mut st = conn
        .prepare(
            "SELECT plugin_id, origin FROM app_addon_pending_removals ORDER BY plugin_id, origin",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (p, o) = row.map_err(|e| e.to_string())?;
        out.push((
            PluginId::new(&p).map_err(|e| format!("a pending removal's add-on `{p}`: {e}"))?,
            OriginId::new(&o).map_err(|e| format!("a pending removal's origin `{o}`: {e}"))?,
        ));
    }
    Ok(out)
}

/// The removal is done.
pub fn clear_pending_removal(
    conn: &Connection,
    plugin: &PluginId,
    origin: &OriginId,
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM app_addon_pending_removals WHERE plugin_id = ?1 AND origin = ?2",
        params![plugin.as_str(), origin.as_str()],
    )?;
    Ok(())
}

pub fn forget_consent(conn: &Connection, plugin: &str) -> rusqlite::Result<()> {
    for table in ["app_addon_permissions", "app_addon_origin_grants"] {
        conn.execute(
            &format!("DELETE FROM {table} WHERE plugin_id = ?1"),
            [plugin],
        )?;
    }
    conn.execute(
        "UPDATE app_addon_state SET asked = '[]', asked_version = NULL, chats_all = 0,
            chats_projects = '[]', knowledge = '[]', models_local_only = 1
         WHERE plugin_id = ?1",
        [plugin],
    )?;
    Ok(())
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

/// "Delete all local data". A Node's signed consent goes too; its nonces and tombstones
/// stay, so no earlier consent, even an add-on's first, can be replayed (ADR-0014 §6a).
pub fn delete_all(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM app_addon_signed_consent;
         DELETE FROM app_addon_owned; DELETE FROM app_addon_state;
         DELETE FROM app_addon_permissions; DELETE FROM app_addon_settings;
         DELETE FROM app_addon_origin_grants; DELETE FROM app_addon_pending_removals;
         DELETE FROM app_addon_receipts;",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in migrations() {
            c.execute_batch(m).unwrap();
        }
        c
    }

    fn id(s: &str) -> PluginId {
        PluginId::new(s).unwrap()
    }

    #[test]
    fn allowing_cloud_models_records_the_wording_that_names_both_providers() {
        let c = db();
        let p = id("brief");
        assert_eq!(cloud_consent_version(&c, &p).unwrap(), 1);
        // A consent from before the wording that names both providers stays at 1.
        set_models_local_only(&c, &p, false).unwrap();
        assert_eq!(cloud_consent_version(&c, &p).unwrap(), 1);
        let shown = CloudProviders {
            chat: Some("byok:openai".into()),
            background: None,
        };
        allow_cloud_models(&c, &p, &shown).unwrap();
        assert!(!models_local_only(&c, &p).unwrap());
        assert_eq!(cloud_consent(&c, &p).unwrap(), (CLOUD_CONSENT_BOTH, shown));
        // Keeping models local again doesn't unsay it; the next "off" asks again anyway.
        keep_models_local(&c, &p).unwrap();
        assert!(models_local_only(&c, &p).unwrap());
    }

    #[test]
    fn ownership_is_checked_against_the_table_not_by_prefix() {
        let c = db();
        claim(&c, Owned::Tool, "plugin.a.x", &id("a")).unwrap();
        claim(&c, Owned::Tool, "plugin.a.x", &id("a")).unwrap();
        let e = claim(&c, Owned::Tool, "plugin.a.x", &id("b")).unwrap_err();
        assert!(e.contains("belongs to the add-on `a`"), "{e}");
        // A key that merely starts with another add-on's id is nobody's until claimed.
        assert_eq!(owner(&c, Owned::Tool, "plugin.a.y").unwrap(), None);
        assert_eq!(owned(&c, Owned::Tool, &id("a")).unwrap(), ["plugin.a.x"]);
    }

    #[test]
    fn consent_is_per_permission_and_a_new_version_only_asks_for_the_new_ones() {
        let c = db();
        let m = PluginManifest::new(id("brief"), "Brief", "1.0")
            .with_permission(dn_plugin_api::PermissionRequest::Memory)
            .with_permission(dn_plugin_api::PermissionRequest::Notify);
        let st = state(&c, &m.id).unwrap();
        assert_eq!(not_asked(&st, &m), [Permission::Memory, Permission::Notify]);
        save_consent(
            &c,
            &m,
            &[Permission::Memory, Permission::Notify],
            &Consent::new([Permission::Memory]),
        )
        .unwrap();
        let st = state(&c, &m.id).unwrap();
        assert!(st.allowed.contains(&Permission::Memory));
        assert!(!st.allowed.contains(&Permission::Notify));
        assert!(not_asked(&st, &m).is_empty());
        let m2 = PluginManifest::new(id("brief"), "Brief", "1.1")
            .with_permission(dn_plugin_api::PermissionRequest::Memory)
            .with_permission(dn_plugin_api::PermissionRequest::Notify)
            .with_permission(dn_plugin_api::PermissionRequest::Jobs);
        assert_eq!(not_asked(&st, &m2), [Permission::Jobs]);
        // Turning off works; turning on one never asked about doesn't.
        set_permission(&c, &m.id, Permission::Memory, false).unwrap();
        assert!(
            !state(&c, &m.id)
                .unwrap()
                .allowed
                .contains(&Permission::Memory)
        );
        assert!(set_permission(&c, &m.id, Permission::Jobs, true).is_err());
        set_permission(&c, &m.id, Permission::Notify, true).unwrap();
        assert!(
            state(&c, &m.id)
                .unwrap()
                .allowed
                .contains(&Permission::Notify)
        );
    }

    #[test]
    fn settings_are_per_add_on_and_deleted_with_it() {
        let c = db();
        setting_set(&c, &id("a"), "tone", &serde_json::json!("short")).unwrap();
        setting_set(&c, &id("b"), "tone", &serde_json::json!("long")).unwrap();
        assert_eq!(
            setting_get(&c, &id("a"), "tone").unwrap(),
            Some(serde_json::json!("short"))
        );
        delete_plugin(&c, "a").unwrap();
        assert_eq!(setting_get(&c, &id("a"), "tone").unwrap(), None);
        assert!(setting_get(&c, &id("b"), "tone").unwrap().is_some());
        delete_all(&c).unwrap();
        assert_eq!(setting_get(&c, &id("b"), "tone").unwrap(), None);
    }

    #[test]
    fn origin_grants_are_per_add_on_and_go_with_it() {
        let c = db();
        let gmail = OriginId::mcp("google-gmail").unwrap();
        let cal = OriginId::mcp("google-calendar").unwrap();
        assert!(!has_origin_grant(&c, &id("a"), &gmail).unwrap());
        grant_origin(&c, &id("a"), &gmail, 10, &[0; 32]).unwrap();
        // A second grant keeps the first time.
        grant_origin(&c, &id("a"), &gmail, 99, &[0; 32]).unwrap();
        grant_origin(&c, &id("a"), &cal, 20, &[0; 32]).unwrap();
        assert!(has_origin_grant(&c, &id("a"), &gmail).unwrap());
        assert!(!has_origin_grant(&c, &id("b"), &gmail).unwrap());
        assert_eq!(
            origin_grants(&c, &id("a")).unwrap(),
            [(cal.clone(), 20), (gmail.clone(), 10)]
        );
        assert!(revoke_origin(&c, &id("a"), &cal).unwrap());
        assert!(!revoke_origin(&c, &id("a"), &cal).unwrap());
        grant_origin(&c, &id("b"), &gmail, 30, &[0; 32]).unwrap();
        delete_plugin(&c, "a").unwrap();
        assert!(origin_grants(&c, &id("a")).unwrap().is_empty());
        assert!(has_origin_grant(&c, &id("b"), &gmail).unwrap());
        delete_all(&c).unwrap();
        assert!(!has_origin_grant(&c, &id("b"), &gmail).unwrap());
    }

    #[test]
    fn pending_removals_are_recorded_once_and_cleared() {
        let c = db();
        let gmail = OriginId::mcp("google-gmail").unwrap();
        add_pending_removal(&c, &id("a"), &gmail).unwrap();
        add_pending_removal(&c, &id("a"), &gmail).unwrap();
        assert_eq!(pending_removals(&c).unwrap(), [(id("a"), gmail.clone())]);
        // Forgetting the add-on's choices keeps what's still to remove.
        forget_consent(&c, "a").unwrap();
        assert_eq!(pending_removals(&c).unwrap().len(), 1);
        clear_pending_removal(&c, &id("a"), &gmail).unwrap();
        assert!(pending_removals(&c).unwrap().is_empty());
        add_pending_removal(&c, &id("b"), &gmail).unwrap();
        delete_all(&c).unwrap();
        assert!(pending_removals(&c).unwrap().is_empty());
    }
}
