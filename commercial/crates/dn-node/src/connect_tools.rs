// SPDX-License-Identifier: Elastic-2.0
//! The tools of the Connect servers a Node holds (design note "Connect on the Node",
//! sections 3 and 5): an executor over the stored servers, and the run of a held call a
//! desktop allowed.
//!
//! A server is only ever built from its stored signed message, checked again each time
//! (`dn_connect::server::reverify`: the pinned catalogue key, the signer still a member),
//! never from the columns copied beside it. A job's call is held for a desktop's signed
//! answer (`held_messages`); an allowed call runs once through the executor with that
//! answer as its approval. Nothing runs without one.

use super::lock;
use dn_connect::server::{self, Verified};
use dn_connect::store;
use dn_core::Id;
use dn_secrets::SecretStore;
use dn_store::Connection;
use dn_sync::identity::DeviceId;
use dn_sync_engine::signed::Ctx;
use dn_tools::{ApprovalGate, CallContext, Executor, JobCall, McpClient, OAuthManager, PluginCall};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub(super) struct ConnectTools {
    exec: Arc<Executor>,
    db: Arc<Mutex<Connection>>,
    secrets: Arc<dyn SecretStore>,
    node: DeviceId,
    /// The revision (the message's nonce) each server in the executor was built from.
    built: Mutex<HashMap<String, [u8; 16]>>,
    /// Set when the stored servers may have changed since the executor was built.
    stale: AtomicBool,
    one_sync: tokio::sync::Mutex<()>,
    /// Each job's declared tier, by (add-on, job); set once the add-ons are loaded.
    job_tiers:
        std::sync::OnceLock<HashMap<(String, String), Option<dn_core::capability::RiskTier>>>,
    /// The add-ons and their live consent, whose `mcp:<server>` grants decide who may use a
    /// server's tools.
    addons: std::sync::OnceLock<super::AddonGrants>,
}

impl ConnectTools {
    /// `ledger` is the executor's own connection to the Node's database.
    pub(super) fn new(
        db: Arc<Mutex<Connection>>,
        ledger: Connection,
        secrets: Arc<dyn SecretStore>,
        node: DeviceId,
    ) -> Arc<Self> {
        // The gate's requests go nowhere: a Node asks nobody at the time of a call. A job's
        // call is held and answered by a desktop, and runs with that answer's approval.
        let (gate, _requests) = ApprovalGate::new(1);
        let exec = Arc::new(Executor::new(Arc::new(gate), Arc::new(Mutex::new(ledger))));
        // The key that hashes a write's arguments for the ledger lives in the Node's keystore.
        exec.set_activity_key_store(Arc::new(dn_tools::DnSecrets(secrets.clone())));
        Arc::new(Self {
            exec,
            db,
            secrets,
            node,
            built: Mutex::default(),
            stale: AtomicBool::new(true),
            one_sync: tokio::sync::Mutex::new(()),
            job_tiers: std::sync::OnceLock::new(),
            addons: std::sync::OnceLock::new(),
        })
    }

    /// Starts recording the calls this Node's executor makes in the activity table, on a
    /// connection of its own to the Node's database (the writer, redaction and delete rules
    /// are the desktop's), and drops what is past its 90 days. Without it every call is
    /// counted as not recorded.
    pub(super) fn record_activity(&self, conn: Connection) -> Result<(), String> {
        self.exec
            .set_activity_connection(conn)
            .map_err(|e| e.developer_message)?;
        self.exec
            .sweep_activity()
            .map_err(|e| e.developer_message)?;
        Ok(())
    }

    /// Drops activity rows past their 90 days.
    pub(super) fn sweep_activity(&self) -> Result<(), String> {
        self.exec
            .sweep_activity()
            .map(drop)
            .map_err(|e| e.developer_message)
    }

    /// The jobs' declared tiers, read again at run time (a held call may only run at or
    /// under its job's tier as it is now).
    pub(super) fn set_job_tiers(
        &self,
        tiers: HashMap<(String, String), Option<dn_core::capability::RiskTier>>,
    ) {
        let _ = self.job_tiers.set(tiers);
    }

    pub(super) fn set_addons(&self, addons: super::AddonGrants) {
        let _ = self.addons.set(addons);
    }

    /// Whether the person allowed `plugin` to use `server`'s tools: its signed consent, as
    /// it stands now, holds the origin `mcp:<server>` (ADR-0022 Amendment A). Without it, no
    /// call to that server is held or run for the add-on. An unknown add-on, or one whose
    /// consent was taken away, may not.
    pub(super) fn may_use(&self, plugin: &dn_plugin_api::PluginId, server: &str) -> bool {
        let Some(addons) = self.addons.get() else {
            return false;
        };
        addons
            .iter()
            .find(|a| a.manifest.id == *plugin)
            .is_some_and(|a| a.grants_origin(server))
    }

    pub(super) fn executor(&self) -> &Executor {
        &self.exec
    }

    /// The stored servers changed (added, replaced, removed, signed in): look again before
    /// the next call.
    pub(super) fn changed(&self) {
        self.stale.store(true, Ordering::SeqCst);
    }

    fn tokens(&self) -> Arc<dyn dn_tools::SecretStore> {
        Arc::new(dn_tools::DnSecrets(self.secrets.clone()))
    }

    /// Brings the executor in line with the stored servers when they may have changed. A
    /// server that can't be checked or reached is left out (and said in the log); the next
    /// call tries again.
    ///
    /// Always looks again at the stored messages (a member who left, a replaced server), and
    /// returns with the lock held: while it is, no sync can change the executor, so a call
    /// never sees old or half-set overrides.
    pub(super) async fn sync(&self) -> tokio::sync::MutexGuard<'_, ()> {
        let one = self.one_sync.lock().await;
        self.stale.store(false, Ordering::SeqCst);
        let verified = self.verified();
        let wanted: HashMap<String, [u8; 16]> = verified
            .iter()
            .map(|v| (v.entry.id.clone(), v.envelope.nonce))
            .collect();
        let have: Vec<String> = lock_map(&self.built).keys().cloned().collect();
        for id in have {
            if wanted.get(&id) != lock_map(&self.built).get(&id) {
                self.exec.remove_server(&id).await;
                lock_map(&self.built).remove(&id);
            }
        }
        let mut again = false;
        for v in &verified {
            if lock_map(&self.built).get(&v.entry.id) == Some(&v.envelope.nonce) {
                continue;
            }
            if let Err(e) = self.add(v).await {
                eprintln!(
                    "dn node: the Connect server {} has no tools now: {e}",
                    v.entry.id
                );
                again = true;
            }
        }
        let caps = self.exec.capabilities();
        let mut overrides = HashMap::new();
        for v in &verified {
            overrides.extend(dn_connect::tool_overrides(v, &caps));
        }
        self.exec.set_overrides(overrides);
        if again {
            self.stale.store(true, Ordering::SeqCst);
        }
        one
    }

    /// The revision of a server as built now.
    pub(super) fn revision_of(&self, server: &str) -> Option<[u8; 16]> {
        lock_map(&self.built).get(server).copied()
    }

    async fn add(&self, v: &Verified) -> Result<(), String> {
        let cfg = dn_connect::mcp_config(&v.entry);
        let tokens = self.tokens();
        let client = McpClient::new(cfg, tokens.clone())
            .map_err(|e| e.to_string())?
            .with_auth(Arc::new(OAuthManager::new(tokens).named("Almend Node")));
        self.exec
            .add_server(client)
            .await
            .map_err(|e| e.to_string())
            .inspect_err(|_| {
                // Left in the executor it would keep refusing; out, it is tried again.
            })?;
        lock_map(&self.built).insert(v.entry.id.clone(), v.envelope.nonce);
        Ok(())
    }

    /// Every stored server that checks out again, from its signed message.
    fn verified(&self) -> Vec<Verified> {
        let key = match dn_connect::pinned_catalogue_key() {
            Ok(Some(k)) => k,
            _ => return Vec::new(),
        };
        let conn = lock(&self.db);
        let rows = match store::list(&conn) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("dn node: reading the Connect servers failed: {e}");
                return Vec::new();
            }
        };
        let ctx = Ctx {
            node: self.node,
            devices: &conn,
            now_ms: dn_store::now_ms(),
        };
        rows.into_iter()
            .filter_map(
                |row| match server::reverify(&row.message, &row.signature, &ctx, &key) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        eprintln!(
                            "dn node: the Connect server {} no longer checks out ({e}); it \
                             has no tools",
                            row.server
                        );
                        None
                    }
                },
            )
            .collect()
    }

    /// Runs a held call a desktop allowed, once, and records how it went. Never panics and
    /// never runs a call twice: `take_approved` hands out one proof per answer.
    pub(super) async fn run_held(self: Arc<Self>, id: Id) {
        let result = self.run_approved(id).await;
        if let Err(e) = &result {
            eprintln!("dn node: the held call {id} wasn't run: {e}");
        }
        if let Err(e) = dn_jobs::held::finish(&lock(&self.db), id, result) {
            eprintln!("dn node: couldn't record how the held call {id} went: {e}");
        }
    }

    async fn run_approved(&self, id: Id) -> Result<(), String> {
        let approved = dn_jobs::held::take_approved(&lock(&self.db), id, super::now_secs())
            .map_err(|e| e.to_string())?;
        let call: &dn_jobs::held::HeldApproval = &approved;
        let plugin = call.job.plugin.clone();
        // What was turned off since the call was held takes effect now.
        {
            let conn = lock(&self.db);
            let st = dn_addons::store::state(&conn, &plugin).map_err(|e| e.to_string())?;
            if !st.enabled {
                return Err(format!("{plugin} is off, so the call wasn't run"));
            }
            let own = call
                .tool
                .strip_prefix(&format!("plugin.{plugin}."))
                .is_some_and(|n| !n.contains('.'));
            if !own && !st.allowed.contains(&dn_plugin_api::Permission::ToolsCall) {
                return Err(format!(
                    "{plugin} can't use other tools any more, so the call wasn't run"
                ));
            }
        }
        // The server's own message is checked again, now.
        let _synced = self.sync().await;
        // The call was allowed against one revision of one server: a replaced server, or a
        // call never bound to one, doesn't run.
        let server = self
            .exec
            .resolve(&call.tool)
            .map(|c| c.server_id)
            .ok_or_else(|| format!("there is no tool `{}` now", call.tool))?;
        if !self.may_use(&call.job.plugin, &server) {
            return Err(format!(
                "{plugin} isn't allowed to use {server} on this Node (any more), so the call \
                 wasn't run"
            ));
        }
        let bound = store::held_revision(&lock(&self.db), &call.id.to_string())
            .map_err(|e| e.to_string())?;
        match bound {
            Some((s, r))
                if s == server
                    && Some(r.as_slice())
                        == self.revision_of(&server).as_ref().map(|r| r.as_slice()) => {}
            _ => {
                return Err(format!(
                    "{server} was replaced or removed since the call was held, so it wasn't run"
                ));
            }
        }
        let tier = self
            .exec
            .call_tier(&call.tool)
            .ok_or_else(|| format!("there is no tool `{}` now", call.tool))?;
        // The job's own tier as it is now (ADR-0013 §9.1); declared without one: today's
        // access. A tool raised since the call was held, or a job lowered, doesn't run.
        let ceiling = self
            .job_tiers
            .get()
            .and_then(|t| t.get(&(plugin.to_string(), call.job.job.clone())))
            .ok_or_else(|| "the job is gone, so the call wasn't run".to_owned())?
            .unwrap_or(dn_core::capability::RiskTier::Sensitive);
        if tier > ceiling {
            return Err(format!(
                "{plugin}'s job may no longer use this tool: it changes more than the job \
                 may, so the call wasn't run"
            ));
        }
        // The device that answered, by the name it has now (the device list's), for the
        // activity row: "A held answer from ‹device›".
        let via = call
            .answered_by
            .as_deref()
            .and_then(dn_sync::identity::DeviceId::from_hex)
            .and_then(|id| {
                dn_sync::devices::DeviceList::get(&lock(&self.db), id)
                    .ok()
                    .flatten()
            })
            .map(|d| d.name)
            .unwrap_or_else(|| "a paired device".to_owned());
        let run = call.run;
        let (call, tc, token) = self
            .exec
            .approval_for_held(approved)
            .map_err(|e| e.to_string())?;
        let ctx = CallContext::for_plugin(
            call.run,
            PluginCall {
                plugin_id: call.job.plugin.to_string(),
                name: call.job.plugin.to_string(),
                max_tier: ceiling,
                job: Some(JobCall {
                    id: call.job.job.clone(),
                    name: call.job.job.clone(),
                    auto_tools: vec![call.tool.clone()],
                }),
            },
            Vec::new(),
        )
        .with_approval(token)
        .with_origins(call.origins.clone())
        .with_via_device(via);
        let result = self
            .exec
            .execute(&ctx, &tc)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string());
        self.exec.revoke_held_approval(run, call.id);
        result
    }
}

fn lock_map<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}
