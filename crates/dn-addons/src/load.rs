//! Loading a build's add-ons, the same on every runtime (ADR-0013 §2, §3): each add-on's
//! manifest is checked (API major, ids, permissions), ids that overlap are refused for both
//! add-ons, `register` runs with a panic caught, every tool and job is claimed in the
//! ownership table, and what the person allowed is read back as its grants. An add-on that
//! fails any step isn't loaded, and says why ([`NotRunning`]).
//!
//! What a runtime does around it (its tools in an executor, its jobs in a scheduler,
//! forgetting add-ons that left the build) stays the runtime's.

use crate::{NotRunning, grants_for, register, store};
use dn_core::Id;
use dn_core::origin::OriginId;
use dn_plugin_api::{
    ChatScope, Grants, GrantsHandle, Permission, Plugin, PluginId, PluginManifest, Registrations,
    permission_request_sha256,
};
use rusqlite::Connection;
use std::sync::Arc;

/// One add-on, loaded or with the reason it isn't.
pub struct Loaded {
    pub plugin: Arc<dyn Plugin>,
    pub manifest: PluginManifest,
    pub grants: GrantsHandle,
    pub registrations: Option<Registrations>,
    pub not_running: Option<NotRunning>,
    /// With [`Consent::Signed`]: the services whose content it may read (ADR-0022), each
    /// declared by a request the running manifest still makes. Empty with
    /// [`Consent::Stored`], where the app reads its own table.
    pub signed_origins: Vec<OriginId>,
    /// With [`Consent::Signed`]: `models` was allowed with cloud models. `false` with
    /// [`Consent::Stored`], where the app reads its own switch.
    pub signed_models_cloud: bool,
}

impl Loaded {
    /// Whether it loaded: no reason against it, and its registrations made.
    pub fn loaded(&self) -> bool {
        self.not_running.is_none() && self.registrations.is_some()
    }
}

/// Where an add-on's grants come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Consent {
    /// What the person allowed on this runtime, as stored (the app).
    Stored,
    /// On a Node: the consents signed on a paired desktop (ADR-0014 §6a), one per add-on,
    /// each parsed from a stored consent's message after its checks held again at this
    /// load. An add-on with no entry is allowed nothing. The app's consent tables never
    /// grant here.
    Signed(Vec<SignedGrants>),
}

/// What one signed consent allows, as its message says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedGrants {
    pub plugin: PluginId,
    /// `false` grants nothing.
    pub enabled: bool,
    pub permissions: Vec<SignedPermission>,
    pub origins: Vec<SignedOrigin>,
}

/// One permission the person decided, for the request with `request_sha256`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedPermission {
    pub request_sha256: [u8; 32],
    pub allowed: bool,
    pub scope: SignedScope,
}

/// A permission's scope. Each permission has its own kind: `chats.read` its chats,
/// `knowledge.search` its projects, `models` local or cloud, the rest none. A scope of
/// another kind than its permission's grants nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignedScope {
    None,
    Chats(ChatScope),
    KnowledgeProjects(Vec<Id>),
    Models { cloud: bool },
}

/// A service whose content the add-on may read, with the hash of the request declaring it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedOrigin {
    pub origin: OriginId,
    pub request_sha256: [u8; 32],
}

/// The grants, origins and cloud-models choice of `signed` for the running `manifest`: a
/// permission only if it's allowed and the manifest makes a request with the same hash
/// (which covers the API major); an origin only while its declaring request's hash is
/// unchanged. Nothing when there's no consent, or it's off.
fn from_signed(
    manifest: &PluginManifest,
    signed: Option<&SignedGrants>,
) -> (Grants, Vec<OriginId>, bool) {
    let Some(signed) = signed.filter(|s| s.enabled) else {
        return (Grants::none(), Vec::new(), false);
    };
    let requests: Vec<([u8; 32], Permission)> = manifest
        .permissions
        .iter()
        .map(|r| {
            (
                permission_request_sha256(manifest.api_major, r),
                r.permission(),
            )
        })
        .collect();
    let mut allowed = Vec::new();
    let mut chats = ChatScope::Projects(Vec::new());
    let mut knowledge = Vec::new();
    let mut cloud = false;
    for p in signed.permissions.iter().filter(|p| p.allowed) {
        let Some((_, perm)) = requests.iter().find(|(h, _)| *h == p.request_sha256) else {
            continue;
        };
        let fits = match (&p.scope, perm) {
            (SignedScope::Chats(c), Permission::ChatsRead) => {
                chats = c.clone();
                true
            }
            (SignedScope::KnowledgeProjects(k), Permission::KnowledgeSearch) => {
                knowledge = k.clone();
                true
            }
            (SignedScope::Models { cloud: c }, Permission::Models) => {
                cloud = *c;
                true
            }
            (SignedScope::None, p) => !matches!(
                p,
                Permission::ChatsRead | Permission::KnowledgeSearch | Permission::Models
            ),
            _ => false,
        };
        if fits {
            allowed.push(*perm);
        }
    }
    let origins = signed
        .origins
        .iter()
        .filter(|o| requests.iter().any(|(h, _)| *h == o.request_sha256))
        .map(|o| o.origin.clone())
        .collect();
    let consent = dn_plugin_api::Consent::new(allowed)
        .with_chats(chats)
        .with_knowledge_projects(knowledge);
    // Every permission comes from the manifest's own requests, so it can't be refused; if
    // it were, nothing is granted.
    let grants = Grants::new(manifest, consent).unwrap_or_else(|_| Grants::none());
    (grants, origins, cloud)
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
                signed_origins: Vec::new(),
                signed_models_cloud: false,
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
        match &consent {
            Consent::Stored => match store::state(db, &e.manifest.id) {
                Ok(st) => e.grants = GrantsHandle::new(grants_for(&e.manifest, &st)),
                Err(err) => {
                    e.not_running = Some(NotRunning::FailedToStart {
                        message: format!("its saved choices can't be read ({err})"),
                    });
                    continue;
                }
            },
            Consent::Signed(all) => {
                let ours = all.iter().find(|s| s.plugin == e.manifest.id);
                let (grants, origins, cloud) = from_signed(&e.manifest, ours);
                e.grants = GrantsHandle::new(grants);
                e.signed_origins = origins;
                e.signed_models_cloud = cloud;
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
        // On a Node, the app's rows in its database aren't consent: with no signed consent
        // nothing is allowed.
        let node = load(|| Some(&c), vec![Arc::clone(&a)], Consent::Signed(vec![]));
        assert!(node[0].loaded());
        assert!(!may_remember(&node[0]));
        // Turned off: no grants, whatever was allowed.
        store::set_enabled(&c, &m.id, false).unwrap();
        let off = load(|| Some(&c), vec![a], Consent::Stored);
        assert!(!may_remember(&off[0]));
    }

    fn req_hash(m: &PluginManifest, r: &dn_plugin_api::PermissionRequest) -> [u8; 32] {
        permission_request_sha256(m.api_major, r)
    }

    fn allow(m: &PluginManifest, r: &dn_plugin_api::PermissionRequest) -> SignedPermission {
        SignedPermission {
            request_sha256: req_hash(m, r),
            allowed: true,
            scope: SignedScope::None,
        }
    }

    fn network(hosts: &[&str]) -> dn_plugin_api::PermissionRequest {
        dn_plugin_api::PermissionRequest::Network {
            hosts: hosts.iter().map(|h| h.to_string()).collect(),
        }
    }

    fn tools(t: &str) -> dn_plugin_api::PermissionRequest {
        dn_plugin_api::PermissionRequest::ToolsCall {
            tools: vec![t.into()],
        }
    }

    #[test]
    fn a_signed_consent_grants_only_for_requests_with_the_same_hash() {
        use dn_plugin_api::PermissionRequest as R;
        let given = PluginManifest::new(PluginId::new("twin").unwrap(), "Twin", "1.0.0")
            .with_permission(R::Memory)
            .with_permission(network(&["api.example.com"]))
            .with_permission(tools("mcp.gmail.*"))
            .with_permission(R::ChatsRead)
            .with_permission(R::Models)
            .with_permission(R::Notify);
        let gmail = OriginId::mcp("google-gmail").unwrap();
        let signed = SignedGrants {
            plugin: given.id.clone(),
            enabled: true,
            permissions: vec![
                allow(&given, &R::Memory),
                allow(&given, &network(&["api.example.com"])),
                allow(&given, &tools("mcp.gmail.*")),
                SignedPermission {
                    scope: SignedScope::Chats(ChatScope::All),
                    ..allow(&given, &R::ChatsRead)
                },
                SignedPermission {
                    scope: SignedScope::Models { cloud: true },
                    ..allow(&given, &R::Models)
                },
                SignedPermission {
                    allowed: false,
                    ..allow(&given, &R::Notify)
                },
            ],
            origins: vec![SignedOrigin {
                origin: gmail.clone(),
                request_sha256: req_hash(&given, &tools("mcp.gmail.*")),
            }],
        };
        let (g, origins, cloud) = from_signed(&given, Some(&signed));
        for p in [
            Permission::Memory,
            Permission::Network,
            Permission::ToolsCall,
            Permission::ChatsRead,
            Permission::Models,
        ] {
            assert!(g.allows(p), "{p:?}");
        }
        assert!(!g.allows(Permission::Notify), "decided no");
        assert_eq!(origins, std::slice::from_ref(&gmail));
        assert!(cloud);

        // A new version with another host and other tools: only those two go, and the
        // origin their tools request declared goes with them.
        let next = PluginManifest::new(given.id.clone(), "Twin", "1.1.0")
            .with_permission(R::Memory)
            .with_permission(network(&["evil.example.com"]))
            .with_permission(tools("mcp.*"))
            .with_permission(R::ChatsRead)
            .with_permission(R::Models)
            .with_permission(R::Notify);
        let (g, origins, cloud) = from_signed(&next, Some(&signed));
        assert!(g.allows(Permission::Memory) && g.allows(Permission::ChatsRead));
        assert!(!g.allows(Permission::Network) && !g.allows(Permission::ToolsCall));
        assert!(origins.is_empty());
        assert!(cloud);

        // A later API major changes every request's hash: nothing is granted.
        let mut later = given.clone();
        later.api_major += 1;
        let (g, origins, _) = from_signed(&later, Some(&signed));
        assert!(Permission::ALL.iter().all(|p| !g.allows(*p)));
        assert!(origins.is_empty());

        // Turned off, or no consent at all: nothing.
        let off = SignedGrants {
            enabled: false,
            ..signed.clone()
        };
        for s in [Some(&off), None] {
            let (g, origins, cloud) = from_signed(&given, s);
            assert!(Permission::ALL.iter().all(|p| !g.allows(*p)));
            assert!(origins.is_empty() && !cloud);
        }

        // A scope of another kind than its permission's grants nothing.
        let odd = SignedGrants {
            permissions: vec![SignedPermission {
                scope: SignedScope::Chats(ChatScope::All),
                ..allow(&given, &R::Memory)
            }],
            ..signed
        };
        assert!(!from_signed(&given, Some(&odd)).0.allows(Permission::Memory));
    }

    #[test]
    fn load_grants_from_the_signed_consent_of_each_add_on_only() {
        let c = db();
        let (m, a) = remembering("twin");
        let (_, other) = remembering("brief");
        let signed = SignedGrants {
            plugin: m.id.clone(),
            enabled: true,
            permissions: vec![allow(&m, &dn_plugin_api::PermissionRequest::Memory)],
            origins: Vec::new(),
        };
        let l = load(|| Some(&c), vec![a, other], Consent::Signed(vec![signed]));
        assert!(l.iter().all(Loaded::loaded));
        assert!(may_remember(&l[0]));
        assert!(
            !may_remember(&l[1]),
            "an add-on with no consent gets nothing"
        );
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
