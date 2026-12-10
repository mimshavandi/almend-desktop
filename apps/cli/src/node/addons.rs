//! A Node's side of the add-on boundary: the `HostBackend` an add-on's `Host` reaches on a
//! Node, and the `JobHost` that runs a registered job (ADR-0013 §2).
//!
//! `dn_plugin_api::Host` has already checked the handle, the access and the permission
//! before any method here runs. What a Node offers is what it can do on its own, with
//! nobody at a window: the add-on's jobs, settings, secrets and usage. Everything else is
//! refused with a message naming the service ([`not_offered`]), never an empty result.

use dn_addons::load::Loaded;
use dn_addons::runtime::{self as rt, AddonRuntime, Db};
use dn_addons::{guarded, not_offered, store};
use dn_core::origin::Origins;
use dn_jobs::JobKey;
use dn_jobs::budget;
use dn_jobs::scheduler::{Clock, Event, JobHost, ScheduledJob};
use dn_plugin_api::{
    BoxFuture, Caller, ChatMessage, ChatScope, ConversationSummary, ErrorKind, GrantsHandle, Host,
    HostBackend, HttpRequest, HttpResponse, Id, JobContext, JobUsage, KnowledgeHit, MemoryItem,
    ModelPrompt, ModelSlot, NewMemory, Permission, PluginError, PluginManifest, Row, SqlValue,
    ToolResult,
};
use dn_secrets::SecretStore;
use dn_store::Connection;
use std::sync::{Arc, Mutex};

/// The `HostBackend` of a Node. One serves every run: a Node keeps nothing per run.
pub struct NodeBackend {
    db: Arc<Mutex<Connection>>,
    secrets: Arc<dyn SecretStore>,
    clock: Arc<dyn Clock>,
}

impl NodeBackend {
    pub fn new(
        db: Arc<Mutex<Connection>>,
        secrets: Arc<dyn SecretStore>,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        Arc::new(Self { db, secrets, clock })
    }
}

impl AddonRuntime for NodeBackend {
    fn db(&self) -> Result<Db<'_>, PluginError> {
        Ok(Box::new(self.db.lock().unwrap_or_else(|p| p.into_inner())))
    }

    fn secrets(&self) -> Result<Arc<dyn SecretStore>, PluginError> {
        Ok(Arc::clone(&self.secrets))
    }

    fn refuse_if_tainted(
        &self,
        caller: &Caller,
        taint: &Origins,
        what: &str,
    ) -> Result<(), PluginError> {
        // Nothing on a Node hands an add-on a connected service's content (Connect on the
        // Node is #479), so no run is tainted. If one ever is, it writes nothing here.
        if taint.is_empty() {
            return Ok(());
        }
        Err(PluginError::new(
            ErrorKind::NotAllowed,
            format!(
                "{} can't keep {what} from this run: it holds content of a service whose \
                 rules don't allow keeping it",
                caller.plugin_name
            ),
        ))
    }
}

fn unoffered<T: Send + 'static>(
    caller: &Caller,
    what: &str,
) -> BoxFuture<'static, Result<T, PluginError>> {
    let e = not_offered(caller, what);
    Box::pin(std::future::ready(Err(e)))
}

fn ready<T: Send + 'static>(
    r: Result<T, PluginError>,
) -> BoxFuture<'static, Result<T, PluginError>> {
    Box::pin(std::future::ready(r))
}

/// Why a Node refuses an add-on's tool call.
///
/// TEMPORARY CHOICE (#701): a Node has no connected accounts until Connect on the Node
/// (#479), so there is nothing a tool could safely call. Remove this when #479 lands and the
/// Node offers tools through its executor.
fn tools_refused(caller: &Caller) -> PluginError {
    PluginError::unavailable(format!(
        "{} can't use tools on a Node yet: connecting your accounts to a Node isn't available \
         (#479)",
        caller.plugin_name
    ))
}

impl HostBackend for NodeBackend {
    fn list_conversations<'a>(
        &'a self,
        caller: &'a Caller,
        _scope: &'a ChatScope,
    ) -> BoxFuture<'a, Result<Vec<ConversationSummary>, PluginError>> {
        unoffered(caller, "your chats")
    }

    fn read_messages<'a>(
        &'a self,
        caller: &'a Caller,
        _scope: &'a ChatScope,
        _conversation: Id,
    ) -> BoxFuture<'a, Result<Vec<ChatMessage>, PluginError>> {
        unoffered(caller, "your chats")
    }

    fn memory_list<'a>(
        &'a self,
        caller: &'a Caller,
    ) -> BoxFuture<'a, Result<Vec<MemoryItem>, PluginError>> {
        unoffered(caller, "memory")
    }

    fn memory_add<'a>(
        &'a self,
        caller: &'a Caller,
        _chats: Option<&'a ChatScope>,
        _item: NewMemory,
    ) -> BoxFuture<'a, Result<Id, PluginError>> {
        unoffered(caller, "memory")
    }

    fn memory_update<'a>(
        &'a self,
        caller: &'a Caller,
        _id: Id,
        _text: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "memory")
    }

    fn memory_delete<'a>(
        &'a self,
        caller: &'a Caller,
        _id: Id,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "memory")
    }

    fn memory_clear<'a>(&'a self, caller: &'a Caller) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "memory")
    }

    fn knowledge_search<'a>(
        &'a self,
        caller: &'a Caller,
        _projects: &'a [Id],
        _query: String,
        _limit: u32,
    ) -> BoxFuture<'a, Result<Vec<KnowledgeHit>, PluginError>> {
        unoffered(caller, "project search")
    }

    fn run_model<'a>(
        &'a self,
        caller: &'a Caller,
        _slot: ModelSlot,
        _prompt: ModelPrompt,
    ) -> BoxFuture<'a, Result<String, PluginError>> {
        unoffered(caller, "your models")
    }

    fn job_usage<'a>(
        &'a self,
        caller: &'a Caller,
        days: u32,
    ) -> BoxFuture<'a, Result<Vec<JobUsage>, PluginError>> {
        // The add-on is the caller's, never an argument: it only sees its own usage.
        let r = self.db().and_then(|db| {
            let today = budget::local_day(self.clock.now(), &*self.clock);
            let from = today - i64::from(days.max(1)) + 1;
            budget::usage_for_plugin(&db, &caller.plugin_id, from, today, &*self.clock)
                .map_err(|e| PluginError::failed(format!("the local database failed: {e}")))
        });
        ready(r.map(|usage| {
            usage
                .into_iter()
                .map(|u| JobUsage::new(u.job_id, u.day, u.tokens, u.runs))
                .collect()
        }))
    }

    fn call_tool<'a>(
        &'a self,
        caller: &'a Caller,
        _capability_id: String,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<ToolResult, PluginError>> {
        ready(Err(tools_refused(caller)))
    }

    fn notify<'a>(
        &'a self,
        caller: &'a Caller,
        _title: String,
        _body: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "notifications")
    }

    fn setting_get<'a>(
        &'a self,
        caller: &'a Caller,
        key: String,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, PluginError>> {
        ready(rt::setting_get(self, caller, &key))
    }

    fn setting_set<'a>(
        &'a self,
        caller: &'a Caller,
        key: String,
        value: serde_json::Value,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        // A Node's runs are never tainted (see `refuse_if_tainted`).
        ready(rt::setting_set(
            self,
            caller,
            &Origins::default(),
            &key,
            &value,
        ))
    }

    fn setting_remove<'a>(
        &'a self,
        caller: &'a Caller,
        key: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(rt::setting_remove(self, caller, &key))
    }

    fn secret_get<'a>(
        &'a self,
        caller: &'a Caller,
        name: String,
    ) -> BoxFuture<'a, Result<Option<String>, PluginError>> {
        ready(rt::secret_get(self, caller, &name))
    }

    fn secret_set<'a>(
        &'a self,
        caller: &'a Caller,
        name: String,
        value: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(rt::secret_set(
            self,
            caller,
            &Origins::default(),
            &name,
            value,
        ))
    }

    fn secret_delete<'a>(
        &'a self,
        caller: &'a Caller,
        name: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(rt::secret_delete(self, caller, &name))
    }

    fn http<'a>(
        &'a self,
        caller: &'a Caller,
        _request: HttpRequest,
    ) -> BoxFuture<'a, Result<HttpResponse, PluginError>> {
        unoffered(caller, "the network")
    }

    fn hold_http<'a>(
        &'a self,
        caller: &'a Caller,
        _request: HttpRequest,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "the network")
    }

    fn file_read<'a>(
        &'a self,
        caller: &'a Caller,
        _path: String,
    ) -> BoxFuture<'a, Result<Vec<u8>, PluginError>> {
        unoffered(caller, "files")
    }

    fn file_write<'a>(
        &'a self,
        caller: &'a Caller,
        _path: String,
        _bytes: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "files")
    }

    fn file_list<'a>(
        &'a self,
        caller: &'a Caller,
        _folder: String,
    ) -> BoxFuture<'a, Result<Vec<String>, PluginError>> {
        unoffered(caller, "files")
    }

    fn file_delete<'a>(
        &'a self,
        caller: &'a Caller,
        _path: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        unoffered(caller, "files")
    }

    fn db_execute<'a>(
        &'a self,
        caller: &'a Caller,
        _sql: String,
        _params: Vec<SqlValue>,
    ) -> BoxFuture<'a, Result<u64, PluginError>> {
        unoffered(caller, "its own database")
    }

    fn db_query<'a>(
        &'a self,
        caller: &'a Caller,
        _sql: String,
        _params: Vec<SqlValue>,
    ) -> BoxFuture<'a, Result<Vec<Row>, PluginError>> {
        unoffered(caller, "its own database")
    }
}

/// One loaded add-on's jobs, as the Node runs them.
struct AddonJobs {
    manifest: PluginManifest,
    grants: GrantsHandle,
    jobs: Vec<dn_plugin_api::RegisteredJob>,
}

/// dn-jobs' host on a Node: runs a job by building the add-on's `Host` and calling its
/// handler, with a panic caught.
pub struct NodeJobHost {
    backend: Arc<NodeBackend>,
    addons: Vec<AddonJobs>,
}

impl NodeJobHost {
    /// The host for the loaded add-ons' jobs, and the jobs that may be scheduled now: of
    /// add-ons that loaded, are turned on and were allowed `jobs`.
    pub fn new(backend: Arc<NodeBackend>, loaded: &[Loaded]) -> (Arc<Self>, Vec<ScheduledJob>) {
        let mut scheduled = Vec::new();
        let mut addons = Vec::new();
        let db = backend.db.lock().unwrap_or_else(|p| p.into_inner());
        for l in loaded.iter().filter(|l| l.loaded()) {
            let Some(regs) = &l.registrations else {
                continue;
            };
            let may = store::state(&db, &l.manifest.id)
                .is_ok_and(|s| s.enabled && s.allowed.contains(&Permission::Jobs));
            if !may {
                continue;
            }
            for j in &regs.jobs {
                scheduled.push(ScheduledJob {
                    key: JobKey::new(l.manifest.id.clone(), j.decl.id.clone()),
                    decl: j.decl.clone(),
                });
            }
            addons.push(AddonJobs {
                manifest: l.manifest.clone(),
                grants: l.grants.clone(),
                jobs: regs.jobs.clone(),
            });
        }
        drop(db);
        (Arc::new(Self { backend, addons }), scheduled)
    }
}

impl JobHost for NodeJobHost {
    fn run_job<'a>(
        &'a self,
        job: &'a JobKey,
        ctx: &'a JobContext,
    ) -> BoxFuture<'a, Result<dn_plugin_api::JobOutcome, PluginError>> {
        Box::pin(async move {
            let found = self
                .addons
                .iter()
                .find(|a| a.manifest.id == job.plugin)
                .and_then(|a| a.jobs.iter().find(|j| j.decl.id == job.job).map(|j| (a, j)));
            let Some((addon, registered)) = found else {
                return Err(PluginError::unavailable("The add-on isn't running"));
            };
            let host = Host::new(
                Arc::clone(&self.backend) as Arc<dyn HostBackend>,
                addon.grants.clone(),
                Caller::for_job_at(&addon.manifest, &job.job, ctx.run, registered.decl.tier),
            );
            match guarded(registered.handler.run(&host, ctx)).await {
                Some(r) => r,
                None => Err(PluginError::failed(format!(
                    "{} stopped after an error",
                    addon.manifest.name
                ))),
            }
        })
    }

    fn changed(&self, event: Event) {
        eprintln!("dn node: job {event:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_addons::load::{Consent, load};
    use dn_plugin_api::{
        CancelToken, JobDecl, JobHandler, JobOutcome, PermissionRequest, Plugin, PluginId,
        Registrar, Schedule,
    };
    use dn_secrets::{MemoryStore, SecretId};
    use dn_store::MigrationSet;

    struct Utc;
    impl dn_plugin_api::LocalTime for Utc {
        fn to_local(&self, utc: i64) -> i64 {
            utc
        }
        fn to_utc(&self, local: i64) -> i64 {
            local
        }
    }
    impl Clock for Utc {
        fn now(&self) -> i64 {
            1_800_000_000
        }
        fn time_zone(&self) -> Option<String> {
            Some("UTC".into())
        }
    }

    /// Remembers in a setting that it ran.
    struct Job;
    impl JobHandler for Job {
        fn run<'a>(
            &'a self,
            host: &'a Host,
            _: &'a JobContext,
        ) -> BoxFuture<'a, Result<JobOutcome, PluginError>> {
            Box::pin(async move {
                host.settings().set("ran", serde_json::json!(true)).await?;
                Ok(JobOutcome::Done)
            })
        }
    }

    struct Brief(PluginManifest);
    impl Plugin for Brief {
        fn manifest(&self) -> &PluginManifest {
            &self.0
        }
        fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
            r.job(
                JobDecl::new("daily", "Daily", Schedule::Every { secs: 3600 }, 3600, 60),
                Arc::new(Job),
            )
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

    fn manifest() -> PluginManifest {
        PluginManifest::new(PluginId::new("brief").unwrap(), "Brief", "1.0.0")
            .with_permission(PermissionRequest::Jobs)
    }

    fn setup() -> (Arc<NodeBackend>, Vec<Loaded>) {
        let conn = dn_store::open_in_memory(&[
            MigrationSet::new("jobs", dn_jobs::migrations()),
            MigrationSet::new("app_addons", dn_addons::store::migrations()),
        ])
        .unwrap();
        let loaded = load(
            || Some(&conn),
            vec![Arc::new(Brief(manifest())) as Arc<dyn Plugin>],
            Consent::NotYet,
        );
        assert!(loaded[0].loaded());
        let backend = NodeBackend::new(
            Arc::new(Mutex::new(conn)),
            Arc::new(MemoryStore::default()),
            Arc::new(Utc),
        );
        (backend, loaded)
    }

    fn caller() -> Caller {
        Caller::for_job_at(&manifest(), "daily", Id::new(), None)
    }

    #[tokio::test]
    async fn settings_and_secrets_are_the_add_ons_own() {
        let (b, _) = setup();
        let c = caller();
        b.setting_set(&c, "k".into(), serde_json::json!(1))
            .await
            .unwrap();
        assert_eq!(
            b.setting_get(&c, "k".into()).await.unwrap(),
            Some(serde_json::json!(1))
        );
        b.secret_set(&c, "token".into(), "s3".into()).await.unwrap();
        assert_eq!(
            b.secret_get(&c, "token".into()).await.unwrap().as_deref(),
            Some("s3")
        );
        // Kept under the add-on's own id in the Node's secret store.
        assert!(
            b.secrets
                .get(&SecretId::addon("brief", "token"))
                .unwrap()
                .is_some()
        );
        b.secret_delete(&c, "token".into()).await.unwrap();
        assert_eq!(b.secret_get(&c, "token".into()).await.unwrap(), None);
    }

    /// The Node offers no tools until Connect on the Node (#479, #701), and says why; the
    /// services it doesn't offer say which.
    #[tokio::test]
    async fn what_a_node_doesn_t_offer_is_refused_with_the_reason() {
        let (b, _) = setup();
        let c = caller();
        let e = b
            .call_tool(&c, "mcp.mail.list".into(), serde_json::json!({}))
            .await
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unavailable);
        assert!(e.message.contains("#479"), "{}", e.message);
        let e = b.memory_list(&c).await.unwrap_err();
        assert!(e.message.contains("memory"), "{}", e.message);
        let e = b
            .http(&c, HttpRequest::get("https://example.com/"))
            .await
            .unwrap_err();
        assert!(e.message.contains("the network"), "{}", e.message);
    }

    #[test]
    fn a_job_is_scheduled_only_once_it_is_allowed() {
        let (b, loaded) = setup();
        let (_, jobs) = NodeJobHost::new(Arc::clone(&b), &loaded);
        assert!(jobs.is_empty(), "nothing is allowed on a Node yet");
        {
            let db = b.db.lock().unwrap();
            store::set_enabled(&db, &loaded[0].manifest.id, true).unwrap();
            store::save_consent(
                &db,
                &loaded[0].manifest,
                &[Permission::Jobs],
                &dn_plugin_api::Consent::new([Permission::Jobs]),
            )
            .unwrap();
        }
        let (_, jobs) = NodeJobHost::new(b, &loaded);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].key.job, "daily");
    }

    #[tokio::test]
    async fn a_scheduled_job_runs_with_the_add_ons_host() {
        let (b, mut loaded) = setup();
        {
            let db = b.db.lock().unwrap();
            store::set_enabled(&db, &loaded[0].manifest.id, true).unwrap();
            store::save_consent(
                &db,
                &loaded[0].manifest,
                &[Permission::Jobs],
                &dn_plugin_api::Consent::new([Permission::Jobs]),
            )
            .unwrap();
            // What the person allowed becomes the add-on's grants, as the app does at load.
            let st = store::state(&db, &loaded[0].manifest.id).unwrap();
            loaded[0].grants = GrantsHandle::new(dn_addons::grants_for(&loaded[0].manifest, &st));
        }
        let (host, jobs) = NodeJobHost::new(Arc::clone(&b), &loaded);
        let ctx = JobContext::new(
            "daily",
            Id::new(),
            1,
            None,
            false,
            1,
            100,
            CancelToken::new(),
        );
        let out = host.run_job(&jobs[0].key, &ctx).await.unwrap();
        assert!(matches!(out, JobOutcome::Done));
        let c = caller();
        assert_eq!(
            b.setting_get(&c, "ran".into()).await.unwrap(),
            Some(serde_json::json!(true))
        );
    }
}
