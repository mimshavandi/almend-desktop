// SPDX-License-Identifier: Elastic-2.0
//! Loading a build's add-ons, the same on every runtime (ADR-0013 §2, §3): each add-on's
//! manifest is checked (API major, ids, permissions), ids that overlap are refused for both
//! add-ons, `register` runs with a panic caught, every tool and job is claimed in the
//! ownership table, and what the person allowed is read back as its grants. An add-on that
//! fails any step isn't loaded, and says why ([`NotRunning`]).
//!
//! What a runtime does around it (its tools in an executor, its jobs in a scheduler,
//! forgetting add-ons that left the build) stays the runtime's.

use dn_addons::{NotRunning, grants_for, register, store};
use dn_core::Id;
use dn_core::origin::OriginId;
use dn_plugin_api::{
    ChatScope, Grants, GrantsHandle, Permission, Plugin, PluginId, PluginManifest, Registrations,
    permission_request_sha256,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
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
    pub signed_origins: Vec<GrantedOrigin>,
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

/// A permission's scope, in the one signed form each permission has (ADR-0014 §6a, "What's
/// signed"): `{"kind":"none"}` for `memory`, `notify`, `network`, `jobs` and `tools_call`;
/// `{"kind":"chats","scope":"all"}` or `{"kind":"chats","scope":"projects","projects":[ids]}`
/// for `chats_read`; `{"kind":"knowledge","projects":[ids]}` for `knowledge_search`; and
/// `{"kind":"models","cloud":bool}` for `models`. Project ids are the records' strings,
/// sorted and without repeats. Reading one refuses any other field, a missing one and ids
/// out of order; [`parse_scope_for`] also refuses a form of another permission's kind.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ScopeWire")]
pub enum SignedScope {
    None,
    Chats(ChatScope),
    KnowledgeProjects(Vec<Id>),
    Models { cloud: bool },
}

/// A scope that isn't the signed form for its permission: the consent is `malformed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MalformedScope(pub String);

impl std::fmt::Display for MalformedScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MalformedScope {}

/// The scope `value` signs for `permission`: one of the forms [`SignedScope`] lists, of
/// that permission's kind. Anything else is [`MalformedScope`].
pub fn parse_scope_for(
    permission: Permission,
    value: &serde_json::Value,
) -> Result<SignedScope, MalformedScope> {
    let scope = SignedScope::deserialize(value)
        .map_err(|e| MalformedScope(format!("the scope of {permission:?} is malformed: {e}")))?;
    if !scope_fits(permission, &scope) {
        return Err(MalformedScope(format!(
            "{permission:?} can't have a scope of kind {}",
            ScopeWire::try_from(&scope).map_or("unknown", |w| w.kind())
        )));
    }
    Ok(scope)
}

/// Whether `scope` is the kind `permission` has. A permission this version doesn't know has
/// none.
fn scope_fits(permission: Permission, scope: &SignedScope) -> bool {
    matches!(
        (permission, scope),
        (Permission::ChatsRead, SignedScope::Chats(_))
            | (
                Permission::KnowledgeSearch,
                SignedScope::KnowledgeProjects(_)
            )
            | (Permission::Models, SignedScope::Models { .. })
            | (
                Permission::Memory
                    | Permission::Notify
                    | Permission::Network
                    | Permission::Jobs
                    | Permission::ToolsCall,
                SignedScope::None,
            )
    )
}

/// [`SignedScope`] as it's signed.
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ScopeWire {
    None {},
    Chats(ChatsWire),
    Knowledge { projects: Vec<String> },
    Models { cloud: bool },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
enum ChatsWire {
    All {},
    Projects { projects: Vec<String> },
}

impl ScopeWire {
    fn kind(&self) -> &'static str {
        match self {
            Self::None {} => "none",
            Self::Chats(_) => "chats",
            Self::Knowledge { .. } => "knowledge",
            Self::Models { .. } => "models",
        }
    }
}

/// Project ids as signed: each in its canonical form, sorted, no repeats.
fn ids_from(projects: Vec<String>) -> Result<Vec<Id>, MalformedScope> {
    if projects.windows(2).any(|w| w[0] >= w[1]) {
        return Err(MalformedScope(
            "project ids must be sorted, without repeats".into(),
        ));
    }
    projects
        .into_iter()
        .map(|s| {
            serde_json::from_value::<Id>(serde_json::Value::String(s.clone()))
                .ok()
                .filter(|id| id.to_string() == s)
                .ok_or_else(|| MalformedScope(format!("`{s}` isn't a project id")))
        })
        .collect()
}

fn ids_to(ids: &[Id]) -> Vec<String> {
    ids.iter().map(Id::to_string).collect()
}

impl TryFrom<ScopeWire> for SignedScope {
    type Error = MalformedScope;
    fn try_from(w: ScopeWire) -> Result<Self, MalformedScope> {
        Ok(match w {
            ScopeWire::None {} => Self::None,
            ScopeWire::Chats(ChatsWire::All {}) => Self::Chats(ChatScope::All),
            ScopeWire::Chats(ChatsWire::Projects { projects }) => {
                Self::Chats(ChatScope::Projects(ids_from(projects)?))
            }
            ScopeWire::Knowledge { projects } => Self::KnowledgeProjects(ids_from(projects)?),
            ScopeWire::Models { cloud } => Self::Models { cloud },
        })
    }
}

impl TryFrom<&SignedScope> for ScopeWire {
    type Error = MalformedScope;
    fn try_from(s: &SignedScope) -> Result<Self, MalformedScope> {
        Ok(match s {
            SignedScope::None => Self::None {},
            SignedScope::Chats(ChatScope::All) => Self::Chats(ChatsWire::All {}),
            SignedScope::Chats(ChatScope::Projects(ids)) => Self::Chats(ChatsWire::Projects {
                projects: ids_to(ids),
            }),
            SignedScope::Chats(other) => {
                return Err(MalformedScope(format!(
                    "the chats scope {other:?} has no signed form"
                )));
            }
            SignedScope::KnowledgeProjects(ids) => Self::Knowledge {
                projects: ids_to(ids),
            },
            SignedScope::Models { cloud } => Self::Models { cloud: *cloud },
        })
    }
}

/// Written as held: a caller that signs one keeps its project ids sorted, without repeats.
impl Serialize for SignedScope {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        ScopeWire::try_from(self)
            .map_err(serde::ser::Error::custom)?
            .serialize(s)
    }
}

/// A service whose content the add-on may read, with the hash of the request declaring it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedOrigin {
    pub origin: OriginId,
    pub request_sha256: [u8; 32],
    /// The person allowed this service's content to go to a cloud model (ADR-0022
    /// Amendment A). It counts only together with the add-on's `models` cloud choice.
    pub cloud: bool,
}

/// A service whose content a signed consent lets the add-on read, with its cloud choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedOrigin {
    pub origin: OriginId,
    pub cloud: bool,
}

/// Whether the add-on's content from `origin` may go to a cloud model: the add-on may use a
/// cloud model at all (`models_cloud`) and the person allowed this origin's content to go
/// there. An origin that isn't granted never may.
pub fn cloud_allowed(models_cloud: bool, origins: &[GrantedOrigin], origin: &OriginId) -> bool {
    models_cloud && origins.iter().any(|o| o.origin == *origin && o.cloud)
}

/// Whether `request` declares `origin` (ADR-0014 §6a, ADR-0022 Amendment A): a `tools_call`
/// naming tools of that connected service, `mcp.<server>.…` for `mcp:<server>`. A request
/// that names no tool of the service can't be the one that lets an add-on read its content.
pub fn declares(request: &dn_plugin_api::PermissionRequest, origin: &OriginId) -> bool {
    let (dn_plugin_api::PermissionRequest::ToolsCall { tools }, Some(server)) =
        (request, origin.as_str().strip_prefix("mcp:"))
    else {
        return false;
    };
    let prefix = format!("mcp.{server}.");
    tools.iter().any(|t| t.starts_with(&prefix))
}

/// The grants, origins and cloud-models choice of `signed` for the running `manifest`: a
/// permission only if it's allowed with its permission's kind of scope and the manifest makes
/// a request with the same hash (which covers the API major); an origin only while its
/// declaring request's hash is unchanged and that request's permission is itself granted.
/// Nothing when there's no consent, or it's off. `load` uses it at start, and the Node when
/// it applies a consent to a running add-on.
pub fn from_signed(
    manifest: &PluginManifest,
    signed: Option<&SignedGrants>,
) -> (Grants, Vec<GrantedOrigin>, bool) {
    let Some(signed) = signed.filter(|s| s.enabled) else {
        return (Grants::none(), Vec::new(), false);
    };
    // A request or an origin listed twice is ambiguous (the first parse refuses it; this is
    // the second check): nothing is granted.
    let twice = |hashes: Vec<[u8; 32]>| {
        let mut sorted = hashes;
        sorted.sort_unstable();
        sorted.windows(2).any(|w| w[0] == w[1])
    };
    let origin_keys: Vec<_> = signed.origins.iter().map(|o| &o.origin).collect();
    if twice(
        signed
            .permissions
            .iter()
            .map(|p| p.request_sha256)
            .collect(),
    ) || origin_keys
        .iter()
        .enumerate()
        .any(|(i, o)| origin_keys[..i].contains(o))
    {
        return (Grants::none(), Vec::new(), false);
    }
    let requests: Vec<([u8; 32], &dn_plugin_api::PermissionRequest)> = manifest
        .permissions
        .iter()
        .map(|r| (permission_request_sha256(manifest.api_major, r), r))
        .collect();
    let mut allowed = Vec::new();
    // The requests whose permission is granted: only these can declare an origin.
    let mut granted = Vec::new();
    let mut chats = ChatScope::Projects(Vec::new());
    let mut knowledge = Vec::new();
    let mut cloud = false;
    for p in signed.permissions.iter().filter(|p| p.allowed) {
        let Some((_, request)) = requests.iter().find(|(h, _)| *h == p.request_sha256) else {
            continue;
        };
        let perm = &request.permission();
        if !scope_fits(*perm, &p.scope) {
            continue;
        }
        match &p.scope {
            SignedScope::Chats(c) => chats = c.clone(),
            SignedScope::KnowledgeProjects(k) => knowledge = k.clone(),
            SignedScope::Models { cloud: c } => cloud = *c,
            SignedScope::None => {}
        }
        allowed.push(*perm);
        granted.push((p.request_sha256, *request));
    }
    let origins = signed
        .origins
        .iter()
        .filter(|o| {
            granted
                .iter()
                .any(|(h, r)| *h == o.request_sha256 && declares(r, &o.origin))
        })
        .map(|o| GrantedOrigin {
            origin: o.origin.clone(),
            cloud: o.cloud,
        })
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

    fn names(v: Vec<GrantedOrigin>) -> Vec<OriginId> {
        v.into_iter().map(|o| o.origin).collect()
    }

    #[test]
    fn cloud_needs_the_origins_choice_and_the_models_choice() {
        let gmail = OriginId::mcp("google-gmail").unwrap();
        let other = OriginId::mcp("other").unwrap();
        let yes = [GrantedOrigin {
            origin: gmail.clone(),
            cloud: true,
        }];
        let no = [GrantedOrigin {
            origin: gmail.clone(),
            cloud: false,
        }];
        assert!(cloud_allowed(true, &yes, &gmail));
        // The add-on's models choice alone isn't enough, nor is the origin's alone.
        assert!(!cloud_allowed(false, &yes, &gmail));
        assert!(!cloud_allowed(true, &no, &gmail));
        // An origin with no entry has no cloud consent.
        assert!(!cloud_allowed(true, &yes, &other));
        assert!(!cloud_allowed(true, &[], &gmail));
    }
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
        let l = load(|| Some(&c), vec![addon("diary", false)], Consent::Stored);
        assert!(l[0].loaded(), "{:?}", l[0].not_running);
    }

    #[test]
    fn overlapping_ids_a_panic_and_no_database_each_say_why() {
        let c = db();
        let l = load(
            || Some(&c),
            vec![
                addon("diary", false),
                addon("diary.extra", false),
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
            vec![addon("diary", false)],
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
        let (m, a) = remembering("diary");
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
        let given = PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.0.0")
            .with_permission(R::Memory)
            .with_permission(network(&["api.example.com"]))
            .with_permission(tools("mcp.google-gmail.*"))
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
                allow(&given, &tools("mcp.google-gmail.*")),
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
                request_sha256: req_hash(&given, &tools("mcp.google-gmail.*")),
                cloud: true,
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
        assert_eq!(
            origins,
            [GrantedOrigin {
                origin: gmail.clone(),
                cloud: true
            }]
        );
        assert!(cloud);

        // A new version with another host and other tools: only those two go, and the
        // origin their tools request declared goes with them.
        let next = PluginManifest::new(given.id.clone(), "Diary", "1.1.0")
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

    /// An origin counts only if a granted request declares it: a `tools_call` naming tools of
    /// that service. One bound to a request that names none, or to another service's, is
    /// refused (ADR-0014 §6a).
    #[test]
    fn an_origin_no_request_declares_is_refused() {
        let m = PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.0.0")
            .with_permission(tools("mcp.google-gmail.*"))
            .with_permission(dn_plugin_api::PermissionRequest::Memory);
        let (gmail, other) = (
            OriginId::mcp("google-gmail").unwrap(),
            OriginId::mcp("elsewhere").unwrap(),
        );
        let gmail_req = req_hash(&m, &tools("mcp.google-gmail.*"));
        let memory_req = req_hash(&m, &dn_plugin_api::PermissionRequest::Memory);
        let with = |origins: Vec<(OriginId, [u8; 32])>| SignedGrants {
            plugin: m.id.clone(),
            enabled: true,
            permissions: vec![
                allow(&m, &tools("mcp.google-gmail.*")),
                allow(&m, &dn_plugin_api::PermissionRequest::Memory),
            ],
            origins: origins
                .into_iter()
                .map(|(origin, request_sha256)| SignedOrigin {
                    origin,
                    request_sha256,
                    cloud: false,
                })
                .collect(),
        };
        let granted = |s: SignedGrants| names(from_signed(&m, Some(&s)).1);
        assert_eq!(
            granted(with(vec![(gmail.clone(), gmail_req)])),
            vec![gmail.clone()]
        );
        // Named by no request: another service, or a plugin origin.
        assert!(granted(with(vec![(other, gmail_req)])).is_empty());
        assert!(
            granted(with(vec![(
                OriginId::plugin("outlook").unwrap(),
                gmail_req
            )]))
            .is_empty()
        );
        // Bound to a granted request that doesn't declare it.
        assert!(granted(with(vec![(gmail, memory_req)])).is_empty());
    }

    /// A request listed twice is ambiguous: nothing is granted, so a "no" can't be followed by
    /// a "yes" for the same request.
    #[test]
    fn a_request_listed_twice_grants_nothing() {
        let m = PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.0.0")
            .with_permission(dn_plugin_api::PermissionRequest::Memory);
        let yes = allow(&m, &dn_plugin_api::PermissionRequest::Memory);
        let no = SignedPermission {
            allowed: false,
            ..yes.clone()
        };
        let both = SignedGrants {
            plugin: m.id.clone(),
            enabled: true,
            permissions: vec![no, yes.clone()],
            origins: vec![],
        };
        let (g, origins, _) = from_signed(&m, Some(&both));
        assert!(!g.allows(Permission::Memory) && origins.is_empty());
        let once = SignedGrants {
            permissions: vec![yes],
            ..both
        };
        assert!(from_signed(&m, Some(&once)).0.allows(Permission::Memory));
    }

    /// ADR-0014 §6a: an origin counts only while the permission whose request declares it is
    /// itself granted, at that request's hash.
    #[test]
    fn an_origin_is_granted_only_with_its_declaring_permission() {
        let m = PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.0.0")
            .with_permission(tools("mcp.google-gmail.*"))
            .with_permission(dn_plugin_api::PermissionRequest::Memory);
        let gmail = OriginId::mcp("google-gmail").unwrap();
        let origin = SignedOrigin {
            origin: gmail.clone(),
            request_sha256: req_hash(&m, &tools("mcp.google-gmail.*")),
            cloud: false,
        };
        let with = |permissions: Vec<SignedPermission>| SignedGrants {
            plugin: m.id.clone(),
            enabled: true,
            permissions,
            origins: vec![origin.clone()],
        };
        let memory = allow(&m, &dn_plugin_api::PermissionRequest::Memory);
        let granted = with(vec![
            allow(&m, &tools("mcp.google-gmail.*")),
            memory.clone(),
        ]);
        let refused = with(vec![
            SignedPermission {
                allowed: false,
                ..allow(&m, &tools("mcp.google-gmail.*"))
            },
            memory.clone(),
        ]);
        let undecided = with(vec![memory.clone()]);
        // Allowed with a scope of another kind: not granted, so neither is its origin.
        let odd = with(vec![
            SignedPermission {
                scope: SignedScope::Models { cloud: true },
                ..allow(&m, &tools("mcp.google-gmail.*"))
            },
            memory,
        ]);
        assert_eq!(
            names(from_signed(&m, Some(&granted)).1),
            std::slice::from_ref(&gmail)
        );
        for s in [&refused, &undecided, &odd] {
            let (g, origins, _) = from_signed(&m, Some(s));
            assert!(g.allows(Permission::Memory) && !g.allows(Permission::ToolsCall));
            assert!(origins.is_empty(), "{s:?}");
        }

        // Through `load`, the same.
        let c = db();
        let addon: Arc<dyn Plugin> = Arc::new(Addon {
            m: m.clone(),
            panics: false,
        });
        for (s, want) in [
            (granted, vec![gmail]),
            (refused, vec![]),
            (undecided, vec![]),
        ] {
            let l = load(
                || Some(&c),
                vec![Arc::clone(&addon)],
                Consent::Signed(vec![s]),
            );
            assert!(l[0].loaded(), "{:?}", l[0].not_running);
            assert_eq!(names(l[0].signed_origins.clone()), want);
        }
    }

    const P1: &str = "0190a5b0-0000-7000-8000-000000000001";
    const P2: &str = "0190a5b0-0000-7000-8000-000000000002";

    fn pid(s: &str) -> Id {
        serde_json::from_value(serde_json::json!(s)).unwrap()
    }

    /// Every signed form, read for its permission and written back to the same JSON.
    #[test]
    fn each_scope_has_one_signed_form() {
        use serde_json::json;
        let forms = [
            (
                Permission::Memory,
                json!({"kind": "none"}),
                SignedScope::None,
            ),
            (
                Permission::Notify,
                json!({"kind": "none"}),
                SignedScope::None,
            ),
            (
                Permission::Network,
                json!({"kind": "none"}),
                SignedScope::None,
            ),
            (Permission::Jobs, json!({"kind": "none"}), SignedScope::None),
            (
                Permission::ToolsCall,
                json!({"kind": "none"}),
                SignedScope::None,
            ),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "all"}),
                SignedScope::Chats(ChatScope::All),
            ),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "projects", "projects": [P1, P2]}),
                SignedScope::Chats(ChatScope::Projects(vec![pid(P1), pid(P2)])),
            ),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "projects", "projects": []}),
                SignedScope::Chats(ChatScope::Projects(vec![])),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": [P1, P2]}),
                SignedScope::KnowledgeProjects(vec![pid(P1), pid(P2)]),
            ),
            (
                Permission::Models,
                json!({"kind": "models", "cloud": true}),
                SignedScope::Models { cloud: true },
            ),
            (
                Permission::Models,
                json!({"kind": "models", "cloud": false}),
                SignedScope::Models { cloud: false },
            ),
        ];
        for (permission, json, scope) in forms {
            assert_eq!(
                parse_scope_for(permission, &json),
                Ok(scope.clone()),
                "{json}"
            );
            assert_eq!(serde_json::to_value(&scope).unwrap(), json);
        }
        // The canonical bytes, as signed.
        let chats = SignedScope::Chats(ChatScope::Projects(vec![pid(P1)]));
        assert_eq!(
            dn_plugin_api::canonical_json(&serde_json::to_value(&chats).unwrap()).unwrap(),
            format!(r#"{{"kind":"chats","projects":["{P1}"],"scope":"projects"}}"#).into_bytes()
        );
    }

    #[test]
    fn any_other_scope_is_malformed() {
        use serde_json::json;
        let refused = [
            // Another permission's kind.
            (Permission::Memory, json!({"kind": "chats", "scope": "all"})),
            (
                Permission::Network,
                json!({"kind": "models", "cloud": false}),
            ),
            (
                Permission::ToolsCall,
                json!({"kind": "knowledge", "projects": []}),
            ),
            (Permission::ChatsRead, json!({"kind": "none"})),
            (
                Permission::ChatsRead,
                json!({"kind": "knowledge", "projects": []}),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "chats", "scope": "all"}),
            ),
            (Permission::KnowledgeSearch, json!({"kind": "none"})),
            (Permission::Models, json!({"kind": "none"})),
            // A field too many.
            (Permission::Memory, json!({"kind": "none", "scope": "all"})),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "all", "projects": []}),
            ),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "projects", "projects": [], "all": true}),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": [], "scope": "all"}),
            ),
            (
                Permission::Models,
                json!({"kind": "models", "cloud": true, "local": false}),
            ),
            // A field missing, null or of another type.
            (Permission::Models, json!({"kind": "models"})),
            (Permission::Models, json!({"kind": "models", "cloud": null})),
            (
                Permission::Models,
                json!({"kind": "models", "cloud": "true"}),
            ),
            (Permission::ChatsRead, json!({"kind": "chats"})),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "projects"}),
            ),
            (Permission::KnowledgeSearch, json!({"kind": "knowledge"})),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": null}),
            ),
            // No kind, or one there isn't.
            (Permission::Memory, json!({})),
            (Permission::Memory, json!({"kind": "all"})),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "some"}),
            ),
            (Permission::Memory, json!("none")),
            (Permission::Memory, json!(null)),
            // Project ids out of order, repeated, or not in the records' form.
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": [P2, P1]}),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": [P1, P1]}),
            ),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "projects", "projects": [P2, P1]}),
            ),
            (
                Permission::ChatsRead,
                json!({"kind": "chats", "scope": "projects", "projects": [P1, P1]}),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": [P1.to_uppercase()]}),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": [P1.replace('-', "")]}),
            ),
            (
                Permission::KnowledgeSearch,
                json!({"kind": "knowledge", "projects": ["work"]}),
            ),
        ];
        for (permission, json) in refused {
            assert!(
                parse_scope_for(permission, &json).is_err(),
                "{permission:?} {json} was read"
            );
        }
    }

    #[test]
    fn load_grants_from_the_signed_consent_of_each_add_on_only() {
        let c = db();
        let (m, a) = remembering("diary");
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
            vec![Arc::new(Broken), addon("diary", false)],
            Consent::Stored,
        );
        assert_eq!(l.len(), 1);
        assert!(l[0].loaded());
    }
}
