//! Loading a build's add-ons, the same on every runtime (ADR-0013 §2, §3): each add-on's
//! manifest is checked (API major, ids, permissions), ids that overlap are refused for both
//! add-ons, `register` runs with a panic caught, every tool and job is claimed in the
//! ownership table, and what the person allowed is read back as its grants. An add-on that
//! fails any step isn't loaded, and says why ([`NotRunning`]).
//!
//! What a runtime does around it (its tools in an executor, its jobs in a scheduler,
//! forgetting add-ons that left the build) stays the runtime's.

use crate::{NotRunning, grants_for, register, store};
use dn_plugin_api::{Grants, GrantsHandle, Plugin, PluginManifest, Registrations};
use rusqlite::Connection;
use std::sync::Arc;

/// One add-on, loaded or with the reason it isn't.
pub struct Loaded {
    pub plugin: Arc<dyn Plugin>,
    pub manifest: PluginManifest,
    pub grants: GrantsHandle,
    pub registrations: Option<Registrations>,
    pub not_running: Option<NotRunning>,
}

impl Loaded {
    /// Whether it loaded: no reason against it, and its registrations made.
    pub fn loaded(&self) -> bool {
        self.not_running.is_none() && self.registrations.is_some()
    }
}

/// Loads `plugins` against the runtime's database `db` (`None` when it can't be opened:
/// every add-on then fails to start, with that reason).
pub fn load(db: Option<&Connection>, plugins: Vec<Arc<dyn Plugin>>) -> Vec<Loaded> {
    let mut entries: Vec<Loaded> = plugins
        .into_iter()
        .map(|plugin| {
            let manifest = plugin.manifest().clone();
            let not_running = manifest.validate().err().map(|e| match e.kind {
                dn_plugin_api::ErrorKind::Incompatible => {
                    NotRunning::Incompatible { message: e.message }
                }
                _ => NotRunning::FailedToStart { message: e.message },
            });
            Loaded {
                plugin,
                manifest,
                grants: GrantsHandle::new(Grants::none()),
                registrations: None,
                not_running,
            }
        })
        .collect();
    // Overlapping ids: refuse both, so neither can look like the other.
    for i in 0..entries.len() {
        for j in i + 1..entries.len() {
            if entries[i]
                .manifest
                .id
                .conflicts_with(&entries[j].manifest.id)
            {
                let msg = format!(
                    "its id overlaps with the add-on `{}`",
                    entries[j].manifest.id
                );
                let other = format!(
                    "its id overlaps with the add-on `{}`",
                    entries[i].manifest.id
                );
                entries[i]
                    .not_running
                    .get_or_insert(NotRunning::FailedToStart { message: msg });
                entries[j]
                    .not_running
                    .get_or_insert(NotRunning::FailedToStart { message: other });
            }
        }
    }
    for e in &mut entries {
        if e.not_running.is_some() {
            continue;
        }
        let regs = match register(&e.plugin, &e.manifest) {
            Ok(r) => r,
            Err(message) => {
                e.not_running = Some(NotRunning::FailedToStart { message });
                continue;
            }
        };
        let Some(db) = db else {
            e.not_running = Some(NotRunning::FailedToStart {
                message: "the local database is unavailable".into(),
            });
            continue;
        };
        let claims = regs
            .tools
            .iter()
            .map(|t| (store::Owned::Tool, t.capability_id.clone()))
            .chain(regs.jobs.iter().map(|j| {
                (
                    store::Owned::Job,
                    format!("{}/{}", e.manifest.id, j.decl.id),
                )
            }));
        let mut refused = None;
        for (kind, key) in claims {
            if let Err(m) = store::claim(db, kind, &key, &e.manifest.id) {
                refused = Some(m);
                break;
            }
        }
        if let Some(message) = refused {
            e.not_running = Some(NotRunning::FailedToStart { message });
            continue;
        }
        match store::state(db, &e.manifest.id) {
            Ok(st) => e.grants = GrantsHandle::new(grants_for(&e.manifest, &st)),
            Err(err) => {
                e.not_running = Some(NotRunning::FailedToStart {
                    message: format!("its saved choices can't be read ({err})"),
                });
                continue;
            }
        }
        e.registrations = Some(regs);
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_plugin_api::{BoxFuture, Host, Id, PluginError, PluginId, Registrar};

    struct Addon {
        m: PluginManifest,
        panics: bool,
    }

    impl Plugin for Addon {
        fn manifest(&self) -> &PluginManifest {
            &self.m
        }
        fn register(&self, _: &mut Registrar) -> Result<(), PluginError> {
            if self.panics {
                panic!("register failed");
            }
            Ok(())
        }
        fn forget_conversation<'a>(
            &'a self,
            _: &'a Host,
            _: Id,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
        fn delete_all<'a>(&'a self, _: &'a Host) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn addon(id: &str, panics: bool) -> Arc<dyn Plugin> {
        Arc::new(Addon {
            m: PluginManifest::new(PluginId::new(id).unwrap(), id, "1.0.0"),
            panics,
        })
    }

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in store::migrations() {
            c.execute_batch(m).unwrap();
        }
        c
    }

    #[test]
    fn an_add_on_loads_with_nothing_allowed_until_the_person_allows_it() {
        let c = db();
        let l = load(Some(&c), vec![addon("twin", false)]);
        assert!(l[0].loaded(), "{:?}", l[0].not_running);
    }

    #[test]
    fn overlapping_ids_a_panic_and_no_database_each_say_why() {
        let c = db();
        let l = load(
            Some(&c),
            vec![
                addon("twin", false),
                addon("twin.extra", false),
                addon("brief", true),
            ],
        );
        for e in &l {
            assert!(!e.loaded(), "{} loaded", e.manifest.id);
        }
        assert!(
            matches!(&l[0].not_running, Some(NotRunning::FailedToStart { message }) if message.contains("overlaps"))
        );
        assert!(
            matches!(&l[2].not_running, Some(NotRunning::FailedToStart { message }) if message.contains("internal error"))
        );
        let l = load(None, vec![addon("twin", false)]);
        assert!(
            matches!(&l[0].not_running, Some(NotRunning::FailedToStart { message }) if message.contains("database"))
        );
    }
}
