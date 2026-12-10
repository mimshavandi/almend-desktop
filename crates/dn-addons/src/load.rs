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

/// Where an add-on's grants come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    /// What the person allowed on this runtime, as stored (the app).
    Stored,
    /// Nothing yet: on a Node consent comes from a paired desktop (ADR-0014 §6a), so rows
    /// already in its database don't become grants.
    NotYet,
}

/// Loads `plugins` against the runtime's database, which `db` opens (`None` when it can't
/// be: every add-on then fails to start, with that reason). Every add-on's `register` runs
/// before `db` is called, so no lock is held while add-on code runs.
pub fn load<D: std::ops::Deref<Target = Connection>>(
    db: impl FnOnce() -> Option<D>,
    plugins: Vec<Arc<dyn Plugin>>,
    consent: Consent,
) -> Vec<Loaded> {
    let mut entries: Vec<Loaded> = plugins
        .into_iter()
        .enumerate()
        .filter_map(|(n, plugin)| {
            // The add-on's own code, with a panic caught like `register`'s. One whose
            // manifest can't be read can't be named either: it's left out, and said so.
            let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let manifest = plugin.manifest().clone();
                let checked = manifest.validate();
                (manifest, checked)
            }));
            let Ok((manifest, checked)) = read else {
                // Its manifest can't be read, so its id is unknown: it's named by its place.
                eprintln!(
                    "add-on number {} of this build stopped with an internal error while starting",
                    n + 1
                );
                return None;
            };
            let not_running = checked.err().map(|e| match e.kind {
                dn_plugin_api::ErrorKind::Incompatible => {
                    NotRunning::Incompatible { message: e.message }
                }
                _ => NotRunning::FailedToStart { message: e.message },
            });
            Some(Loaded {
                plugin,
                manifest,
                grants: GrantsHandle::new(Grants::none()),
                registrations: None,
                not_running,
            })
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
    let registered: Vec<Option<Registrations>> = entries
        .iter_mut()
        .map(|e| {
            if e.not_running.is_some() {
                return None;
            }
            match register(&e.plugin, &e.manifest) {
                Ok(r) => Some(r),
                Err(message) => {
                    e.not_running = Some(NotRunning::FailedToStart { message });
                    None
                }
            }
        })
        .collect();
    let db = db();
    for (e, regs) in entries.iter_mut().zip(registered) {
        let Some(regs) = regs else {
            continue;
        };
        let Some(db) = db.as_deref() else {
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
            Ok(_) if consent == Consent::NotYet => {}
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
        let l = load(|| Some(&c), vec![addon("twin", false)], Consent::Stored);
        assert!(l[0].loaded(), "{:?}", l[0].not_running);
    }

    #[test]
    fn overlapping_ids_a_panic_and_no_database_each_say_why() {
        let c = db();
        let l = load(
            || Some(&c),
            vec![
                addon("twin", false),
                addon("twin.extra", false),
                addon("brief", true),
            ],
            Consent::Stored,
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
        let l = load(
            || None::<&Connection>,
            vec![addon("twin", false)],
            Consent::Stored,
        );
        assert!(
            matches!(&l[0].not_running, Some(NotRunning::FailedToStart { message }) if message.contains("database"))
        );
    }

    #[test]
    fn every_register_runs_before_the_database_is_opened() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static REGISTERED: AtomicUsize = AtomicUsize::new(0);
        struct Counting(PluginManifest);
        impl Plugin for Counting {
            fn manifest(&self) -> &PluginManifest {
                &self.0
            }
            fn register(&self, _: &mut Registrar) -> Result<(), PluginError> {
                REGISTERED.fetch_add(1, Ordering::SeqCst);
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
        let c = db();
        let plugins: Vec<Arc<dyn Plugin>> = ["one", "two"]
            .into_iter()
            .map(|id| {
                Arc::new(Counting(PluginManifest::new(
                    PluginId::new(id).unwrap(),
                    id,
                    "1.0.0",
                ))) as Arc<dyn Plugin>
            })
            .collect();
        let l = load(
            || {
                assert_eq!(
                    REGISTERED.load(Ordering::SeqCst),
                    2,
                    "a register ran with the database open"
                );
                Some(&c)
            },
            plugins,
            Consent::Stored,
        );
        assert!(l.iter().all(Loaded::loaded));
    }

    /// Whether `l` may use its memory, asked through a real `Host`.
    fn may_remember(l: &Loaded) -> bool {
        use dn_plugin_api::testing::{FakeBackend, block_on};
        let host = Host::new(
            Arc::new(FakeBackend::new()),
            l.grants.clone(),
            dn_plugin_api::Caller::for_job(&l.manifest, "daily", Id::new()),
        );
        block_on(host.memory().list()).is_ok()
    }

    fn remembering(id: &str) -> (PluginManifest, Arc<dyn Plugin>) {
        let m = PluginManifest::new(PluginId::new(id).unwrap(), id, "1.0.0")
            .with_permission(dn_plugin_api::PermissionRequest::Memory);
        (m.clone(), Arc::new(Addon { m, panics: false }))
    }

    #[test]
    fn stored_consent_is_a_grant_in_the_app_but_not_on_a_node() {
        let c = db();
        let (m, a) = remembering("twin");
        store::save_consent(
            &c,
            &m,
            &[dn_plugin_api::Permission::Memory],
            &dn_plugin_api::Consent::new([dn_plugin_api::Permission::Memory]),
        )
        .unwrap();
        let app = load(|| Some(&c), vec![Arc::clone(&a)], Consent::Stored);
        assert!(may_remember(&app[0]), "the app's stored consent is a grant");
        // On a Node, rows in its database aren't consent: nothing is allowed.
        let node = load(|| Some(&c), vec![Arc::clone(&a)], Consent::NotYet);
        assert!(node[0].loaded());
        assert!(!may_remember(&node[0]));
        // Turned off: no grants, whatever was allowed.
        store::set_enabled(&c, &m.id, false).unwrap();
        let off = load(|| Some(&c), vec![a], Consent::Stored);
        assert!(!may_remember(&off[0]));
    }

    #[test]
    fn an_add_on_whose_manifest_panics_is_left_out_not_fatal() {
        struct Broken;
        impl Plugin for Broken {
            fn manifest(&self) -> &PluginManifest {
                panic!("no manifest")
            }
            fn register(&self, _: &mut Registrar) -> Result<(), PluginError> {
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
        let c = db();
        let l = load(
            || Some(&c),
            vec![Arc::new(Broken), addon("twin", false)],
            Consent::Stored,
        );
        assert_eq!(l.len(), 1);
        assert!(l[0].loaded());
    }
}
