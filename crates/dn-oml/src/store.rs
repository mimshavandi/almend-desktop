//! Grants, their bound models and activity metadata (OML §1.5, §1.6; ADR-0030 §2, §7).
//!
//! Tables, all prefixed `oml_`, run by `dn-store` from [`migrations`]:
//! - `oml_grants`: one row per grant: the app's endpoint id, its declared (unverified) name
//!   and developer, the approved manifest (canonical JSON) and digest, limits, times;
//! - `oml_grant_capabilities`, `oml_grant_models`: approved capabilities and the model ids
//!   bound to each;
//! - `oml_activity`: metadata only (time, endpoint, status, capability, model, sizes), never
//!   content (ADR-0030 §2, OML §6.5).
//!
//! **Ending a grant** ([`revoke_for_app`], or expiry) deletes everything held for it and keeps
//! only its row id, app id and end time, so the app can be told `grant_revoked` (OML §1.6);
//! [`purge`] removes even that after 30 days. Grants are not devices: nothing here touches
//! the device group.
//!
//! **Housekeeping:** nothing in this crate runs on a timer. The app's housekeeping must call
//! [`purge`] regularly; it also ends grants past their `expires_at` for apps that never
//! reconnect ([`end_expired`]).
//!
//! **Declared names:** `app_name` and `app_developer` are stored as the app sent them. The
//! approval screen and Settings › Paired apps must strip control and bidirectional-override
//! characters before showing them (OML §1.4).

use crate::manifest::{Manifest, ValidManifest};
use crate::matching::{FitEstimator, HostModel, MatchGap, match_manifest};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// How long an ended grant's app id and end time are kept (OML §1.6: at most 30 days).
pub const ENDED_GRANT_KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How long activity metadata is kept (ADR-0030 §7: the last 7 days).
pub const ACTIVITY_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The most activity rows kept per grant; the oldest go first. A bound until the inference
/// queue (ADR-0032) enforces per-app request limits.
pub const MAX_ACTIVITY_PER_GRANT: i64 = 1000;

const MIGRATION_1: &str = "
CREATE TABLE oml_grants (
    id              TEXT PRIMARY KEY,
    -- The app install's Ed25519 public key, 64 lowercase hex characters.
    app_id          TEXT    NOT NULL,
    -- Declared by the app, never verified. Everything but id, app_id and revoked_at is
    -- NULL once the grant has ended (OML §1.6).
    app_name        TEXT,
    app_developer   TEXT,
    manifest_json   TEXT,
    manifest_digest TEXT,
    limits_json     TEXT,
    created_at      INTEGER,
    expires_at      INTEGER,
    revoked_at      INTEGER,
    CHECK (
        (revoked_at IS NULL AND app_name IS NOT NULL AND manifest_json IS NOT NULL
            AND manifest_digest IS NOT NULL AND limits_json IS NOT NULL
            AND created_at IS NOT NULL)
        OR
        (revoked_at IS NOT NULL AND app_name IS NULL AND app_developer IS NULL
            AND manifest_json IS NULL AND manifest_digest IS NULL AND limits_json IS NULL
            AND created_at IS NULL AND expires_at IS NULL)
    )
);
-- One live grant per app install.
CREATE UNIQUE INDEX oml_grants_live_app ON oml_grants (app_id) WHERE revoked_at IS NULL;
CREATE INDEX oml_grants_app ON oml_grants (app_id);

CREATE TABLE oml_grant_capabilities (
    grant_id        TEXT NOT NULL REFERENCES oml_grants (id) ON DELETE CASCADE,
    capability_id   TEXT NOT NULL,
    capability_type TEXT NOT NULL,
    position        INTEGER NOT NULL,
    PRIMARY KEY (grant_id, capability_id)
);

CREATE TABLE oml_grant_models (
    grant_id      TEXT NOT NULL,
    capability_id TEXT NOT NULL,
    model_id      TEXT NOT NULL,
    position      INTEGER NOT NULL,
    PRIMARY KEY (grant_id, capability_id, model_id),
    FOREIGN KEY (grant_id, capability_id)
        REFERENCES oml_grant_capabilities (grant_id, capability_id) ON DELETE CASCADE
);

-- Metadata only: never prompts, audio, results or raw paths.
CREATE TABLE oml_activity (
    id             INTEGER PRIMARY KEY,
    grant_id       TEXT    NOT NULL REFERENCES oml_grants (id) ON DELETE CASCADE,
    at             INTEGER NOT NULL,
    endpoint       TEXT    NOT NULL,
    status         INTEGER NOT NULL,
    capability_id  TEXT,
    model_id       TEXT,
    request_bytes  INTEGER NOT NULL,
    response_bytes INTEGER NOT NULL
);
CREATE INDEX oml_activity_grant ON oml_activity (grant_id, at);
";

/// Schema migrations for the `oml_` tables, in order; new ones are only appended.
/// `dn-store` runs them.
pub fn migrations() -> &'static [&'static str] {
    &[MIGRATION_1]
}

/// An endpoint id: an Ed25519 public key (OML §2), shown as 64 lowercase hex characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EndpointId([u8; 32]);

impl EndpointId {
    pub const fn from_bytes(b: [u8; 32]) -> Self {
        Self(b)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Parses 64 hex characters (either case).
    pub fn from_hex(s: &str) -> Option<Self> {
        if s.len() != 64 || !s.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Display for EndpointId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// When long jobs may run (OML §5.4, `long_jobs_window`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LongJobsWindow {
    Named(WindowName),
    /// A daily window in the host's local time, `HH:MM`.
    Daily {
        start: String,
        end: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowName {
    AnyTime,
    IdleOnly,
}

/// Per-app limits (OML §5.4), as `GET /oml/v0/grant` shows them. The person sets them at
/// approval; there are no defaults here (ADR-0032 §5, which proposes them, isn't accepted).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub requests_per_minute: u32,
    pub max_concurrent_requests: u32,
    pub max_queued_jobs: u32,
    pub max_job_segments: u32,
    pub max_job_hours: f64,
    pub long_jobs_window: LongJobsWindow,
    pub run_on_battery: bool,
}

/// An approved capability and the model ids bound to it (possibly none).
#[derive(Clone, Debug, PartialEq)]
pub struct GrantCapability {
    pub id: String,
    pub kind: String,
    pub models: Vec<String>,
}

/// A live grant.
#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub id: String,
    pub app: EndpointId,
    pub manifest: Manifest,
    pub manifest_digest: String,
    pub capabilities: Vec<GrantCapability>,
    pub limits: Limits,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

/// What the person approved for one capability: the models they bound to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub capability_id: String,
    pub models: Vec<String>,
}

/// A grant to create, after the person approved it.
pub struct NewGrant<'a> {
    pub app: EndpointId,
    pub manifest: &'a ValidManifest,
    /// The host's models and fit now. [`create_grant`] matches the manifest against them
    /// itself, so a caller can't hand it a forged list of offered models.
    pub models: &'a [HostModel],
    pub fit: &'a dyn FitEstimator,
    /// The approved capabilities. One the person refused is simply not listed.
    pub bindings: &'a [Binding],
    pub limits: Limits,
    pub expires_at: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum GrantError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("this app already has a live grant")]
    AlreadyGranted,
    #[error("capability `{0}` is not in the manifest")]
    UnknownCapability(String),
    #[error("capability `{0}` is approved twice")]
    DuplicateBinding(String),
    #[error("capability `{0}` is of a type this host doesn't know and is left out")]
    LeftOut(String),
    #[error("capability `{0}` runs as jobs, which this host can't run yet (ADR-0032)")]
    NeedsJobs(String),
    #[error("model `{model}` was not offered for capability `{capability}`")]
    ModelNotOffered { capability: String, model: String },
    #[error("stored grant is invalid: {0}")]
    Corrupt(String),
}

/// Creates a grant. Matches the manifest against the host's models itself
/// ([`match_manifest`]) and refuses a binding outside what that offers: a model not offered
/// for the capability (so never a `too_large` one, nor a remote one without `allow_remote`),
/// a capability left out, one that runs as jobs, or one not in the manifest.
pub fn create_grant(conn: &Connection, new: NewGrant, now_ms: i64) -> Result<Grant, GrantError> {
    let matches = match_manifest(new.manifest, new.models, new.fit);
    let mut seen = HashSet::new();
    let mut caps = Vec::new();
    for b in new.bindings {
        if !seen.insert(b.capability_id.as_str()) {
            return Err(GrantError::DuplicateBinding(b.capability_id.clone()));
        }
        let m = matches
            .iter()
            .find(|m| m.id == b.capability_id)
            .ok_or_else(|| GrantError::UnknownCapability(b.capability_id.clone()))?;
        match m.gap {
            Some(MatchGap::UnknownType) => return Err(GrantError::LeftOut(m.id.clone())),
            Some(MatchGap::NeedsJobs) => return Err(GrantError::NeedsJobs(m.id.clone())),
            _ => {}
        }
        let mut models = Vec::new();
        for model in &b.models {
            if !m.models.iter().any(|o| &o.id == model) {
                return Err(GrantError::ModelNotOffered {
                    capability: m.id.clone(),
                    model: model.clone(),
                });
            }
            if !models.contains(model) {
                models.push(model.clone());
            }
        }
        caps.push(GrantCapability {
            id: m.id.clone(),
            kind: m.kind.clone(),
            models,
        });
    }
    let app = new.app.to_string();

    let manifest = new.manifest.manifest();
    let grant = Grant {
        id: dn_core::Id::new().to_string(),
        app: new.app,
        manifest: manifest.clone(),
        manifest_digest: new.manifest.digest().to_string(),
        capabilities: caps,
        limits: new.limits,
        created_at: now_ms,
        expires_at: new.expires_at,
    };
    let tx = conn.unchecked_transaction()?;
    // The partial unique index allows one live grant per app; checking it here, in the
    // insert, leaves no window between a check and the write.
    tx.execute(
        "INSERT INTO oml_grants (id, app_id, app_name, app_developer, manifest_json,
             manifest_digest, limits_json, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            grant.id,
            app,
            manifest.app.name,
            manifest.app.developer,
            new.manifest.canonical_json(),
            grant.manifest_digest,
            serde_json::to_string(&grant.limits)?,
            now_ms,
            grant.expires_at,
        ],
    )
    .map_err(|e| match &e {
        // The only UNIQUE constraint on `oml_grants` is the live-app index: the primary key
        // reports SQLITE_CONSTRAINT_PRIMARYKEY instead.
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            GrantError::AlreadyGranted
        }
        _ => GrantError::Sqlite(e),
    })?;
    for (i, c) in grant.capabilities.iter().enumerate() {
        tx.execute(
            "INSERT INTO oml_grant_capabilities (grant_id, capability_id, capability_type, position)
             VALUES (?1, ?2, ?3, ?4)",
            params![grant.id, c.id, c.kind, i as i64],
        )?;
        for (j, m) in c.models.iter().enumerate() {
            tx.execute(
                "INSERT INTO oml_grant_models (grant_id, capability_id, model_id, position)
                 VALUES (?1, ?2, ?3, ?4)",
                params![grant.id, c.id, m, j as i64],
            )?;
        }
    }
    tx.commit()?;
    Ok(grant)
}

/// What the host knows about an app endpoint id.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    Live(Box<Grant>),
    /// Its grant ended (revoked, ended by the app, or expired) at `ended_at`, within the last
    /// 30 days.
    Ended {
        ended_at: i64,
    },
    /// No grant, or one that ended more than 30 days ago.
    Unknown,
}

/// The grant of `app`. A live grant past its `expires_at` is ended here, with the same
/// effect as a revocation (OML §1.6), and reported as ended.
pub fn lookup(conn: &Connection, app: &EndpointId, now_ms: i64) -> Result<Lookup, GrantError> {
    let app_hex = app.to_string();
    type Row = (String, String, String, String, i64, Option<i64>);
    let live: Option<Row> = conn
        .query_row(
            "SELECT id, manifest_json, manifest_digest, limits_json, created_at, expires_at
             FROM oml_grants WHERE app_id = ?1 AND revoked_at IS NULL",
            [&app_hex],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    if let Some((id, manifest, digest, limits, created_at, expires_at)) = live {
        if let Some(exp) = expires_at
            && exp <= now_ms
        {
            end_grant(conn, &id, exp)?;
            return Ok(Lookup::Ended { ended_at: exp });
        }
        let manifest: Manifest = serde_json::from_str(&manifest)?;
        let limits: Limits = serde_json::from_str(&limits)?;
        let capabilities = load_capabilities(conn, &id)?;
        return Ok(Lookup::Live(Box::new(Grant {
            id,
            app: *app,
            manifest,
            manifest_digest: digest,
            capabilities,
            limits,
            created_at,
            expires_at,
        })));
    }
    let ended: Option<i64> = conn.query_row(
        "SELECT MAX(revoked_at) FROM oml_grants WHERE app_id = ?1 AND revoked_at IS NOT NULL",
        [&app_hex],
        |r| r.get(0),
    )?;
    Ok(match ended {
        Some(t) if now_ms - t <= ENDED_GRANT_KEPT_MS => Lookup::Ended { ended_at: t },
        _ => Lookup::Unknown,
    })
}

fn load_capabilities(
    conn: &Connection,
    grant_id: &str,
) -> Result<Vec<GrantCapability>, GrantError> {
    let mut caps: Vec<GrantCapability> = conn
        .prepare(
            "SELECT capability_id, capability_type FROM oml_grant_capabilities
             WHERE grant_id = ?1 ORDER BY position",
        )?
        .query_map([grant_id], |r| {
            Ok(GrantCapability {
                id: r.get(0)?,
                kind: r.get(1)?,
                models: vec![],
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut stmt = conn.prepare(
        "SELECT model_id FROM oml_grant_models
         WHERE grant_id = ?1 AND capability_id = ?2 ORDER BY position",
    )?;
    for c in &mut caps {
        c.models = stmt
            .query_map(params![grant_id, c.id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
    }
    Ok(caps)
}

/// Ends a grant (the person revoked it, the app ended it, or it expired): deletes its
/// capabilities, bound models, activity, manifest, declared name, limits and times, keeping
/// only the row id (so the row can be purged), the app id and the end time (OML §1.6).
/// Returns `false` if it wasn't live.
///
/// Keyed by the grant id, so private: an app request must never name the grant it ends.
/// [`revoke_for_app`] is the public way in.
///
/// Queued and running work, results, voices and per-grant caches don't exist yet; they
/// arrive with the inference queue (ADR-0032), which must cancel and delete them here.
fn end_grant(conn: &Connection, grant_id: &str, now_ms: i64) -> Result<bool, GrantError> {
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "UPDATE oml_grants SET revoked_at = ?2, app_name = NULL, app_developer = NULL,
             manifest_json = NULL, manifest_digest = NULL, limits_json = NULL,
             created_at = NULL, expires_at = NULL
         WHERE id = ?1 AND revoked_at IS NULL",
        params![grant_id, now_ms],
    )?;
    if n == 0 {
        return Ok(false);
    }
    tx.execute(
        "DELETE FROM oml_grant_models WHERE grant_id = ?1",
        [grant_id],
    )?;
    tx.execute(
        "DELETE FROM oml_grant_capabilities WHERE grant_id = ?1",
        [grant_id],
    )?;
    tx.execute("DELETE FROM oml_activity WHERE grant_id = ?1", [grant_id])?;
    tx.commit()?;
    Ok(true)
}

/// Ends the live grant of `app`, with the full effect of OML §1.6. Keyed by the app's
/// endpoint id: from the API, that is the connection's authenticated id, never an id from
/// the request (for the future `DELETE /oml/v0/grant`); from Settings, the app the person
/// picked. Returns `false` if the app had no live grant.
pub fn revoke_for_app(
    conn: &Connection,
    app: &EndpointId,
    now_ms: i64,
) -> Result<bool, GrantError> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM oml_grants WHERE app_id = ?1 AND revoked_at IS NULL",
            [app.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => end_grant(conn, &id, now_ms),
        None => Ok(false),
    }
}

/// Ends every live grant past its `expires_at`, with the full effect of [`revoke_for_app`]
/// at its expiry time, including for apps that never reconnect. Returns how many ended.
pub fn end_expired(conn: &Connection, now_ms: i64) -> Result<usize, GrantError> {
    let expired: Vec<(String, i64)> = conn
        .prepare(
            "SELECT id, expires_at FROM oml_grants
             WHERE revoked_at IS NULL AND expires_at IS NOT NULL AND expires_at <= ?1",
        )?
        .query_map([now_ms], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut n = 0;
    for (id, at) in expired {
        if end_grant(conn, &id, at)? {
            n += 1;
        }
    }
    Ok(n)
}

/// Housekeeping, for the app to call regularly (nothing else does): ends expired grants
/// ([`end_expired`]), then removes ended grants older than 30 days and activity older than
/// 7 days.
pub fn purge(conn: &Connection, now_ms: i64) -> Result<(), GrantError> {
    end_expired(conn, now_ms)?;
    conn.execute(
        "DELETE FROM oml_grants WHERE revoked_at IS NOT NULL AND revoked_at < ?1",
        [now_ms - ENDED_GRANT_KEPT_MS],
    )?;
    conn.execute(
        "DELETE FROM oml_activity WHERE at < ?1",
        [now_ms - ACTIVITY_KEPT_MS],
    )?;
    Ok(())
}

/// One request's metadata. `endpoint` is a route name such as `GET /oml/v0/host`, never a
/// raw path or query.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub grant_id: String,
    pub at: i64,
    pub endpoint: String,
    pub status: u16,
    pub capability_id: Option<String>,
    pub model_id: Option<String>,
    pub request_bytes: u64,
    pub response_bytes: u64,
}

/// Records one request, only while its grant is still live (a grant revoked meanwhile gets
/// nothing new), and keeps at most [`MAX_ACTIVITY_PER_GRANT`] rows for it. Returns whether
/// it was recorded.
pub fn record_activity(conn: &Connection, a: &Activity) -> Result<bool, GrantError> {
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "INSERT INTO oml_activity (grant_id, at, endpoint, status, capability_id, model_id,
             request_bytes, response_bytes)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
         WHERE EXISTS (SELECT 1 FROM oml_grants WHERE id = ?1 AND revoked_at IS NULL)",
        params![
            a.grant_id,
            a.at,
            a.endpoint,
            a.status,
            a.capability_id,
            a.model_id,
            i64::try_from(a.request_bytes).unwrap_or(i64::MAX),
            i64::try_from(a.response_bytes).unwrap_or(i64::MAX),
        ],
    )?;
    tx.execute(
        "DELETE FROM oml_activity WHERE grant_id = ?1 AND id NOT IN
             (SELECT id FROM oml_activity WHERE grant_id = ?1 ORDER BY id DESC LIMIT ?2)",
        params![a.grant_id, MAX_ACTIVITY_PER_GRANT],
    )?;
    tx.commit()?;
    Ok(n == 1)
}

/// A grant's activity, oldest first.
pub fn list_activity(conn: &Connection, grant_id: &str) -> Result<Vec<Activity>, GrantError> {
    let rows = conn
        .prepare(
            "SELECT grant_id, at, endpoint, status, capability_id, model_id, request_bytes,
                    response_bytes
             FROM oml_activity WHERE grant_id = ?1 ORDER BY at, id",
        )?
        .query_map([grant_id], |r| {
            Ok(Activity {
                grant_id: r.get(0)?,
                at: r.get(1)?,
                endpoint: r.get(2)?,
                status: r.get(3)?,
                capability_id: r.get(4)?,
                model_id: r.get(5)?,
                request_bytes: r.get::<_, i64>(6)?.max(0) as u64,
                response_bytes: r.get::<_, i64>(7)?.max(0) as u64,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::manifest::parse_manifest;
    use crate::manifest::tests::POCKET_NOTES;
    use crate::matching::FitRating;
    use crate::matching::tests::{StubFit, chat_model, embed_model};
    use std::collections::HashMap;

    pub(crate) fn db() -> Connection {
        dn_store::open_in_memory(&[dn_store::MigrationSet::new("oml", migrations())]).unwrap()
    }

    pub(crate) fn app(n: u8) -> EndpointId {
        EndpointId::from_bytes([n; 32])
    }

    pub(crate) fn limits() -> Limits {
        Limits {
            requests_per_minute: 60,
            max_concurrent_requests: 2,
            max_queued_jobs: 4,
            max_job_segments: 500,
            max_job_hours: 2.5,
            long_jobs_window: LongJobsWindow::Named(WindowName::IdleOnly),
            run_on_battery: false,
        }
    }

    /// A Pocket Notes grant: `assistant` bound to `llama`, `search` to nothing.
    pub(crate) fn grant(
        conn: &Connection,
        a: EndpointId,
        now: i64,
        expires_at: Option<i64>,
    ) -> Grant {
        let m = parse_manifest(POCKET_NOTES.as_bytes()).unwrap();
        create_grant(
            conn,
            NewGrant {
                app: a,
                manifest: &m,
                models: &[chat_model("llama"), embed_model("nomic")],
                fit: &StubFit(HashMap::new()),
                bindings: &[
                    Binding {
                        capability_id: "assistant".into(),
                        models: vec!["llama".into()],
                    },
                    Binding {
                        capability_id: "search".into(),
                        models: vec![],
                    },
                ],
                limits: limits(),
                expires_at,
            },
            now,
        )
        .unwrap()
    }

    #[test]
    fn migrations_create_only_oml_tables_and_run_once() {
        let c = db();
        let tables: Vec<String> = c
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'oml%' ORDER BY name",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            tables,
            [
                "oml_activity",
                "oml_grant_capabilities",
                "oml_grant_models",
                "oml_grants"
            ]
        );
        // Every statement creates an `oml_` object.
        for sql in migrations() {
            for line in sql.lines().map(str::trim) {
                if let Some(rest) = line.strip_prefix("CREATE ") {
                    assert!(rest.contains(" oml_"), "{line}");
                }
            }
        }
        assert_eq!(
            dn_store::migrate::applied_version(&c, "oml").unwrap(),
            migrations().len() as i64
        );
    }

    #[test]
    fn migrations_survive_reopening_the_file() {
        let dir = std::env::temp_dir().join(format!("dn-oml-{}", dn_core::Id::new()));
        let path = dir.join("db.sqlite3");
        let sets = [dn_store::MigrationSet::new("oml", migrations())];
        {
            let c = dn_store::open(&path, &sets).unwrap();
            grant(&c, app(1), 1_000, None);
        }
        let c = dn_store::open(&path, &sets).unwrap();
        assert!(matches!(
            lookup(&c, &app(1), 2_000).unwrap(),
            Lookup::Live(_)
        ));
        drop(c);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn create_and_look_up_a_grant() {
        let c = db();
        let g = grant(&c, app(1), 1_000, None);
        assert_eq!(g.capabilities.len(), 2);
        let Lookup::Live(got) = lookup(&c, &app(1), 2_000).unwrap() else {
            panic!("expected a live grant");
        };
        assert_eq!(*got, g);
        assert_eq!(got.capabilities[0].models, ["llama"]);
        assert_eq!(got.capabilities[1].models, Vec::<String>::new());
        assert_eq!(got.manifest.app.name, "Pocket Notes");
        assert_eq!(lookup(&c, &app(2), 2_000).unwrap(), Lookup::Unknown);
        assert!(matches!(
            create_grant_again(&c, app(1)),
            Err(GrantError::AlreadyGranted)
        ));
    }

    fn create_grant_again(c: &Connection, a: EndpointId) -> Result<Grant, GrantError> {
        let m = parse_manifest(POCKET_NOTES.as_bytes()).unwrap();
        create_grant(
            c,
            NewGrant {
                app: a,
                manifest: &m,
                models: &[],
                fit: &StubFit(HashMap::new()),
                bindings: &[],
                limits: limits(),
                expires_at: None,
            },
            5,
        )
    }

    #[test]
    fn bindings_must_stay_within_what_was_offered() {
        let c = db();
        let m = parse_manifest(POCKET_NOTES.as_bytes()).unwrap();
        let fit = StubFit(HashMap::from([("huge", FitRating::TooLarge)]));
        let mut cloud = chat_model("cloud");
        cloud.runs_on = crate::matching::RunsOn::Elsewhere;
        let models = [chat_model("llama"), chat_model("huge"), cloud];
        let try_bind = |bindings: &[Binding]| {
            create_grant(
                &c,
                NewGrant {
                    app: app(9),
                    manifest: &m,
                    models: &models,
                    fit: &fit,
                    bindings,
                    limits: limits(),
                    expires_at: None,
                },
                1,
            )
        };
        let b = |cap: &str, models: &[&str]| Binding {
            capability_id: cap.into(),
            models: models.iter().map(|s| s.to_string()).collect(),
        };
        // create_grant matches the manifest itself; there is no list of offered models for
        // a caller to forge. A model it doesn't offer can't be bound: too large, remote
        // without `allow_remote`, of the wrong type, or not on the host at all.
        for (cap, model) in [
            ("assistant", "huge"),
            ("assistant", "cloud"),
            ("assistant", "ghost"),
        ] {
            assert!(
                matches!(
                    try_bind(&[b(cap, &[model])]),
                    Err(GrantError::ModelNotOffered { .. })
                ),
                "{model}"
            );
        }
        assert!(matches!(
            try_bind(&[b("search", &["llama"])]),
            Err(GrantError::ModelNotOffered { .. })
        ));
        assert!(matches!(
            try_bind(&[b("nope", &[])]),
            Err(GrantError::UnknownCapability(_))
        ));
        assert!(matches!(
            try_bind(&[b("digest", &[])]),
            Err(GrantError::NeedsJobs(_))
        ));
        assert!(matches!(
            try_bind(&[b("assistant", &[]), b("assistant", &[])]),
            Err(GrantError::DuplicateBinding(_))
        ));
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM oml_grants", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn left_out_capabilities_cannot_be_bound() {
        let c = db();
        let mut v: serde_json::Value = serde_json::from_str(POCKET_NOTES).unwrap();
        v["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id": "dance", "type": "choreography", "purpose": "Dances."}));
        let m = parse_manifest(v.to_string().as_bytes()).unwrap();
        let r = create_grant(
            &c,
            NewGrant {
                app: app(3),
                manifest: &m,
                models: &[],
                fit: &StubFit(HashMap::new()),
                bindings: &[Binding {
                    capability_id: "dance".into(),
                    models: vec![],
                }],
                limits: limits(),
                expires_at: None,
            },
            1,
        );
        assert!(matches!(r, Err(GrantError::LeftOut(_))));
    }

    #[test]
    fn revoking_keeps_only_the_app_id_and_end_time() {
        let c = db();
        let g = grant(&c, app(1), 1_000, None);
        record_activity(
            &c,
            &Activity {
                grant_id: g.id.clone(),
                at: 1_500,
                endpoint: "GET /oml/v0/host".into(),
                status: 200,
                capability_id: None,
                model_id: None,
                request_bytes: 0,
                response_bytes: 10,
            },
        )
        .unwrap();
        grant(&c, app(2), 1_000, None);
        assert!(revoke_for_app(&c, &app(1), 2_000).unwrap());
        assert!(!revoke_for_app(&c, &app(1), 3_000).unwrap());
        assert!(!revoke_for_app(&c, &app(7), 3_000).unwrap());
        // Only that app's grant ended.
        assert!(matches!(
            lookup(&c, &app(2), 3_000).unwrap(),
            Lookup::Live(_)
        ));
        c.execute(
            "DELETE FROM oml_grants WHERE app_id = ?1",
            [app(2).to_string()],
        )
        .unwrap();
        assert_eq!(
            lookup(&c, &app(1), 3_000).unwrap(),
            Lookup::Ended { ended_at: 2_000 }
        );
        // Exactly the id, the app id and the end time are left.
        let left: Vec<(String, rusqlite::types::Value)> = {
            let mut stmt = c.prepare("SELECT * FROM oml_grants").unwrap();
            let names: Vec<String> = stmt.column_names().map(|n| n.to_string()).collect();
            stmt.query_row([], |r| {
                Ok(names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.clone(), r.get(i).unwrap()))
                    .collect())
            })
            .unwrap()
        };
        use rusqlite::types::Value as V;
        let kept: Vec<(&str, &V)> = left
            .iter()
            .filter(|(_, v)| *v != V::Null)
            .map(|(n, v)| (n.as_str(), v))
            .collect();
        assert_eq!(
            kept,
            [
                ("id", &V::Text(g.id.clone())),
                ("app_id", &V::Text(app(1).to_string())),
                ("revoked_at", &V::Integer(2_000)),
            ]
        );
        for t in ["oml_grant_capabilities", "oml_grant_models", "oml_activity"] {
            let n: i64 = c
                .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{t}");
        }
        // After 30 days the app is unknown, and purge removes the row.
        let later = 2_000 + ENDED_GRANT_KEPT_MS + 1;
        assert_eq!(lookup(&c, &app(1), later).unwrap(), Lookup::Unknown);
        purge(&c, later).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM oml_grants", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        // The app may pair again: a new live grant wins over the ended one.
        grant(&c, app(1), later, None);
        assert!(matches!(
            lookup(&c, &app(1), later).unwrap(),
            Lookup::Live(_)
        ));
    }

    #[test]
    fn an_expired_grant_ends_on_lookup() {
        let c = db();
        grant(&c, app(1), 1_000, Some(5_000));
        assert!(matches!(
            lookup(&c, &app(1), 4_999).unwrap(),
            Lookup::Live(_)
        ));
        assert_eq!(
            lookup(&c, &app(1), 6_000).unwrap(),
            Lookup::Ended { ended_at: 5_000 }
        );
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM oml_grant_capabilities", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn activity_is_kept_seven_days() {
        let c = db();
        let g = grant(&c, app(1), 0, None);
        for at in [0, ACTIVITY_KEPT_MS + 10] {
            record_activity(
                &c,
                &Activity {
                    grant_id: g.id.clone(),
                    at,
                    endpoint: "GET /v1/models".into(),
                    status: 200,
                    capability_id: None,
                    model_id: None,
                    request_bytes: 0,
                    response_bytes: 1,
                },
            )
            .unwrap();
        }
        purge(&c, ACTIVITY_KEPT_MS + 20).unwrap();
        let left = list_activity(&c, &g.id).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].at, ACTIVITY_KEPT_MS + 10);
    }

    fn activity(grant_id: &str, at: i64) -> Activity {
        Activity {
            grant_id: grant_id.into(),
            at,
            endpoint: "GET /v1/models".into(),
            status: 200,
            capability_id: None,
            model_id: None,
            request_bytes: 0,
            response_bytes: 1,
        }
    }

    #[test]
    fn purge_ends_grants_of_apps_that_never_reconnect() {
        let c = db();
        let g = grant(&c, app(1), 1_000, Some(5_000));
        grant(&c, app(2), 1_000, None);
        grant(&c, app(3), 1_000, Some(50_000));
        record_activity(&c, &activity(&g.id, 2_000)).unwrap();
        // The app never asks again; housekeeping ends its grant at its expiry time.
        purge(&c, 10_000).unwrap();
        let ended: Vec<(String, Option<i64>, Option<String>)> = c
            .prepare("SELECT app_id, revoked_at, manifest_json FROM oml_grants ORDER BY app_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(ended[0], (app(1).to_string(), Some(5_000), None));
        assert_eq!(ended[1].1, None);
        assert_eq!(ended[2].1, None);
        assert_eq!(list_activity(&c, &g.id).unwrap(), vec![]);
        let n: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM oml_grant_capabilities WHERE grant_id = ?1",
                [&g.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
        assert_eq!(end_expired(&c, 10_000).unwrap(), 0);
        assert_eq!(end_expired(&c, 60_000).unwrap(), 1);
    }

    #[test]
    fn a_live_row_must_hold_its_manifest_and_an_ended_one_nothing() {
        let c = db();
        let live_without_manifest = c.execute(
            "INSERT INTO oml_grants (id, app_id, app_name, manifest_json, manifest_digest,
                 limits_json, created_at)
             VALUES ('g', 'a', 'n', NULL, 'd', '{}', 1)",
            [],
        );
        assert!(live_without_manifest.is_err());
        let ended_with_name = c.execute(
            "INSERT INTO oml_grants (id, app_id, app_name, revoked_at) VALUES ('g', 'a', 'n', 1)",
            [],
        );
        assert!(ended_with_name.is_err());
        c.execute(
            "INSERT INTO oml_grants (id, app_id, revoked_at) VALUES ('g', 'a', 1)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn activity_needs_a_live_grant_and_is_capped() {
        let c = db();
        let g = grant(&c, app(1), 0, None);
        for at in 0..MAX_ACTIVITY_PER_GRANT + 5 {
            assert!(record_activity(&c, &activity(&g.id, at)).unwrap());
        }
        let kept = list_activity(&c, &g.id).unwrap();
        assert_eq!(kept.len() as i64, MAX_ACTIVITY_PER_GRANT);
        assert_eq!(kept[0].at, 5);
        revoke_for_app(&c, &app(1), 2_000).unwrap();
        assert!(!record_activity(&c, &activity(&g.id, 2_001)).unwrap());
        assert_eq!(list_activity(&c, &g.id).unwrap(), vec![]);
    }

    #[test]
    fn endpoint_ids_are_lowercase_hex() {
        let id = EndpointId::from_bytes([0xab; 32]);
        assert_eq!(id.to_string(), "ab".repeat(32));
        assert_eq!(EndpointId::from_hex(&"AB".repeat(32)), Some(id));
        assert_eq!(EndpointId::from_hex("ab"), None);
        assert_eq!(EndpointId::from_hex(&"zz".repeat(32)), None);
        assert_eq!(EndpointId::from_hex(&"é".repeat(32)), None);
    }

    #[test]
    fn limits_serialise_as_the_openapi_shape() {
        let v = serde_json::to_value(limits()).unwrap();
        assert_eq!(v["long_jobs_window"], "idle_only");
        let daily = Limits {
            long_jobs_window: LongJobsWindow::Daily {
                start: "01:00".into(),
                end: "06:00".into(),
            },
            ..limits()
        };
        let v = serde_json::to_value(&daily).unwrap();
        assert_eq!(
            v["long_jobs_window"],
            serde_json::json!({"start": "01:00", "end": "06:00"})
        );
        assert_eq!(serde_json::from_value::<Limits>(v).unwrap(), daily);
    }
}
