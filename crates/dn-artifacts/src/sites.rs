//! The sites an artifact may reach (ADR-0024 Amendment E): exact host names, none by default, at
//! most [`MAX_SITES`] per artifact, never an address of this computer or the local network.
//! This module holds the rules for a name and the per-artifact list; the egress proxy checks the
//! address again after resolving, because a name can point at a private address.

use crate::error::{ArtifactError, Result};
use dn_core::Id;
use rusqlite::{Connection, params};
use url::Host;

/// The most sites one artifact may reach.
pub const MAX_SITES: usize = 10;

/// Why a typed site was refused. The `Display` text is what the person reads under the field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SiteError {
    #[error("Type a site name, such as api.example.com.")]
    Empty,
    #[error("Add one site at a time. Wildcards aren't allowed.")]
    Wildcard,
    #[error("Almend can't reach addresses on this computer or your network.")]
    Local,
    #[error("That isn't a site name.")]
    NotASite,
}

/// A site as stored and compared: the ASCII (punycode) host, lower case, no trailing dot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// What is compared and sent: ASCII, `xn--` for non-ASCII names.
    pub host: String,
}

fn local_name(h: &str) -> bool {
    h == "localhost"
        || [
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home",
            ".corp",
            ".intranet",
        ]
        .iter()
        .any(|s| h.ends_with(s))
}

/// Reduces what the person typed to one host. A `https://` address is cut to its host; any other
/// scheme, a port, a user name, a wildcard, an address or a name on this computer's network is
/// refused.
pub fn normalize(input: &str) -> std::result::Result<Site, SiteError> {
    let t = input.trim();
    if t.is_empty() {
        return Err(SiteError::Empty);
    }
    if t.contains('*') {
        return Err(SiteError::Wildcard);
    }
    let rest = match t.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return Err(SiteError::NotASite),
        None => t,
    };
    // Cut a path, query or fragment; what is left must be only a host.
    let host_part = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host_part.is_empty()
        || host_part.contains(['@', ':', ' ', '\\', '%']) && !host_part.starts_with('[')
    {
        return Err(if host_part.is_empty() {
            SiteError::Empty
        } else {
            SiteError::NotASite
        });
    }
    if host_part.starts_with('[') {
        return Err(SiteError::Local);
    }
    let host_part = host_part.strip_suffix('.').unwrap_or(host_part);
    match Host::parse(host_part) {
        Ok(Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            if !d.contains('.') || local_name(&d) {
                return Err(SiteError::Local);
            }
            let ok = d.len() <= 253
                && d.split('.').all(|l| {
                    !l.is_empty()
                        && l.len() <= 63
                        && !l.starts_with('-')
                        && !l.ends_with('-')
                        && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            if !ok {
                return Err(SiteError::NotASite);
            }
            // A numeric last label is an address in disguise (`1.2.3.4`, `0x7f.1`).
            if d.rsplit('.')
                .next()
                .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
            {
                return Err(SiteError::Local);
            }
            Ok(Site { host: d })
        }
        Ok(_) => Err(SiteError::Local),
        Err(_) => Err(SiteError::NotASite),
    }
}

pub(crate) const MIGRATION: &str = r#"
CREATE TABLE artifact_sites (
    artifact_id TEXT NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    host        TEXT NOT NULL,
    added_at    TEXT NOT NULL,
    PRIMARY KEY (artifact_id, host)
) WITHOUT ROWID;
"#;

/// One allowed site of one artifact.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AllowedSite {
    pub host: String,
    /// RFC 3339.
    pub added_at: String,
}

/// An artifact's list over a connection the app owns. Migrations must have run.
pub struct Sites<'a> {
    conn: &'a Connection,
}

impl<'a> Sites<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    /// The artifact's sites, in the order they were added.
    pub fn list(&self, id: Id) -> Result<Vec<AllowedSite>> {
        let mut st = self.conn.prepare(
            "SELECT host, added_at FROM artifact_sites WHERE artifact_id = ?1 ORDER BY added_at, host",
        )?;
        let rows = st
            .query_map([id.to_string()], |r| {
                Ok(AllowedSite {
                    host: r.get(0)?,
                    added_at: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Adds `site`. Refused at [`MAX_SITES`]; a site already on the list is not added twice.
    pub fn add(&self, id: Id, site: &Site) -> Result<AllowedSite> {
        let tx = self.conn.unchecked_transaction()?;
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM artifact_sites WHERE artifact_id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )?;
        let have: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM artifact_sites WHERE artifact_id = ?1 AND host = ?2)",
            params![id.to_string(), site.host],
            |r| r.get(0),
        )?;
        if have {
            return Err(ArtifactError::SiteListed);
        }
        if n >= MAX_SITES as i64 {
            return Err(ArtifactError::SiteLimit);
        }
        let added_at: String = tx
            .query_row(
                "INSERT INTO artifact_sites (artifact_id, host, added_at)
                 VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) RETURNING added_at",
                params![id.to_string(), site.host],
                |r| r.get(0),
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    ArtifactError::NotFound { id }
                }
                e => e.into(),
            })?;
        tx.commit()?;
        Ok(AllowedSite {
            host: site.host.clone(),
            added_at,
        })
    }

    /// Removes a site; false when it wasn't there.
    pub fn remove(&self, id: Id, host: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM artifact_sites WHERE artifact_id = ?1 AND host = ?2",
            params![id.to_string(), host],
        )? > 0)
    }

    /// Whether `host` (ASCII, any case) is on the artifact's list. Exact match only.
    pub fn allows(&self, id: Id, host: &str) -> Result<bool> {
        let h = host.to_ascii_lowercase();
        let h = h.strip_suffix('.').unwrap_or(&h);
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM artifact_sites WHERE artifact_id = ?1 AND host = ?2)",
            params![id.to_string(), h],
            |r| r.get(0),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(s: &str) -> String {
        normalize(s).unwrap().host
    }

    #[test]
    fn a_name_is_reduced_to_its_host() {
        assert_eq!(site("api.example.com"), "api.example.com");
        assert_eq!(site("  API.Example.COM. "), "api.example.com");
        assert_eq!(
            site("https://api.example.com/v1/x?y=1#z"),
            "api.example.com"
        );
    }

    #[test]
    fn exactly_the_name_given_is_the_site() {
        assert_eq!(site("example.com"), "example.com");
        assert_ne!(site("cdn.example.com"), site("example.com"));
    }

    #[test]
    fn a_look_alike_name_is_kept_in_punycode() {
        assert_eq!(site("bücher.example"), "xn--bcher-kva.example");
    }

    #[test]
    fn wildcards_are_refused() {
        for s in [
            "*.example.com",
            "*",
            "a.*.example.com",
            "https://*.example.com",
        ] {
            assert_eq!(normalize(s), Err(SiteError::Wildcard), "{s}");
        }
    }

    #[test]
    fn this_computer_and_the_local_network_are_refused() {
        for s in [
            "localhost",
            "foo.localhost",
            "127.0.0.1",
            "192.168.1.5",
            "10.0.0.1",
            "169.254.169.254",
            "0x7f.0.0.1",
            "2130706433",
            "017700000001",
            "1.2.3",
            "[::1]",
            "https://[::1]/",
            "printer.local",
            "router",
            "db.internal",
            "nas.lan",
        ] {
            assert_eq!(normalize(s), Err(SiteError::Local), "{s}");
        }
    }

    #[test]
    fn other_schemes_ports_and_user_names_are_not_sites() {
        for s in [
            "http://api.example.com",
            "ftp://api.example.com",
            "api.example.com:8080",
            "user@api.example.com",
            "https://user:pw@api.example.com",
            "not a site",
            "a b.example",
            "-a.example.com",
        ] {
            assert_eq!(normalize(s), Err(SiteError::NotASite), "{s}");
        }
        assert_eq!(normalize(""), Err(SiteError::Empty));
        assert_eq!(normalize("   "), Err(SiteError::Empty));
        assert_eq!(normalize("https://"), Err(SiteError::Empty));
    }

    use crate::store::tests::db;
    use crate::{ArtifactStore, OpContext};
    use dn_core::artifact::ArtifactType;

    fn artifact(conn: &Connection, conv: Id) -> Id {
        ArtifactStore::new(conn)
            .create(
                conv,
                &ArtifactType::React,
                "App",
                "export default () => null;",
                &[],
                &[],
                &OpContext::model(None),
            )
            .unwrap()
            .artifact_id
    }

    #[test]
    fn a_new_artifact_reaches_no_site_and_only_the_exact_name_once_added() {
        let conn = db();
        let conv = Id::new();
        let id = artifact(&conn, conv);
        let s = Sites::new(&conn);
        assert!(s.list(id).unwrap().is_empty());
        assert!(!s.allows(id, "api.example.com").unwrap());
        s.add(id, &normalize("api.example.com").unwrap()).unwrap();
        assert!(s.allows(id, "api.example.com").unwrap());
        assert!(
            s.allows(id, "API.example.com.").unwrap(),
            "case and the root dot don't matter"
        );
        assert!(!s.allows(id, "example.com").unwrap());
        assert!(!s.allows(id, "cdn.api.example.com").unwrap());
        assert!(!s.allows(id, "evilapi.example.com").unwrap());
        assert!(
            !s.allows(Id::new(), "api.example.com").unwrap(),
            "another artifact's list"
        );
    }

    #[test]
    fn the_eleventh_site_and_a_duplicate_are_refused() {
        let conn = db();
        let conv = Id::new();
        let id = artifact(&conn, conv);
        let s = Sites::new(&conn);
        for i in 0..MAX_SITES {
            s.add(id, &normalize(&format!("s{i}.example.com")).unwrap())
                .unwrap();
        }
        assert!(matches!(
            s.add(id, &normalize("s11.example.com").unwrap()),
            Err(ArtifactError::SiteLimit)
        ));
        assert!(matches!(
            s.add(id, &normalize("s0.example.com").unwrap()),
            Err(ArtifactError::SiteListed)
        ));
        assert_eq!(s.list(id).unwrap().len(), MAX_SITES);
        assert!(s.remove(id, "s0.example.com").unwrap());
        assert!(!s.remove(id, "s0.example.com").unwrap());
        s.add(id, &normalize("s11.example.com").unwrap()).unwrap();
    }

    #[test]
    fn a_site_for_an_artifact_that_doesnt_exist_is_refused_and_the_list_goes_with_the_artifact() {
        let conn = db();
        let conv = Id::new();
        let s = Sites::new(&conn);
        assert!(matches!(
            s.add(Id::new(), &normalize("a.example.com").unwrap()),
            Err(ArtifactError::NotFound { .. })
        ));
        let id = artifact(&conn, conv);
        s.add(id, &normalize("a.example.com").unwrap()).unwrap();
        conn.execute(
            "DELETE FROM artifact_artifacts WHERE id = ?1",
            [id.to_string()],
        )
        .unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM artifact_sites", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
