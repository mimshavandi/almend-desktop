// SPDX-License-Identifier: Elastic-2.0
//! The Almend Node: the engine that holds the device group, syncs and runs background jobs
//! (ADR-0014). The `dn` binary runs it headless as a service on the user's own machine
//! (`dn node`, the command line is in `dn`); the desktop app runs the same engine as a role
//! (ADR-0025).
//!
//! - `dn node init` writes `node.json` in the data folder: the secret store, the address to
//!   listen on, the Node's name and its UTC offset.
//! - `dn node run` starts the Node:
//!   1. It refuses to start with secrets in environment variables (§7).
//!   2. It opens exactly the configured secret store. A passphrase store waits for
//!      `dn node unlock` (#255).
//!   3. It loads or creates the Node's device keys and lists itself as the group's Node.
//!   4. It opens `node.db`, with the sync and jobs tables, and loads the key its synced
//!      records are sealed with, from the secret store (made on the first start, #335).
//!   5. It runs the job scheduler (dn-jobs) and accepts paired devices over the paired
//!      channel (dn-sync).
//!
//! Pairing from the Node (`dn node pair`, #254) comes next. Until then, only devices
//! already in the list are accepted.

mod activity_messages;
mod addon_messages;
pub mod addons;
mod app_pairing;
pub mod config;
mod connect_messages;
mod connect_signin;
mod connect_tools;
pub mod consent;
pub mod device_limits;
mod held_messages;
// The control channel is a Unix socket; Windows has none yet (#261).
#[cfg(unix)]
pub mod control;
#[cfg(unix)]
pub mod delete;
pub mod embedded;
pub mod licence;
pub mod licence_service;
pub mod role;
pub mod zone;

use config::{NodeConfig, Reach, SecretsConfig, secret_env_vars};
use dn_jobs::scheduler::{Clock, Scheduler};
use dn_plugin_api::Plugin;
use dn_secrets::SecretStore;
use dn_secrets::server::{self, ServerStore, StoreReport};
use dn_store::{Connection, MigrationSet};
use dn_sync::SyncError;
use dn_sync::devices::{DeviceKind, DeviceList};
use dn_sync::identity::DeviceKeys;
use dn_sync::transport::{self, Message, NodeStatus};
use dn_sync_engine::at_rest::{NodeRecords, RecordsKeys};
use dn_sync_engine::group::NodeGroup;
use dn_sync_engine::node_wire;
use dn_sync_engine::session::NodeSync;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};

/// A device that hasn't finished the TLS handshake and the version exchange by then is
/// dropped. No person waits on this step.
const HANDSHAKE_SECS: u64 = 10;
/// A paired device that sends nothing for this long is disconnected; it reconnects.
const IDLE_SECS: u64 = 15 * 60;
/// An unpaired device must send its pairing request within this time after the handshake.
/// No person waits on this step (the check numbers come after it).
#[cfg(unix)]
const JOIN_SECS: u64 = 30;
/// After the person has said yes, adding the device and telling it must end within this time.
#[cfg(unix)]
const ADD_SECS: u64 = 30;
/// Connections handled at once; more wait for a slot.
const MAX_CONNECTIONS: usize = 64;

/// The address devices should use, from `--address` or a specific listen address.
#[cfg(unix)]
pub fn pair_address(config: &NodeConfig, address: Option<String>) -> Result<String, String> {
    match address {
        Some(a) => Ok(a),
        None if !config.listen.ip().is_unspecified() => Ok(config.listen.to_string()),
        None => Err(format!(
            "the Node listens on all addresses ({}); say which one devices use, e.g. \
             --address 192.168.1.20:{} or --address node.example.net:{}",
            config.listen,
            config.listen.port(),
            config.listen.port()
        )),
    }
}

/// `dn node licence refresh`: asks the running Node to fetch its licence's renewal now, or
/// fetches it straight into the secret store when no Node runs.
pub async fn licence_refresh_command(data_dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    if data_dir.join(control::SOCKET_FILE).exists() {
        return match control::client_request(data_dir, &control::Request::RefreshLicence).await? {
            control::Reply::RefreshAsked => {
                eprintln!(
                    "Asked the Node to refresh its licence. Its log and `dn node status` show the result."
                );
                Ok(())
            }
            _ => Err("the Node answered something else".into()),
        };
    }
    config::check_private_dir(data_dir)?;
    let config = NodeConfig::load(data_dir)?;
    let store = server::open(&config.secrets.choice(), data_dir, &|k| std::env::var_os(k))
        .map_err(|e| format!("couldn't open the secret store: {e}"))?;
    let token = store
        .get(&licence::refresh_id())
        .map_err(|e| format!("the secret store couldn't be read ({e})"))?
        .ok_or("This Node's licence has no refresh token, so there is nothing to refresh. Add a new licence with `dn node licence add`.")?;
    let service = licence_service::LicenceService::from_env(&|k| std::env::var_os(k))?;
    let answer = service
        .refresh(token.expose())
        .await
        .map_err(|e| e.to_string())?;
    let recorded = licence::newest_recorded_in(&data_dir.join(config::DATABASE_FILE));
    let message =
        licence::apply_refresh(&*store, licence::trusted(), &answer, now_secs(), recorded)?;
    eprintln!("{message}");
    Ok(())
}

/// `dn node licence add`: through the running Node when there is one, so it uses the
/// licence at once; otherwise straight into the secret store.
pub async fn licence_add_command(data_dir: &Path, file: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("couldn't read {}: {e}", file.display()))?;
    #[cfg(unix)]
    if data_dir.join(control::SOCKET_FILE).exists() {
        let request = control::Request::AddLicence { text };
        return match control::client_request(data_dir, &request).await? {
            control::Reply::LicenceAdded { message } => {
                eprintln!("{message} The running Node uses it now.");
                Ok(())
            }
            _ => Err("the Node answered something else".into()),
        };
    }
    config::check_private_dir(data_dir)?;
    let config = NodeConfig::load(data_dir)?;
    let store = server::open(&config.secrets.choice(), data_dir, &|k| std::env::var_os(k))
        .map_err(|e| format!("couldn't open the secret store: {e}"))?;
    let recorded = licence::newest_recorded_in(&data_dir.join(config::DATABASE_FILE));
    let message = licence::add(&*store, licence::trusted(), &text, now_secs(), recorded)?;
    eprintln!("{message}");
    Ok(())
}

fn now_secs() -> i64 {
    dn_store::now_ms() / 1000
}

/// The clock in the Node's time zone, daylight saving included.
struct ZoneClock(zone::Zone);

impl Clock for ZoneClock {
    fn now(&self) -> i64 {
        now_secs()
    }

    fn time_zone(&self) -> Option<String> {
        self.0.name().map(str::to_owned)
    }
}

impl dn_plugin_api::LocalTime for ZoneClock {
    fn to_local(&self, utc: i64) -> i64 {
        self.0.to_local(utc)
    }
    fn to_utc(&self, local: i64) -> i64 {
        self.0.to_utc(local)
    }
}

/// A started Node, before it serves.
pub struct Node {
    #[cfg(unix)]
    data_dir: PathBuf,
    #[cfg(unix)]
    pairing: control::PairingState,
    #[cfg(unix)]
    app_pairings: Arc<app_pairing::AppPairings>,
    #[cfg(unix)]
    control: tokio::net::UnixListener,
    keys: Arc<DeviceKeys>,
    db: Arc<Mutex<Connection>>,
    /// The synced records, sealed at rest (#335).
    records: Arc<NodeRecords>,
    secrets: Arc<dyn SecretStore>,
    group: Arc<Mutex<NodeGroup>>,
    store: StoreReport,
    name: String,
    listener: TcpListener,
    reach: Reach,
    scheduler: Arc<Scheduler>,
    /// The licence's state, checked at start and while running (#377).
    licence: Arc<licence::Gate>,
    /// Asks the licence loop to check again now (after `dn node licence add`).
    recheck: Arc<Notify>,
    addon_grants: AddonGrants,
    signins: Arc<connect_signin::Signins>,
    tools: Arc<connect_tools::ConnectTools>,
}

/// Each add-on of this build, with its live grants (ADR-0014 §6a).
type AddonGrants = Arc<[AddonEntry]>;

/// One add-on of this build on the Node. Its grants are shared with every `Host` it's
/// handed: applying a consent replaces them, and removing a device sets those of the
/// add-ons whose consent it signed to none.
struct AddonEntry {
    manifest: dn_plugin_api::PluginManifest,
    grants: dn_plugin_api::GrantsHandle,
    /// What the signed consent grants besides `grants`: the origins and the cloud-models
    /// choice. Always replaced together with `grants` (see `set_in_force`): a reader that needs
    /// both takes this lock first and reads `grants` while holding it, so it never sees one
    /// new and one old.
    extras: Arc<Mutex<SignedExtras>>,
    /// Whether it loaded. Only a running add-on takes a consent.
    running: bool,
    /// Why it isn't running, in `NotRunning::message`'s words.
    not_running: Option<String>,
}

/// The origins and the cloud-models choice a signed consent grants. Nothing on a Node reads
/// them until Connect and cloud models are there, but they follow the grants exactly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SignedExtras {
    origins: Vec<dn_addon_consent::load::GrantedOrigin>,
    models_cloud: bool,
}

impl AddonEntry {
    /// Whether its consent in force holds the origin `mcp:<server>`.
    fn grants_origin(&self, server: &str) -> bool {
        let Ok(origin) = dn_core::origin::OriginId::mcp(server) else {
            return false;
        };
        self.extras
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .origins
            .iter()
            .any(|o| o.origin == origin)
    }

    /// Puts a consent in force: grants, origins and cloud choice in one step, with the
    /// database still held by the caller.
    fn set_in_force(&self, grants: dn_plugin_api::Grants, extras: SignedExtras) {
        // Both are written under the extras lock, the one a reader of both takes first.
        let mut held = self.extras.lock().unwrap_or_else(|p| p.into_inner());
        self.grants.replace(grants);
        *held = extras;
    }

    /// Takes everything a consent granted away.
    fn clear_in_force(&self) {
        self.set_in_force(dn_plugin_api::Grants::none(), SignedExtras::default());
    }
}

fn lock(db: &Mutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|p| p.into_inner())
}

impl Node {
    /// Everything up to listening. Fails with the reason, and nothing is replaced or
    /// fallen back to.
    #[cfg(test)]
    pub async fn start(
        data_dir: &Path,
        vars: impl IntoIterator<Item = (OsString, OsString)>,
        env: server::Env<'_>,
    ) -> Result<Self, String> {
        Self::start_with_addons(data_dir, vars, env, Vec::new()).await
    }

    /// [`Node::start`] with the add-ons of this build, loaded with the same checks as in the
    /// app (`dn_addon_consent::load`). Their tools and jobs don't run on a Node yet (#349): each is
    /// listed at start with that, or with why it didn't load.
    pub async fn start_with_addons(
        data_dir: &Path,
        vars: impl IntoIterator<Item = (OsString, OsString)>,
        env: server::Env<'_>,
        addons: Vec<Arc<dyn Plugin>>,
    ) -> Result<Self, String> {
        Self::start_with_models(data_dir, vars, env, addons, &addons::NoModels).await
    }

    /// [`Node::start_with_addons`] with the build's way of loading the Background model.
    pub async fn start_with_models(
        data_dir: &Path,
        vars: impl IntoIterator<Item = (OsString, OsString)>,
        env: server::Env<'_>,
        addons: Vec<Arc<dyn Plugin>>,
        models: &dyn addons::BackgroundModels,
    ) -> Result<Self, String> {
        let found = secret_env_vars(vars);
        if !found.is_empty() {
            return Err(format!(
                "secrets in environment variables aren't allowed on a Node: {}. \
                 Unset them; the Node keeps keys in its secret store",
                found.join(", ")
            ));
        }
        config::check_private_dir(data_dir)?;
        let config = NodeConfig::load(data_dir)?;
        let store: Arc<dyn ServerStore> = Arc::from(
            server::open(&config.secrets.choice(), data_dir, env)
                .map_err(|e| format!("couldn't open the secret store: {e}"))?,
        );
        let report = store.report();
        if report.locked {
            return Err(
                "the secret store is protected by a passphrase, and unlocking a running Node \
                 isn't available yet (#255). Choose another secret store with `dn node init`"
                    .into(),
            );
        }
        if !report.protected_at_rest {
            eprintln!(
                "dn node: WARNING: secrets are stored unencrypted ({}). Use this for tests only",
                report.label
            );
        }
        let store_ref: &dyn SecretStore = &*store;
        // Before anything is created or changed (ADR-0014 §9a).
        let db = data_dir.join(config::DATABASE_FILE);
        licence::record_first_start(store_ref, licence::trusted(), now_secs(), &db)?;
        let recorded = licence::newest_recorded_in(&db);
        let licence_status = licence::check(store_ref, licence::trusted(), now_secs(), recorded);
        if let Some(why) = licence::refusal_to_start(&licence_status, &report.label) {
            return Err(why);
        }
        if let Some(notice) = licence::ended_notice(&licence_status) {
            eprintln!("{notice}");
        }
        let conn = dn_store::open(
            &data_dir.join(config::DATABASE_FILE),
            &[
                MigrationSet::new("sync", dn_sync::migrations()),
                MigrationSet::new("jobs", dn_jobs::migrations()),
                MigrationSet::new("app_addons", dn_addons::store::migrations()),
                MigrationSet::new("connect", dn_connect::store::migrations()),
                MigrationSet::new("tool_ledger", dn_tools::migrations()),
            ],
        )
        .map_err(|e| format!("couldn't open the Node's database: {e}"))?;
        if config.secrets == SecretsConfig::Keychain {
            legacy_identity(store_ref, &dn_secrets::KeyringStore::default(), &conn)?;
        }
        let keys = DeviceKeys::load_or_create(store_ref)
            .map_err(|e| format!("couldn't load this Node's keys: {e}"))?;
        match DeviceList::by_signing_key(&conn, &keys.public().ed25519) {
            Ok(Some(me)) if me.is_member() => {}
            Ok(Some(_)) => return Err("this Node's own keys are marked removed".into()),
            Ok(None) => {
                DeviceList::add(
                    &conn,
                    &keys.public(),
                    &config.name,
                    DeviceKind::Node,
                    None,
                    dn_store::now_ms(),
                )
                .map_err(|e| format!("couldn't list this Node as a device: {e}"))?;
            }
            Err(e) => return Err(format!("couldn't read the device list: {e}")),
        }
        // After the Node's own keys are checked, so a Node that won't start writes no
        // ownership claims. On a Node only consent signed on a paired desktop grants
        // (ADR-0014 §6a), never the app's rows in node.db: each stored consent is checked
        // again against the device list, and only those that hold are passed to `load`.
        dn_sync_engine::signed::prune_nonces(&conn, dn_store::now_ms())
            .map_err(|e| format!("couldn't clear old signed-message nonces: {e}"))?;
        // The manifests are the add-ons' own code: one that panics is left out here, and
        // `load` says why it isn't running.
        let manifests: Vec<_> = addons
            .iter()
            .filter_map(|p| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.manifest().clone())).ok()
            })
            .collect();
        let signed = consent::stored_grants(&dn_addon_consent::signed_consent::VerifyCtx {
            node: keys.id(),
            devices: &conn,
            now_ms: dn_store::now_ms(),
            addons: &manifests,
        });
        let consented: Vec<_> = signed.iter().map(|s| s.plugin.clone()).collect();
        let signed = dn_addon_consent::load::Consent::Signed(signed);
        let loaded = dn_addon_consent::load::load(|| Some(&conn), addons, signed);
        for a in &loaded {
            let (name, version) = (&a.manifest.name, &a.manifest.version);
            match &a.not_running {
                None if consented.contains(&a.manifest.id) => eprintln!(
                    "dn node: add-on {name} {version} is loaded with the consent signed on a \
                     paired desktop. Its tools and jobs don't run on a Node yet."
                ),
                None => eprintln!(
                    "dn node: add-on {name} {version} is loaded with nothing allowed: on a \
                     Node, consent comes from a paired desktop. Its tools and jobs don't run on \
                     a Node yet."
                ),
                Some(why) => eprintln!(
                    "dn node: add-on {name} {version} isn't running: {}",
                    why.message(name)
                ),
            }
        }
        let addon_grants: AddonGrants = loaded
            .iter()
            .map(|a| AddonEntry {
                manifest: a.manifest.clone(),
                grants: a.grants.clone(),
                extras: Arc::new(Mutex::new(SignedExtras {
                    origins: a.signed_origins.clone(),
                    models_cloud: a.signed_models_cloud,
                })),
                running: a.loaded(),
                not_running: a.not_running.as_ref().map(|w| w.message(&a.manifest.name)),
            })
            .collect();
        let records = Arc::new(NodeRecords::new(Arc::new(
            RecordsKeys::load(&conn, store_ref)
                .map_err(|e| format!("couldn't load the key for the synced records: {e}"))?,
        )));
        let group = node_group(&conn, store_ref, &keys, &config.name, config.holder_id()?)?;
        let listener = TcpListener::bind(config.listen)
            .await
            .map_err(|e| format!("couldn't listen on {}: {e}", config.listen))?;
        #[cfg(unix)]
        let control = control::bind(data_dir)?;
        let db = Arc::new(Mutex::new(conn));
        let clock = Arc::new(ZoneClock(zone::Zone::named(&config.time_zone)?));
        let backend = addons::NodeBackend::new(
            db.clone(),
            store.clone() as Arc<dyn SecretStore>,
            clock.clone(),
            config
                .addon_models
                .background
                .clone()
                .map(|m| models.source(m, config.addon_models.background_checked.clone())),
        );
        // The Connect servers' tools: their own connection for the side-effect ledger.
        let ledger = dn_store::open_connection(&data_dir.join(config::DATABASE_FILE))
            .map_err(|e| format!("couldn't open the tool ledger: {e}"))?;
        if let Err(e) = dn_tools::ledger::mark_interrupted(&ledger) {
            eprintln!("dn node: couldn't check the tool ledger: {e}");
        }
        let tools = connect_tools::ConnectTools::new(
            db.clone(),
            ledger,
            store.clone() as Arc<dyn SecretStore>,
            keys.id(),
        );
        // What the add-ons' jobs ask of the connected services is recorded here, like the
        // desktop's (#976), so it can be listed and copied to a desktop.
        tools
            .record_activity(
                dn_store::open_connection(&data_dir.join(config::DATABASE_FILE))
                    .map_err(|e| format!("couldn't open the activity record: {e}"))?,
            )
            .map_err(|e| format!("couldn't start the activity record: {e}"))?;
        // Rows past their 90 days go every hour while the Node runs, as on a desktop.
        {
            let tools = tools.clone();
            tokio::spawn(async move {
                let mut every = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
                every.tick().await;
                loop {
                    every.tick().await;
                    if let Err(e) = tools.sweep_activity() {
                        eprintln!("dn node: couldn't sweep the activity list: {e}");
                    }
                }
            });
        }
        tools.set_addons(addon_grants.clone());
        backend.set_tools(tools.clone());
        let (job_host, jobs) = addons::NodeJobHost::new(backend, &loaded);
        let scheduler = Arc::new(Scheduler::new(job_host, jobs, db.clone(), clock));
        let keys = Arc::new(keys);
        let group = Arc::new(Mutex::new(group));
        // The Node applies what it keeps (#294), into its sealed collections (#335);
        // envelopes kept before it did are applied now, once.
        {
            let cols = records.collections();
            let applied = NodeSync {
                db: &db,
                store: store_ref,
                group: &group,
                me: &keys,
                collections: &cols,
                peer_minor: dn_sync::transport::PROTOCOL_MINOR,
            }
            .catch_up(dn_store::now_ms() as u64)
            .map_err(|e| format!("couldn't apply the changes this Node keeps: {e}"))?;
            if applied > 0 {
                eprintln!("dn node: applied {applied} kept changes");
            }
        }
        eprintln!(
            "dn node: {} ({}) on {}, {}, secrets: {}; synced records sealed with key {} from it",
            config.name,
            keys.id(),
            listener.local_addr().map_err(|e| e.to_string())?,
            match config.reach {
                Reach::LocalNetwork => "local-network devices only",
                Reach::Outside => "reachable from outside your network",
            },
            report.label,
            records.keys().current()
        );
        Ok(Self {
            #[cfg(unix)]
            data_dir: data_dir.to_owned(),
            #[cfg(unix)]
            pairing: Arc::new(tokio::sync::Mutex::new(None)),
            #[cfg(unix)]
            app_pairings: Default::default(),
            #[cfg(unix)]
            control,
            keys,
            db,
            records,
            secrets: store.clone() as Arc<dyn SecretStore>,
            group,
            store: report,
            name: config.name,
            listener,
            reach: config.reach,
            scheduler,
            licence: Arc::new(licence::Gate::new(licence_status)),
            recheck: Arc::new(Notify::new()),
            addon_grants,
            signins: Default::default(),
            tools,
        })
    }

    #[cfg(test)]
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    #[cfg(test)]
    pub fn device_id(&self) -> dn_sync::DeviceId {
        self.keys.id()
    }

    /// Serves until `stop` is notified.
    pub async fn serve(self, stop: Arc<Notify>) -> Result<(), String> {
        let licence_stop = Arc::new(Notify::new());
        let licence_loop = tokio::spawn(licence_loop(
            self.licence.clone(),
            self.secrets.clone(),
            self.db.clone(),
            self.scheduler.clone(),
            self.recheck.clone(),
            licence_stop.clone(),
        ));
        let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        // Every connection's handler, so stopping ends them: none keeps the database, the keys
        // or the secret store after the Node stopped.
        let mut handlers = tokio::task::JoinSet::new();
        let base = Arc::new(StatusBase {
            name: self.name,
            store: self.store,
            reach: self.reach,
            licence: self.licence.clone(),
        });
        #[cfg(unix)]
        let control = {
            let ops: Arc<dyn control::NodeOps> = Arc::new(Shared {
                keys: self.keys.clone(),
                db: self.db.clone(),
                base: base.clone(),
                pairing: self.pairing.clone(),
                #[cfg(unix)]
                app_pairings: self.app_pairings.clone(),
                secrets: self.secrets.clone(),
                group: self.group.clone(),
                records: self.records.clone(),
                recheck: self.recheck.clone(),
                addon_grants: self.addon_grants.clone(),
                scheduler: self.scheduler.clone(),
                signins: self.signins.clone(),
                tools: self.tools.clone(),
            });
            tokio::spawn(control::serve(
                self.control,
                self.data_dir.clone(),
                self.keys.public(),
                self.pairing.clone(),
                ops,
                control::Records {
                    db: self.db.clone(),
                    records: self.records.clone(),
                    secrets: self.secrets.clone(),
                },
            ))
        };
        loop {
            // Handlers that finished are collected, so the set doesn't grow.
            while handlers.try_join_next().is_some() {}
            let accepted = tokio::select! {
                () = stop.notified() => break,
                accepted = self.listener.accept() => accepted,
            };
            let (stream, peer) = match accepted {
                Ok(a) => a,
                Err(e) => {
                    eprintln!("dn node: accept failed: {e}");
                    continue;
                }
            };
            if !self.reach.allows(peer.ip()) {
                // Before any handshake: closed at once (ADR-0014 §4a).
                eprintln!(
                    "dn node: refused {peer}: not on the local network. This Node accepts \
                     local-network devices only; set it up with --reachable-from-outside to \
                     allow other addresses"
                );
                drop(stream);
                continue;
            }
            let permit = tokio::select! {
                () = stop.notified() => break,
                permit = slots.clone().acquire_owned() => match permit {
                    Ok(p) => p,
                    Err(_) => break,
                },
            };
            let shared = Shared {
                keys: self.keys.clone(),
                db: self.db.clone(),
                base: base.clone(),
                #[cfg(unix)]
                pairing: self.pairing.clone(),
                #[cfg(unix)]
                app_pairings: self.app_pairings.clone(),
                secrets: self.secrets.clone(),
                group: self.group.clone(),
                records: self.records.clone(),
                #[cfg(unix)]
                recheck: self.recheck.clone(),
                addon_grants: self.addon_grants.clone(),
                scheduler: self.scheduler.clone(),
                signins: self.signins.clone(),
                tools: self.tools.clone(),
            };
            handlers.spawn(async move {
                handle(stream, peer, &shared).await;
                drop(permit);
            });
        }
        handlers.abort_all();
        while handlers.join_next().await.is_some() {}
        #[cfg(unix)]
        control.abort();
        licence_stop.notify_one();
        let ended = licence_loop
            .await
            .map_err(|e| format!("the licence check failed: {e}"))?;
        // Activity rows still queued are written before the Node stops (bounded), so a stop
        // doesn't lose calls uncounted.
        if !flush_activity_at_stop(&self.tools).await {
            eprintln!("dn node: some activity rows couldn't be written before it stopped");
        }
        ended
    }
}

/// Writes the activity rows still queued, for at most the writer's budget (the desktop does
/// the same at quit). Whether they all were.
async fn flush_activity_at_stop(tools: &Arc<connect_tools::ConnectTools>) -> bool {
    let tools = tools.clone();
    tokio::task::spawn_blocking(move || tools.executor().flush_activity_on_quit())
        .await
        .unwrap_or(false)
}

/// Refreshes the licence from the licence service when the person asked, or by itself in a
/// paid licence's last 30 days (ADR-0041 §4.4). Returns whether anything was kept. A refresh
/// that fails changes nothing: the licence kept still decides, and the Plan screen shows when
/// the service last answered.
async fn refresh_licence(
    gate: &licence::Gate,
    secrets: &dyn SecretStore,
    db: &Mutex<Connection>,
) -> bool {
    let asked = gate.take_refresh_asked();
    if !asked
        && !(licence::refresh_due(secrets, licence::trusted(), now_secs())
            && gate.try_refresh_at(now_secs()))
    {
        return false;
    }
    let token = match secrets.get(&licence::refresh_id()) {
        Ok(Some(t)) => t,
        Ok(None) => {
            eprintln!("dn node: no licence refresh: this licence has no refresh token");
            return false;
        }
        Err(e) => {
            eprintln!("dn node: no licence refresh: the secret store couldn't be read ({e})");
            return false;
        }
    };
    let service = match licence_service::LicenceService::from_env(&|k| std::env::var_os(k)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("dn node: no licence refresh: {e}");
            return false;
        }
    };
    let answer = match service.refresh(token.expose()).await {
        Ok(a) => a,
        Err(e) => {
            eprintln!("dn node: couldn't refresh the licence: {e}");
            return false;
        }
    };
    let recorded = licence::newest_recorded(&lock(db));
    match licence::apply_refresh(secrets, licence::trusted(), &answer, now_secs(), recorded) {
        Ok(message) => {
            eprintln!("dn node: licence refreshed. {message}");
            true
        }
        Err(e) => {
            eprintln!("dn node: the refreshed licence wasn't kept: {e}");
            false
        }
    }
}

/// Runs jobs only while the licence allows it: checks the licence every five minutes, at
/// the moment it ends and when asked, and starts or stops the scheduler to match. Devices'
/// sync and pairing read the same [`licence::Gate`].
async fn licence_loop(
    gate: Arc<licence::Gate>,
    secrets: Arc<dyn SecretStore>,
    db: Arc<Mutex<Connection>>,
    scheduler: Arc<Scheduler>,
    recheck: Arc<Notify>,
    stop: Arc<Notify>,
) -> Result<(), String> {
    type Jobs = (Arc<Notify>, tokio::task::JoinHandle<dn_jobs::Result<()>>);
    async fn stop_jobs(jobs: Jobs, scheduler: &Scheduler) -> Result<(), String> {
        // One stored wake-up, not a wake-up for whoever waits now: a stop that arrives before the
        // scheduler first waits (the app quits right after starting the Node) is not lost.
        jobs.0.notify_one();
        scheduler.cancel_current();
        match jobs.1.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(format!("the job scheduler stopped: {e}")),
            Err(e) => Err(format!("the job scheduler failed: {e}")),
        }
    }
    let mut jobs: Option<Jobs> = None;
    let mut first = true;
    let clock = licence::RunningClock::start(&*secrets);
    loop {
        let refreshed = refresh_licence(&gate, &*secrets, &db).await;
        let status = if first && !refreshed {
            gate.get()
        } else {
            licence::check(
                &*secrets,
                licence::trusted(),
                now_secs(),
                clock.floor(licence::newest_recorded(&lock(&db))),
            )
        };
        if !first && status != gate.get() {
            match licence::refusal(&status) {
                None => eprintln!("dn node: the licence allows sync and jobs again"),
                Some(why) => eprintln!("dn node: sync, jobs and pairing stopped: {why}"),
            }
        }
        first = false;
        gate.set(status.clone());
        match (status.allows_use(), jobs.take()) {
            (true, None) => {
                let jobs_stop = Arc::new(Notify::new());
                let run = {
                    let (scheduler, jobs_stop) = (scheduler.clone(), jobs_stop.clone());
                    tokio::spawn(async move { scheduler.run(&jobs_stop).await })
                };
                jobs = Some((jobs_stop, run));
            }
            (false, Some(running)) => stop_jobs(running, &scheduler).await?,
            (_, kept) => jobs = kept,
        }
        let wait = licence::next_check_in(&status, now_secs());
        tokio::select! {
            () = stop.notified() => break,
            () = recheck.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(wait.max(1) as u64)) => {}
        }
    }
    // The time run since the last check, so a restart starts from it.
    if let Err(e) = clock.record(&*secrets) {
        eprintln!("dn node: the latest time seen wasn't recorded at stop: {e}");
    }
    match jobs {
        Some(running) => stop_jobs(running, &scheduler).await,
        None => Ok(()),
    }
}

/// What every connection uses.
#[derive(Clone)]
struct Shared {
    keys: Arc<DeviceKeys>,
    db: Arc<Mutex<Connection>>,
    base: Arc<StatusBase>,
    #[cfg(unix)]
    pairing: control::PairingState,
    /// The pairing a paired desktop opened, if one (protocol minor 11).
    #[cfg(unix)]
    app_pairings: Arc<app_pairing::AppPairings>,
    secrets: Arc<dyn SecretStore>,
    group: Arc<Mutex<NodeGroup>>,
    records: Arc<NodeRecords>,
    #[cfg(unix)]
    recheck: Arc<Notify>,
    addon_grants: AddonGrants,
    /// Woken when pause-all is lifted, so due jobs run at once.
    scheduler: Arc<Scheduler>,
    signins: Arc<connect_signin::Signins>,
    tools: Arc<connect_tools::ConnectTools>,
}

/// Loads the group (creating it on first start), and brings it in line with the device
/// list: devices paired before sync came are added, devices removed are removed (which
/// rotates the key).
fn node_group(
    conn: &Connection,
    store: &dyn SecretStore,
    keys: &DeviceKeys,
    name: &str,
    holder: Option<dn_sync::identity::DeviceId>,
) -> Result<NodeGroup, String> {
    let fail = |e: SyncError| format!("couldn't load the device group: {e}");
    let mut group = NodeGroup::load_or_create(conn, store, keys, name, holder).map_err(fail)?;
    let all = DeviceList::all(conn).map_err(fail)?;
    for d in all {
        if d.id == keys.id() {
            continue;
        }
        let in_chain = group.chain().member(d.id).map(|m| m.removed.is_none());
        if in_chain.is_none() {
            group
                .add(conn, store, keys, &d.keys, &d.name, d.kind, d.approved_by)
                .map_err(fail)?;
        }
        if !d.is_member()
            && group
                .chain()
                .member(d.id)
                .is_some_and(|m| m.removed.is_none())
        {
            group
                .remove(conn, store, keys, d.id, keys.id())
                .map_err(fail)?;
        }
    }
    Ok(group)
}

/// A Node from before [`server::NODE_SERVICE`] kept its identity under the desktop's
/// service, `legacy`, where a desktop on the same user keeps its own under the same name.
/// Only when the database lists it as this Node is it copied to the Node's store, and
/// [`server::legacy_keys_on`] set so the Node's other keys move too. Otherwise the Node
/// makes its own identity and takes nothing: a copied or restored database alone never
/// makes the Node a desktop, nor lets it touch the desktop's keys.
pub(crate) fn legacy_identity(
    store: &dyn SecretStore,
    legacy: &dyn SecretStore,
    conn: &Connection,
) -> Result<(), String> {
    let id = dn_sync::identity::secret_id();
    let read = |e: dn_secrets::SecretError| format!("couldn't read the keychain: {e}");
    if store.get(&id).map_err(read)?.is_some() {
        return Ok(());
    }
    let devices = |e: SyncError| format!("couldn't read the device list: {e}");
    // A database listing no Node is a new one: the desktop's service isn't read at all.
    if !DeviceList::members(conn)
        .map_err(devices)?
        .iter()
        .any(|d| d.kind == DeviceKind::Node)
    {
        return Ok(());
    }
    let Some(old) = legacy.get(&id).map_err(read)? else {
        return Ok(());
    };
    // Read from a copy in memory: nothing is written to the desktop's service.
    let ours = match DeviceKeys::load_or_create(&dn_secrets::MemoryStore::with([(
        id.clone(),
        old.clone(),
    )])) {
        Ok(keys) => DeviceList::by_signing_key(conn, &keys.public().ed25519)
            .map_err(devices)?
            .is_some_and(|d| d.kind == DeviceKind::Node && d.is_member()),
        Err(_) => false,
    };
    let moved = |e: dn_secrets::SecretError| format!("couldn't move this Node's keys: {e}");
    if ours {
        // The marker first: a start that stops between the two finds the identity missing
        // and checks again.
        store
            .set(&server::legacy_keys_on(), &dn_secrets::Secret::new("1"))
            .map_err(moved)?;
        store.set(&id, &old).map_err(moved)?;
    } else {
        // The database lists a Node, but not with this identity: it was copied or restored.
        eprintln!(
            "dn node: the keychain item device/identity under {} isn't this Node's, so it \
             isn't used",
            dn_secrets::DEFAULT_SERVICE
        );
    }
    Ok(())
}

fn lock_group(group: &Mutex<NodeGroup>) -> std::sync::MutexGuard<'_, NodeGroup> {
    group.lock().unwrap_or_else(|p| p.into_inner())
}

struct StatusBase {
    name: String,
    store: StoreReport,
    reach: Reach,
    licence: Arc<licence::Gate>,
}

fn status(base: &StatusBase, db: &Mutex<Connection>) -> Result<NodeStatus, SyncError> {
    let devices = DeviceList::members(&lock(db))?.len();
    Ok(NodeStatus {
        name: base.name.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        secret_store: base.store.kind.to_owned(),
        secret_store_label: base.store.label.clone(),
        protected_at_rest: base.store.protected_at_rest,
        devices: u32::try_from(devices).unwrap_or(u32::MAX),
        reachable_from_outside: Some(base.reach == Reach::Outside),
        licence: Some(base.licence.get()),
    })
}

/// The origin ids of a held call, as a device hashes them into its answer.
fn held_origins(origins: &dn_core::origin::Origins) -> Vec<String> {
    let mut ids: Vec<String> = origins
        .iter()
        .map(|(id, _)| id.as_str().to_owned())
        .collect();
    ids.sort_unstable();
    ids
}

/// The held calls waiting for a person, for a paired device's list (ADR-0019, read-only).
fn held_items(db: &Mutex<Connection>) -> Result<Vec<transport::HeldItem>, dn_jobs::JobsError> {
    Ok(dn_jobs::held::waiting(&lock(db), now_secs())?
        .into_iter()
        .map(|h| transport::HeldItem {
            id: h.id.to_string(),
            plugin: h.job.plugin.to_string(),
            job: h.job.job,
            tool: h.tool,
            summary: h.summary,
            arguments: h.arguments,
            arguments_sha256: h.arguments_sha256,
            origins: held_origins(&h.origins),
            created_at: h.created_at,
            expires_at: h.expires_at,
        })
        .collect())
}

fn devices(
    db: &Mutex<Connection>,
    asking: &dn_sync::Device,
) -> Result<Vec<transport::DeviceInfo>, SyncError> {
    Ok(DeviceList::members(&lock(db))?
        .into_iter()
        .map(|d| transport::DeviceInfo {
            id: d.id.to_hex(),
            name: d.name,
            kind: transport::kind_name(d.kind).to_owned(),
            last_synced_at: d.last_synced_at,
            this_device: d.id == asking.id,
        })
        .collect())
}

/// A paired device removes a device, or itself to unpair (ADR-0014 §2). The Node can't be
/// removed: that's `dn node delete-all` on the Node. The removed device is refused at its
/// next request, its changes after the last one the Node holds are refused, and the group
/// key rotates to the remaining devices (docs/design/dn-sync.md §8).
fn remove_device(shared: &Shared, asking: &dn_sync::Device, id: &str) -> Message {
    let refused = |reason: &str| Message::Refused {
        reason: reason.to_owned(),
    };
    let Some(id) = dn_sync::DeviceId::from_hex(id) else {
        return refused("That isn't a device id.");
    };
    if id == shared.keys.id() {
        return refused("The Node can't be removed from a device. Use dn node on the Node.");
    }
    match remove_member(shared, id, asking.id) {
        Ok(_) => {
            eprintln!(
                "dn node: {} ({}) removed device {id}",
                asking.name, asking.id
            );
            Message::Done
        }
        Err(SyncError::UnknownDevice) => refused("That device isn't paired with this Node."),
        Err(e) => {
            eprintln!("dn node: removing {id} failed: {e}");
            refused("The Node couldn't remove that device. Try again.")
        }
    }
}

/// Removes a member from the device list and the group together (the key rotates), as
/// asked by `by`, and in the same transaction deletes the add-on consents it signed
/// (ADR-0014 §6a). Once that commits, and before the removal is confirmed, those add-ons'
/// grants are set to none, so their next host call is refused. Returns the removed
/// device's name.
fn remove_member(
    shared: &Shared,
    id: dn_sync::DeviceId,
    by: dn_sync::DeviceId,
) -> Result<String, SyncError> {
    let (db, keys) = (&*shared.db, &*shared.keys);
    let name = DeviceList::get(&lock(db), id)?
        .filter(dn_sync::Device::is_member)
        .ok_or(SyncError::UnknownDevice)?
        .name;
    let removed = {
        let mut group = lock_group(&shared.group);
        let conn = lock(db);
        // Both lists and the consents change together, or none does.
        let done = conn
            .unchecked_transaction()
            .map_err(SyncError::from)
            .and_then(|tx| {
                DeviceList::remove(&tx, id, dn_store::now_ms())?;
                let forgotten = dn_addon_consent::consent::forget_signer(&tx, &id.to_hex())?;
                group.remove(&tx, &*shared.secrets, keys, id, by)?;
                // Message versions switch on now if this was the last member below minor 10
                // (dn-sync.md §6.3.1), in the same transaction as the removal.
                dn_sync_engine::versions::forget_member(&tx, id)?;
                dn_sync_engine::versions::check(
                    &tx,
                    group.chain(),
                    dn_store::now_ms().max(0) as u64,
                )?;
                tx.commit()?;
                Ok(forgotten)
            });
        if done.is_err() {
            // The chain in memory may be ahead of the database: read it again.
            match NodeGroup::load_or_create(&conn, &*shared.secrets, keys, &shared.base.name, None)
            {
                Ok(g) => *group = g,
                Err(e) => eprintln!("dn node: couldn't reload the device group: {e}"),
            }
        }
        // The grants drop while the database is still held: a consent being applied can't
        // slip in between the commit and this, and bring a removed device's grants back.
        if let Ok(forgotten) = &done {
            for a in shared.addon_grants.iter() {
                if forgotten.contains(&a.manifest.id) {
                    a.clear_in_force();
                }
            }
        }
        done
    };
    let forgotten = removed?;
    app_pairing::cancel_for(shared, id);
    if !forgotten.is_empty() {
        let names: Vec<&str> = forgotten.iter().map(|p| p.as_str()).collect();
        eprintln!(
            "dn node: the add-on consent device {id} signed no longer counts, for: {}",
            names.join(", ")
        );
    }
    Ok(name)
}

/// A device whose pairing failed after it was listed: off the list again, with any consent
/// it signed and the grants from it, in one transaction like a removal. It never joined the
/// group, but it was a listed member for a moment, and consents it signed in that moment
/// must not outlive it. Only the control channel (unix) calls it; tests run it everywhere.
#[cfg(any(unix, test))]
fn undo_pairing(
    db: &Mutex<Connection>,
    addon_grants: &AddonGrants,
    id: dn_sync::DeviceId,
) -> Result<(), SyncError> {
    let conn = lock(db);
    let tx = conn.unchecked_transaction()?;
    DeviceList::remove(&tx, id, dn_store::now_ms())?;
    let forgotten = dn_addon_consent::consent::forget_signer(&tx, &id.to_hex())?;
    tx.commit()?;
    for a in addon_grants.iter() {
        if forgotten.contains(&a.manifest.id) {
            a.clear_in_force();
        }
    }
    Ok(())
}

/// `dn node devices` and `dn node remove-device`, from the control channel. Only the
/// Node's own user reaches it (control.rs).
#[cfg(unix)]
impl control::NodeOps for Shared {
    fn node_keys(&self) -> Arc<DeviceKeys> {
        self.keys.clone()
    }

    fn node_db(&self) -> Arc<Mutex<Connection>> {
        self.db.clone()
    }

    fn undo_pairing(&self, id: dn_sync::DeviceId) {
        if let Err(e) = undo_pairing(&self.db, &self.addon_grants, id) {
            eprintln!("dn node: couldn't take {id} off the device list again: {e}");
        }
    }

    fn add_to_group(&self, device: &dn_sync::devices::Device) -> Result<(), String> {
        let added = {
            let mut group = lock_group(&self.group);
            let conn = lock(&self.db);
            group.add(
                &conn,
                &*self.secrets,
                &self.keys,
                &device.keys,
                &device.name,
                device.kind,
                device.approved_by,
            )
        };
        added.map_err(|e| {
            eprintln!("dn node: couldn't add {} to the group: {e}", device.id);
            self.undo_pairing(device.id);
            format!("couldn't add the device to the group: {e}")
        })
    }

    fn add_licence(&self, text: &str) -> Result<String, String> {
        let recorded = licence::newest_recorded(&lock(&self.db));
        let message = licence::add(
            &*self.secrets,
            licence::trusted(),
            text,
            now_secs(),
            recorded,
        )?;
        eprintln!("dn node: {message}");
        self.recheck.notify_one();
        Ok(message)
    }

    fn pairing_refused(&self) -> Option<String> {
        self.base.licence.refusal()
    }

    fn pairing_room(&self) -> Result<device_limits::Room, String> {
        // A licence that ended, or can't be used, has no room to offer.
        if let Some(why) = self.base.licence.refusal() {
            return Err(why);
        }
        let members = DeviceList::members(&lock(&self.db))
            .map_err(|e| format!("couldn't read the device list: {e}"))?;
        let node: String = self
            .keys
            .public()
            .ed25519
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let limits = licence::limits(&*self.secrets, licence::trusted(), &node)
            .map_err(|e| format!("couldn't read the licence's device limits: {e}"))?;
        Ok(device_limits::Room {
            counts: device_limits::Counts::of(members.iter().map(|d| d.kind)),
            limits,
        })
    }

    fn refresh_licence(&self) {
        self.base.licence.ask_refresh();
        self.recheck.notify_one();
    }

    fn devices(&self) -> Result<Vec<control::DeviceRow>, String> {
        let members = DeviceList::members(&lock(&self.db))
            .map_err(|e| format!("couldn't read the device list: {e}"))?;
        Ok(members
            .into_iter()
            .map(|d| control::DeviceRow {
                id: d.id.to_hex(),
                name: d.name,
                kind: transport::kind_name(d.kind).to_owned(),
                last_synced_at: d.last_synced_at,
            })
            .collect())
    }

    fn remove(&self, id: &str) -> Result<String, String> {
        let id = dn_sync::DeviceId::from_hex(id)
            .ok_or("that isn't a device id; `dn node devices` lists them")?;
        if id == self.keys.id() {
            return Err(
                "that's this Node. To delete the Node and everything on it, stop it and run \
                 `dn node delete-all`"
                    .into(),
            );
        }
        match remove_member(self, id, self.keys.id()) {
            Ok(name) => {
                eprintln!("dn node: removed device {name} ({id}) from the Node");
                Ok(name)
            }
            Err(SyncError::UnknownDevice) => {
                Err("no paired device has that id; `dn node devices` lists them".into())
            }
            Err(e) => Err(format!("couldn't remove the device: {e}")),
        }
    }
}

/// One device's connection. Logs events and errors only, never message content.
async fn handle(stream: TcpStream, peer: SocketAddr, shared: &Shared) {
    let (keys, db, base) = (&*shared.keys, &*shared.db, &*shared.base);
    let mut channel = match tokio::time::timeout(
        Duration::from_secs(HANDSHAKE_SECS),
        dn_sync_engine::node_pairing::accept(stream, keys),
    )
    .await
    {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            eprintln!("dn node: refused {peer}: {e}");
            return;
        }
        Err(_) => {
            eprintln!("dn node: refused {peer}: no handshake within {HANDSHAKE_SECS} s");
            return;
        }
    };
    let checked = {
        let conn = lock(db);
        dn_sync_engine::node_pairing::authorize_member(&conn, &channel).inspect(|d| {
            if let Err(e) = DeviceList::mark_synced(&conn, d.id, dn_store::now_ms()) {
                eprintln!("dn node: couldn't record when {} last synced: {e}", d.id);
            }
        })
    };
    let device = match checked {
        Ok(d) => Some(d),
        Err(SyncError::UnknownDevice) => None,
        Err(e) => {
            eprintln!("dn node: refused {peer}: {e}");
            // The device proved its key in TLS: tell it why, so it stops trying.
            if matches!(e, SyncError::Removed) {
                let _ = channel.recv().await;
                let _ = channel
                    .send(&Message::Refused {
                        reason: "this device was removed from the Node".into(),
                    })
                    .await;
            }
            let _ = channel.close().await;
            return;
        }
    };
    let Some(device) = device else {
        if let Some(why) = base.licence.refusal() {
            eprintln!("dn node: refused pairing from {peer}: {why}");
            let _ = channel.close().await;
            return;
        }
        #[cfg(unix)]
        pair_device(channel, peer, shared).await;
        #[cfg(not(unix))]
        {
            eprintln!(
                "dn node: refused {peer}: not a paired device (pairing from the Node isn't \
                 available on Windows yet, #261)"
            );
            let _ = channel.close().await;
        }
        return;
    };
    // A checked member may send sync-sized frames.
    channel.allow_sync_frames();
    let cols = shared.records.collections();
    let sync = NodeSync {
        db,
        store: &*shared.secrets,
        group: &shared.group,
        me: &shared.keys,
        collections: &cols,
        peer_minor: channel.peer_minor(),
    };
    loop {
        // `None`: a whole message this Node can't read (from a newer device). It's answered
        // with this Node's version, and the channel stays open (minor 2).
        let message =
            match tokio::time::timeout(Duration::from_secs(IDLE_SECS), channel.recv()).await {
                Ok(Ok(m)) => Some(m),
                Ok(Err(SyncError::Protocol(transport::UNREADABLE))) => None,
                Ok(Err(SyncError::Io(_))) | Err(_) => break,
                Ok(Err(e)) => {
                    eprintln!("dn node: {} ({}): {e}", device.name, device.id);
                    break;
                }
            };
        // Checked again for every message: a device removed while connected is cut off
        // at its next request.
        if let Err(e) = dn_sync_engine::node_pairing::authorize_member(&lock(db), &channel) {
            eprintln!("dn node: disconnected {} ({}): {e}", device.name, device.id);
            break;
        }
        let Some(message) = message else {
            eprintln!(
                "dn node: {} ({}) sent a message this Node can't read; answered with its \
                 version",
                device.name, device.id
            );
            if let Err(e) = channel.send(&node_wire::unreadable_refusal()).await {
                eprintln!("dn node: {} ({}): {e}", device.name, device.id);
                break;
            }
            continue;
        };
        let reply = match message {
            Message::Done => break,
            m if NodeSync::handles(&m) && base.licence.refusal().is_some() => Message::Refused {
                reason: base.licence.refusal().unwrap_or_default(),
            },
            m if NodeSync::handles(&m) => {
                match sync.answer(device.id, m, dn_store::now_ms() as u64) {
                    Ok(reply) => reply,
                    Err(e) => {
                        eprintln!(
                            "dn node: sync with {} ({}) refused: {e}",
                            device.name, device.id
                        );
                        Message::Refused {
                            reason: e.to_string(),
                        }
                    }
                }
            }
            Message::StatusRequest => match status(base, db) {
                Ok(s) => Message::Status(s),
                Err(e) => {
                    eprintln!("dn node: status failed: {e}");
                    break;
                }
            },
            Message::DevicesRequest => match devices(db, &device) {
                Ok(devices) => Message::Devices { devices },
                Err(e) => {
                    eprintln!("dn node: device list failed: {e}");
                    break;
                }
            },
            Message::RemoveDevice { id } => remove_device(shared, &device, &id),
            m @ (Message::PairStart { .. }
            | Message::PairStatus
            | Message::PairAnswer { .. }
            | Message::PairCancel) => app_pairing::handle(shared, &device, m).await,
            Message::AddonsRequest => addon_messages::list(shared),
            Message::AddonConsent { message, signature } => {
                addon_messages::apply(shared, &device, &message, &signature)
            }
            Message::ActivityRequest { after, limit } => {
                activity_messages::page(shared, after, limit)
            }
            Message::ActivityDrop { age_ms } => {
                activity_messages::drop_before(shared, &device, age_ms)
            }
            Message::ConnectServersRequest => connect_messages::list(shared),
            Message::ConnectServer { message, signature } => {
                connect_messages::add(shared, &device, &message, &signature)
            }
            Message::ConnectRemove { message, signature } => {
                connect_messages::remove(shared, &device, &message, &signature).await
            }
            Message::ConnectSigninStart { message, signature } => {
                connect_signin::start(shared, &device, &message, &signature).await
            }
            Message::ConnectCallback {
                message,
                signature,
                enc,
                ciphertext,
            } => {
                connect_signin::callback(shared, &device, &message, &signature, &enc, &ciphertext)
                    .await
            }
            Message::HeldAnswer { message, signature } => {
                held_messages::apply(shared, &device, &message, &signature)
            }
            Message::SetPaused { message, signature } => {
                addon_messages::set_paused(shared, &device, &message, &signature)
            }
            Message::HeldRequest => match held_items(db) {
                Ok(items) => Message::Held { items },
                Err(e) => {
                    eprintln!("dn node: reading held calls failed: {e}");
                    Message::Refused {
                        reason: "The Node couldn't read what's waiting. Try again.".into(),
                    }
                }
            },
            _ => {
                eprintln!(
                    "dn node: {} ({}) sent a message this Node doesn't expect",
                    device.name, device.id
                );
                break;
            }
        };
        if let Err(e) = channel.send(&reply).await {
            eprintln!("dn node: {} ({}): {e}", device.name, device.id);
            break;
        }
    }
    let _ = channel.close().await;
}

/// A device that isn't paired: it may join only while `dn node pair` has a code open.
#[cfg(unix)]
async fn pair_device(
    mut channel: transport::Channel<TcpStream>,
    peer: SocketAddr,
    shared: &Shared,
) {
    let (keys, db, pairing) = (&*shared.keys, &*shared.db, &shared.pairing);
    let taken = {
        let mut slot = pairing.lock().await;
        slot.as_mut()
            .and_then(|p| p.offer.take().map(|o| (o, p.joining.clone(), p.id)))
    };
    let Some((mut offer, joining_tx, pairing_id)) = taken else {
        eprintln!("dn node: refused {peer}: not a paired device, and no pairing is open");
        let _ = channel.close().await;
        return;
    };
    let request = tokio::time::timeout(
        Duration::from_secs(JOIN_SECS),
        dn_sync_engine::node_pairing::read_join(db, &mut channel, &mut offer, || now_secs() as u64),
    )
    .await
    .unwrap_or(Err(SyncError::Protocol("no pairing request in time")));
    let request = match request {
        Ok(r) => r,
        Err(e) => {
            eprintln!("dn node: pairing from {peer} refused: {e}");
            // Wrong proofs and late or bad requests count against the offer; it goes back
            // only into the same pairing, and only while that pairing is still open.
            if matches!(
                e,
                SyncError::WrongProof | SyncError::Protocol(_) | SyncError::BadName
            ) && let Some(p) = pairing.lock().await.as_mut()
                && p.id == pairing_id
                && p.offer.is_none()
            {
                p.offer = Some(offer);
            }
            return;
        }
    };
    let (answer_tx, answer_rx) = tokio::sync::oneshot::channel();
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    // Room under the licence for this kind of device, before the person is asked to compare
    // anything. A licence whose limits can't be read refuses too: the device isn't added.
    let class = device_limits::Class::of(request.kind);
    let room_now = match control::NodeOps::pairing_room(shared) {
        Ok(room) => Ok(room),
        Err(e) => Err(control::Failure::Other(e)),
    };
    let refused = match &room_now {
        Ok(room) => room.check(class).err().map(control::Failure::Full),
        Err(failure) => Some(failure.clone()),
    };
    if let Some(failure) = &refused {
        eprintln!("dn node: pairing from {peer} refused: {failure:?}");
    }
    let recheck = || match control::NodeOps::pairing_room(shared) {
        Ok(room) => room.check(class).map_err(control::Failure::Full),
        Err(e) => Err(control::Failure::Other(e)),
    };
    let asked = joining_tx
        .send(control::Joining {
            name: request.name.clone(),
            kind: request.kind,
            numbers: request.numbers,
            refused,
            answer: answer_tx,
            result: result_rx,
        })
        .await
        .is_ok();
    // No time limit: the person is comparing the numbers. Closing `dn node pair` answers no.
    let mut accepted = asked && answer_rx.await.unwrap_or(false);
    // Checked again where the device is added: another pairing may have filled the room while
    // the person compared the numbers.
    let mut not_added = None;
    if accepted && let Err(why) = recheck() {
        eprintln!("dn node: pairing from {peer} refused: {why:?}");
        accepted = false;
        not_added = Some(why);
    }
    let outcome = finish_add(
        shared,
        db,
        &mut channel,
        &request,
        keys.id(),
        accepted,
        not_added,
        Duration::from_secs(ADD_SECS),
    )
    .await;
    if let Ok(name) = &outcome {
        eprintln!("dn node: paired {name}");
    }
    let _ = result_tx.send(outcome);
    let _ = channel.close().await;
}

/// Adds the device the person said yes to and tells it, within `limit`. A device that has gone
/// silent (it stopped reading, or the add can't finish) ends the pairing as failed instead of
/// leaving it open: a device listed by then is taken off the list again, as for any failed add.
#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
async fn finish_add<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    ops: &dyn control::NodeOps,
    db: &Mutex<Connection>,
    channel: &mut transport::Channel<S>,
    request: &dn_sync_engine::node_pairing::JoinRequest,
    node: dn_sync::DeviceId,
    accepted: bool,
    not_added: Option<control::Failure>,
    limit: Duration,
) -> Result<String, control::Failure> {
    let add = async {
        let finished = dn_sync_engine::node_pairing::finish_join(
            db,
            channel,
            request,
            Some(node),
            accepted,
            dn_store::now_ms(),
        )
        .await;
        match finished {
            Ok(Some(device)) => {
                // The device joins the group: the chain gives it every epoch's key.
                ops.add_to_group(&device)
                    .map(|()| device.name)
                    .map_err(control::Failure::Other)
            }
            Ok(None) => {
                Err(not_added.unwrap_or_else(|| control::Failure::Other("declined".to_owned())))
            }
            Err(e) => Err(control::Failure::Other(format!(
                "couldn't add the device: {e}"
            ))),
        }
    };
    match tokio::time::timeout(limit, add).await {
        Ok(outcome) => outcome,
        Err(_) => {
            let listed = DeviceList::by_signing_key(
                &db.lock().unwrap_or_else(|p| p.into_inner()),
                &request.identity.ed25519,
            );
            if let Ok(Some(d)) = listed
                && d.is_member()
            {
                ops.undo_pairing(d.id);
            }
            Err(control::Failure::Other(format!(
                "{} didn't answer in {} seconds, so it wasn't added. Pair it again",
                request.name,
                limit.as_secs()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_plugin_api::{BoxFuture, PluginError};
    use dn_sync::identity::PublicIdentity;
    use std::path::PathBuf;

    #[test]
    fn an_identity_under_the_desktops_service_is_taken_only_when_its_this_nodes() {
        use dn_secrets::MemoryStore;
        let id = dn_sync::identity::secret_id();
        let db = || {
            dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap()
        };

        // A new Node (no Node in its database) doesn't read the desktop's service at all.
        struct NoReads;
        impl SecretStore for NoReads {
            fn get(
                &self,
                _: &dn_secrets::SecretId,
            ) -> Result<Option<dn_secrets::Secret>, dn_secrets::SecretError> {
                panic!("the desktop's service was read")
            }
            fn set(
                &self,
                _: &dn_secrets::SecretId,
                _: &dn_secrets::Secret,
            ) -> Result<(), dn_secrets::SecretError> {
                panic!("the desktop's service was written")
            }
            fn delete(&self, _: &dn_secrets::SecretId) -> Result<bool, dn_secrets::SecretError> {
                panic!("the desktop's service was written")
            }
        }
        legacy_identity(&MemoryStore::new(), &NoReads, &db()).unwrap();

        // A restored or copied database, with the desktop's identity under the old service:
        // the Node doesn't become the desktop.
        let conn = db();
        let node = DeviceKeys::generate().unwrap();
        DeviceList::add(&conn, &node.public(), "Node", DeviceKind::Node, None, 1).unwrap();
        let desktop = MemoryStore::new();
        DeviceKeys::load_or_create(&desktop).unwrap();
        let store = MemoryStore::new();
        legacy_identity(&store, &desktop, &conn).unwrap();
        assert_eq!(store.get(&id).unwrap(), None);
        assert_eq!(
            store.get(&server::legacy_keys_on()).unwrap(),
            None,
            "nothing moves"
        );
        // Nor when the database lists that identity as a desktop.
        let as_desktop = DeviceKeys::load_or_create(&desktop).unwrap();
        DeviceList::add(
            &conn,
            &as_desktop.public(),
            "Mac",
            DeviceKind::Desktop,
            None,
            1,
        )
        .unwrap();
        legacy_identity(&store, &desktop, &conn).unwrap();
        assert_eq!(store.get(&id).unwrap(), None);

        // A Node from before: its own identity is copied, and the old entry stays.
        let conn = db();
        let old = MemoryStore::new();
        let keys = DeviceKeys::load_or_create(&old).unwrap();
        DeviceList::add(&conn, &keys.public(), "Node", DeviceKind::Node, None, 1).unwrap();
        legacy_identity(&store, &old, &conn).unwrap();
        assert_eq!(store.get(&id).unwrap(), old.get(&id).unwrap());
        assert_eq!(
            DeviceKeys::load_or_create(&store).unwrap().id(),
            keys.id(),
            "the same device"
        );

        // With it, the Node's other keys move.
        assert!(store.get(&server::legacy_keys_on()).unwrap().is_some());
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "dn-node-{tag}-{}-{}",
                std::process::id(),
                dn_store::now_ms()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    fn init(dir: &Path, secrets: SecretsConfig) {
        init_unlicensed(dir, secrets.clone());
        add_licence(dir, &secrets, &licence::test_key::pro());
    }

    /// A Node folder with no licence yet.
    fn init_unlicensed(dir: &Path, secrets: SecretsConfig) {
        NodeConfig::new(
            "Home server".into(),
            "127.0.0.1:0".parse().unwrap(),
            secrets,
            "Europe/Berlin".into(),
        )
        .unwrap()
        .create(dir)
        .unwrap();
    }

    /// Puts a licence file in the Node's secret store, with the time seen, as
    /// `dn node licence add` does (without its checks, so ended licences can be put there).
    fn add_licence(dir: &Path, secrets: &SecretsConfig, text: &str) {
        let store = server::open(&secrets.choice(), dir, &no_env).unwrap();
        store
            .set(
                &licence::licence_id(),
                &dn_secrets::Secret::new(text.to_owned()),
            )
            .unwrap();
        store
            .set(
                &licence::seen_id(),
                &dn_secrets::Secret::new(now_secs().to_string()),
            )
            .unwrap();
    }

    struct Tool;

    impl dn_plugin_api::ToolHandler for Tool {
        fn call<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
            _: dn_plugin_api::ToolInput,
        ) -> BoxFuture<'a, Result<dn_plugin_api::ToolResult, PluginError>> {
            Box::pin(async { Ok(dn_plugin_api::ToolResult::text("ok")) })
        }
    }

    /// An add-on with one tool, `look`.
    struct Addon(dn_plugin_api::PluginManifest);

    impl Plugin for Addon {
        fn manifest(&self) -> &dn_plugin_api::PluginManifest {
            &self.0
        }
        fn register(&self, r: &mut dn_plugin_api::Registrar) -> Result<(), PluginError> {
            r.tool(
                dn_plugin_api::ToolDecl::new(
                    "look",
                    "Look",
                    "Looks",
                    serde_json::json!({"type": "object"}),
                    dn_plugin_api::RiskTier::Read,
                ),
                Arc::new(Tool),
            )?;
            Ok(())
        }
        fn forget_conversation<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
            _: dn_core::Id,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
        fn delete_all<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn addon(id: &str) -> Arc<dyn Plugin> {
        Arc::new(Addon(dn_plugin_api::PluginManifest::new(
            dn_plugin_api::PluginId::new(id).unwrap(),
            id,
            "1.0.0",
        )))
    }

    /// `dn node run` loads its build's add-ons with the app's checks (`dn_addon_consent::load`):
    /// a loaded one's tool is claimed in the Node's database; one whose id overlaps is
    /// refused, and the Node starts anyway. Expired consent nonces are deleted at start.
    #[tokio::test]
    async fn the_node_loads_its_builds_add_ons_with_the_apps_checks() {
        let dir = TempDir::new("addons");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let node = Node::start_with_addons(&dir.0, Vec::new(), &no_env, vec![addon("diary")])
            .await
            .unwrap();
        {
            let conn = lock(&node.db);
            assert_eq!(
                dn_addons::store::owner(&conn, dn_addons::store::Owned::Tool, "plugin.diary.look")
                    .unwrap()
                    .as_deref(),
                Some("diary")
            );
            // A consent nonce past its expiry, to be cleared at the next start.
            conn.execute(
                "INSERT INTO sync_signed_nonces (signer, nonce, recorded_at, expires_at)
                 VALUES ('aa', x'00', 0, 1)",
                [],
            )
            .unwrap();
        }
        drop(node);
        let node = Node::start_with_addons(
            &dir.0,
            Vec::new(),
            &no_env,
            vec![addon("diary"), addon("diary.more")],
        )
        .await
        .unwrap();
        let left: i64 = lock(&node.db)
            .query_row("SELECT COUNT(*) FROM sync_signed_nonces", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "expired nonces are deleted at start");
        drop(node);
    }

    /// A Node killed after listing a device and before adding it to the group (#653) heals at
    /// the next start: the listed device gets its place in the group, so it can sync.
    #[tokio::test]
    async fn a_device_listed_but_not_in_the_group_is_added_at_the_next_start() {
        let dir = TempDir::new("lng");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        drop(started(&dir.0).await);
        let phone = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &phone.public(), "Phone");

        let node = started(&dir.0).await;
        let group = lock_group(&node.group);
        assert!(
            group
                .chain()
                .member(phone.id())
                .is_some_and(|m| m.removed.is_none())
        );
    }

    async fn started(dir: &Path) -> Node {
        Node::start(dir, Vec::new(), &no_env).await.unwrap()
    }

    fn add_device(dir: &Path, keys: &PublicIdentity, name: &str) {
        let conn = dn_store::open(
            &dir.join(config::DATABASE_FILE),
            &[
                MigrationSet::new("sync", dn_sync::migrations()),
                MigrationSet::new("jobs", dn_jobs::migrations()),
            ],
        )
        .unwrap();
        DeviceList::add(&conn, keys, name, DeviceKind::Desktop, None, 1).unwrap();
    }

    async fn ask_status(
        addr: SocketAddr,
        keys: &DeviceKeys,
        node: &[u8; 32],
    ) -> Result<Message, SyncError> {
        let stream = TcpStream::connect(addr).await.unwrap();
        let mut ch = transport::connect(stream, keys, node).await?;
        ch.send(&Message::StatusRequest).await?;
        ch.recv().await
    }

    /// A device the person accepted that then stops answering (its side no longer takes what
    /// the Node writes): the add ends with a failure inside its limit, and the device isn't
    /// left on the list.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_device_that_accepts_and_goes_silent_ends_the_add_as_failed() {
        use dn_sync::pairing::PairingLink;
        use dn_sync_engine::node_pairing::PairingOffer;
        use std::pin::Pin;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::task::{Context, Poll};
        use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf, duplex};

        /// A stream that stops taking writes once `silent` is set.
        struct Stall(DuplexStream, Arc<AtomicBool>);
        impl AsyncRead for Stall {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &mut ReadBuf<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.0).poll_read(cx, buf)
            }
        }
        impl AsyncWrite for Stall {
            fn poll_write(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<std::io::Result<usize>> {
                if self.1.load(Ordering::SeqCst) {
                    return Poll::Pending;
                }
                Pin::new(&mut self.0).poll_write(cx, buf)
            }
            fn poll_flush(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                if self.1.load(Ordering::SeqCst) {
                    return Poll::Pending;
                }
                Pin::new(&mut self.0).poll_flush(cx)
            }
            fn poll_shutdown(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<std::io::Result<()>> {
                Pin::new(&mut self.0).poll_shutdown(cx)
            }
        }

        struct Ops {
            db: Arc<Mutex<Connection>>,
            undone: Mutex<Vec<dn_sync::DeviceId>>,
        }
        impl control::NodeOps for Ops {
            fn devices(&self) -> Result<Vec<control::DeviceRow>, String> {
                unimplemented!()
            }
            fn remove(&self, _: &str) -> Result<String, String> {
                unimplemented!()
            }
            fn node_keys(&self) -> Arc<DeviceKeys> {
                unimplemented!()
            }
            fn node_db(&self) -> Arc<Mutex<Connection>> {
                unimplemented!()
            }
            fn add_to_group(&self, _: &dn_sync::devices::Device) -> Result<(), String> {
                Ok(())
            }
            fn add_licence(&self, _: &str) -> Result<String, String> {
                unimplemented!()
            }
            fn pairing_refused(&self) -> Option<String> {
                None
            }
            fn pairing_room(&self) -> Result<device_limits::Room, String> {
                unimplemented!()
            }
            fn refresh_licence(&self) {}
            fn undo_pairing(&self, id: dn_sync::DeviceId) {
                self.undone.lock().unwrap().push(id);
                let _ = DeviceList::remove(&self.db.lock().unwrap(), id, dn_store::now_ms());
            }
        }

        let now = now_secs() as u64;
        let db = Arc::new(Mutex::new(
            dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())]).unwrap(),
        ));
        let node = DeviceKeys::generate().unwrap();
        let phone = DeviceKeys::generate().unwrap();
        let mut offer = PairingOffer::new("127.0.0.1:7443", node.public(), now).unwrap();
        let link = PairingLink::parse(&offer.link().to_url(), now).unwrap();
        let silent = Arc::new(AtomicBool::new(false));
        let (a, b) = duplex(256 * 1024);
        let node_side = async {
            let mut ch = dn_sync_engine::node_pairing::accept(Stall(b, silent.clone()), &node)
                .await
                .unwrap();
            let request =
                dn_sync_engine::node_pairing::read_join(&db, &mut ch, &mut offer, || now + 1)
                    .await
                    .unwrap();
            // The person said yes; from here the device takes nothing more.
            silent.store(true, Ordering::SeqCst);
            (ch, request)
        };
        let device_side = async {
            dn_sync::transport::join(a, &phone, &link, "Phone", DeviceKind::Phone)
                .await
                .unwrap()
        };
        let ((mut ch, request), _pending) = tokio::join!(node_side, device_side);
        let ops = Ops {
            db: db.clone(),
            undone: Mutex::new(vec![]),
        };
        let started = std::time::Instant::now();
        let outcome = finish_add(
            &ops,
            &db,
            &mut ch,
            &request,
            node.id(),
            true,
            None,
            Duration::from_millis(300),
        )
        .await;
        assert!(started.elapsed() < Duration::from_secs(10));
        let Err(control::Failure::Other(why)) = outcome else {
            panic!("the add must fail: {outcome:?}");
        };
        assert!(why.contains("Phone"), "{why}");
        assert_eq!(
            ops.undone.lock().unwrap().len(),
            1,
            "the listed device is taken off again"
        );
        assert!(DeviceList::members(&db.lock().unwrap()).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_paired_device_gets_the_status_and_others_are_refused() {
        let dir = TempDir::new("status");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        // First start creates the Node's keys and lists it; the store keeps them.
        let node_key = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            DeviceList::members(&conn).unwrap()[0].keys.ed25519
        };
        let laptop = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &laptop.public(), "MacBook Pro");

        let node = started(&dir.0).await;
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let Message::Status(s) = ask_status(addr, &laptop, &node_key).await.unwrap() else {
            panic!("expected the status");
        };
        assert_eq!(s.name, "Home server");
        assert_eq!(s.secret_store, "insecure_plaintext");
        assert!(!s.protected_at_rest);
        assert_eq!(s.devices, 2);

        // A stranger completes TLS but is refused right after.
        let stranger = DeviceKeys::generate().unwrap();
        assert!(ask_status(addr, &stranger, &node_key).await.is_err());

        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    /// ADR-0019 (read-only): a paired device reads the held calls, with their exact
    /// arguments; a stranger can't.
    #[tokio::test]
    async fn a_paired_device_reads_what_is_waiting() {
        let dir = TempDir::new("held");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let node_key = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            dn_jobs::held::hold(
                &conn,
                &dn_jobs::held::HoldRequest {
                    job: dn_jobs::JobKey::new(
                        dn_plugin_api::PluginId::new("brief").unwrap(),
                        "morning",
                    ),
                    run: dn_core::Id::new(),
                    tool: "plugin.brief.send_mail".into(),
                    arguments: serde_json::json!({"to": ["ana@example.com"], "subject": "Today"}),
                    summary: "Send an email to 1 person".into(),
                },
                None,
                now_secs(),
            )
            .unwrap();
            DeviceList::members(&conn).unwrap()[0].keys.ed25519
        };
        let phone = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &phone.public(), "Work phone");
        let node = started(&dir.0).await;
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let replies = request(addr, &phone, &node_key, &[Message::HeldRequest])
            .await
            .unwrap();
        let Message::Held { items } = &replies[0] else {
            panic!("expected the held calls, got {replies:?}");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].plugin, "brief");
        assert_eq!(items[0].job, "morning");
        assert_eq!(items[0].summary, "Send an email to 1 person");
        assert!(items[0].arguments.contains("ana@example.com"));
        assert_eq!(items[0].arguments_sha256.len(), 64);

        let stranger = DeviceKeys::generate().unwrap();
        assert!(
            request(addr, &stranger, &node_key, &[Message::HeldRequest])
                .await
                .is_err()
        );
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    /// #940: a paired device reads the Node's own activity rows page by page (never a
    /// Sensitive call's text, never a copy of another device's row), and can have them
    /// dropped; a stranger can't.
    #[tokio::test]
    async fn a_paired_device_reads_and_drops_the_nodes_activity() {
        use dn_tools::activity::{Approval, NewEntry, Outcome, Who};
        let dir = TempDir::new("activity");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let entry = |title: &str, risk| NewEntry {
            capability_id: format!("mcp.s.{title}"),
            title: title.into(),
            server_id: "s".into(),
            risk: Some(risk),
            who: Who::Addon {
                id: "brief".into(),
                name: "Brief".into(),
                job: Some("morning".into()),
            },
            approval: Some(Approval::Held),
            outcome: Outcome::Done,
            reason: None,
            arguments: serde_json::json!({"q": title}),
            origins: Default::default(),
            via_device: Some("Work laptop".into()),
            ledger_key: None,
            output: None,
        };
        let node_key = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            let now = dn_store::now_ms();
            // `keep_full_text` on: the Node keeps a Sensitive call's text, and still never sends it.
            dn_tools::activity::set_keep_full_text(&conn, true).unwrap();
            for (i, (t, risk)) in [
                ("one", dn_core::capability::RiskTier::Read),
                ("two", dn_core::capability::RiskTier::Sensitive),
                ("three", dn_core::capability::RiskTier::LowWrite),
            ]
            .into_iter()
            .enumerate()
            {
                dn_tools::activity::record(&conn, &entry(t, risk), now + i as i64, Some("k"))
                    .unwrap();
            }
            // A copy of another device's row, which the Node doesn't send on.
            conn.execute(
                "UPDATE tool_activity SET source = 'other' WHERE title = 'three'",
                [],
            )
            .unwrap();
            DeviceList::members(&conn).unwrap()[0].keys.ed25519
        };
        let phone = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &phone.public(), "Work phone");
        let node = started(&dir.0).await;
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let ask = |after: i64, limit: u32| Message::ActivityRequest { after, limit };
        let replies = request(addr, &phone, &node_key, &[ask(0, 1), ask(0, 100)])
            .await
            .unwrap();
        let Message::Activity { rows, more, .. } = &replies[0] else {
            panic!("expected activity, got {replies:?}");
        };
        assert_eq!(
            (rows.len(), *more),
            (1, true),
            "a page of one, more waiting"
        );
        assert_eq!(rows[0].title, "one");
        assert_eq!(rows[0].via_device.as_deref(), Some("Work laptop"));
        let Message::Activity { rows, more, .. } = &replies[1] else {
            panic!("expected activity, got {replies:?}");
        };
        assert_eq!(
            rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert!(!more);
        assert!(rows[0].arguments.is_some());
        assert!(
            rows[1].arguments.is_none(),
            "a Sensitive call's text isn't sent"
        );
        assert!(rows[1].fingerprint.is_some());
        let next = rows[0].id;
        let replies = request(addr, &phone, &node_key, &[ask(next, 100)])
            .await
            .unwrap();
        let Message::Activity { rows, .. } = &replies[0] else {
            panic!("expected activity, got {replies:?}");
        };
        assert_eq!(rows.len(), 1, "only what is after the cursor");

        let stranger = DeviceKeys::generate().unwrap();
        assert!(
            request(addr, &stranger, &node_key, &[ask(0, 10)])
                .await
                .is_err()
        );
        assert!(
            request(
                addr,
                &stranger,
                &node_key,
                &[Message::ActivityDrop { age_ms: 0 }]
            )
            .await
            .is_err()
        );

        // A Delete a century ago: nothing goes (rows after it stay).
        let replies = request(
            addr,
            &phone,
            &node_key,
            &[
                Message::ActivityDrop {
                    age_ms: 100 * 365 * 24 * 3600 * 1000,
                },
                ask(0, 10),
            ],
        )
        .await
        .unwrap();
        assert_eq!(
            replies[0],
            Message::ActivityDropped {
                removed: 0,
                up_to_id: 0
            }
        );
        let Message::Activity { rows, .. } = &replies[1] else {
            panic!("expected activity, got {replies:?}");
        };
        assert_eq!(rows.len(), 2);
        let replies = request(
            addr,
            &phone,
            &node_key,
            &[Message::ActivityDrop { age_ms: 0 }, ask(0, 10)],
        )
        .await
        .unwrap();
        let Message::ActivityDropped { removed, up_to_id } = &replies[0] else {
            panic!("expected a drop answer, got {replies:?}");
        };
        assert_eq!(*removed, 3);
        assert!(*up_to_id > 0, "the highest dropped id comes back");
        let Message::Activity { rows, more, .. } = &replies[1] else {
            panic!("expected activity, got {replies:?}");
        };
        assert!(rows.is_empty() && !more);
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    /// Connect servers (protocol minor 6, design note "Connect on the Node"): a paired
    /// desktop adds one from the signed catalogue, the Node lists it, and a change must name
    /// the revision it replaces.
    #[tokio::test]
    async fn a_desktop_adds_and_removes_a_connect_server() {
        use dn_connect::remove::RemoveBody;
        use dn_connect::server::ServerBody;
        let dir = TempDir::new("connect");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let (node_id, node_key, node_pub) = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            let m = &DeviceList::members(&conn).unwrap()[0];
            (m.id, m.keys.ed25519, m.keys)
        };
        let laptop = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &laptop.public(), "Laptop");
        let node = started(&dir.0).await;
        let addr = node.local_addr().unwrap();
        let secrets = Arc::clone(&node.secrets);
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        // The catalogue as the desktop app ships it, with the owner's signature.
        let catalogue = include_str!("../../../../apps/desktop/connect/catalogue.json");
        let sig = include_str!("../../../../apps/desktop/connect/catalogue.json.sig").trim();
        let server = |nonce: u8, replaces: Option<[u8; 16]>, sig: &str| {
            let (m, s) = ServerBody {
                node: node_id,
                signer: laptop.id(),
                signed_at: dn_store::now_ms() - 1_000,
                nonce: [nonce; 16],
                replaces,
                catalogue: catalogue.into(),
                catalogue_sig: sig.into(),
                entry: "linear".into(),
                client_id: None,
                tools_off: vec!["delete_issue".into()],
            }
            .sign(&laptop)
            .unwrap();
            Message::ConnectServer {
                message: dn_sync::b64::encode(&m),
                signature: dn_sync::b64::encode(&s),
            }
        };
        let remove = |nonce: u8, replaces: Option<[u8; 16]>| {
            let (m, s) = RemoveBody {
                node: node_id,
                signer: laptop.id(),
                signed_at: dn_store::now_ms() - 1_000,
                nonce: [nonce; 16],
                replaces,
                server: "linear".into(),
            }
            .sign(&laptop)
            .unwrap();
            Message::ConnectRemove {
                message: dn_sync::b64::encode(&m),
                signature: dn_sync::b64::encode(&s),
            }
        };
        let outcome = |m: &Message| match m {
            Message::ConnectApplied {
                server, revision, ..
            } => {
                format!("applied:{server}:{}", revision.clone().unwrap_or_default())
            }
            Message::ConnectRefused { reason, .. } => format!("refused:{reason}"),
            other => panic!("unexpected {other:?}"),
        };
        let revision = |n: u8| dn_connect::hex(&[n; 16]);
        let ask = |m: Message| send_one(addr, &laptop, &node_key, m);

        // A signature that isn't the owner's is refused; the real one adds the server.
        let forged = "ab".repeat(64);
        assert_eq!(
            outcome(&ask(server(1, None, &forged)).await),
            "refused:catalogue_signature"
        );
        assert_eq!(
            outcome(&ask(server(2, None, sig)).await),
            format!("applied:linear:{}", revision(2))
        );
        let Message::ConnectServers { servers } = ask(Message::ConnectServersRequest).await else {
            panic!("expected the servers");
        };
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].server, "linear");
        assert_eq!(servers[0].revision, revision(2));
        assert_eq!(servers[0].tools_off, vec!["delete_issue"]);
        // Added, not signed in yet: the desktop shows "Needs sign-in".
        assert!(!servers[0].signed_in);
        assert_eq!(servers[0].signer, laptop.id().to_hex());
        // A change that doesn't name the revision is refused; naming it replaces the server.
        assert_eq!(
            outcome(&ask(server(3, None, sig)).await),
            "refused:superseded"
        );
        assert_eq!(
            outcome(&ask(server(4, Some([2; 16]), sig)).await),
            format!("applied:linear:{}", revision(4))
        );
        // The Node's own sign-in: a start for a server it doesn't have, and a callback for a
        // sign-in it never started, are refused; neither reaches the service.
        let start = |nonce: u8, server: &str| {
            let (m, s) = dn_connect::signin::SigninBody {
                node: node_id,
                signer: laptop.id(),
                signed_at: dn_store::now_ms() - 1_000,
                nonce: [nonce; 16],
                server: server.into(),
                redirect_uri: "http://127.0.0.1:54321/callback".into(),
            }
            .sign(&laptop)
            .unwrap();
            Message::ConnectSigninStart {
                message: dn_sync::b64::encode(&m),
                signature: dn_sync::b64::encode(&s),
            }
        };
        assert_eq!(
            outcome(&ask(start(10, "github")).await),
            "refused:unknown_server"
        );
        let callback = |nonce: u8| {
            let id = [8u8; 16];
            let sealed = dn_connect::signin::seal_callback(
                &node_pub,
                &id,
                "http://127.0.0.1:54321/callback?code=c&state=s",
            )
            .unwrap();
            let (m, s) = dn_connect::signin::CallbackBody {
                node: node_id,
                signer: laptop.id(),
                signed_at: dn_store::now_ms() - 1_000,
                nonce: [nonce; 16],
                server: "linear".into(),
                signin_id: id,
                sealed_sha256: dn_connect::signin::sealed_sha256(&sealed),
            }
            .sign(&laptop)
            .unwrap();
            Message::ConnectCallback {
                message: dn_sync::b64::encode(&m),
                signature: dn_sync::b64::encode(&s),
                enc: dn_sync::b64::encode(&sealed.enc),
                ciphertext: dn_sync::b64::encode(&sealed.ciphertext),
            }
        };
        assert_eq!(outcome(&ask(callback(11)).await), "refused:wrong_signin");
        // That refusal spent nothing it shouldn't: the same message is judged the same way
        // (the nonce went back with the transaction).
        assert_eq!(outcome(&ask(callback(11)).await), "refused:wrong_signin");
        // A removal names the revision too, and a second removal finds nothing.
        assert_eq!(
            outcome(&ask(remove(5, Some([2; 16]))).await),
            "refused:superseded"
        );
        // A stored sign-in the Node can't cancel at the service (here: unreadable, so no
        // request is even made) doesn't keep the server: it is removed, the tokens are
        // deleted, and the person is told to remove Almend's access themselves.
        secrets
            .set(
                &dn_secrets::SecretId::mcp(dn_connect::oauth_secret_id("linear")),
                &dn_secrets::Secret::new("not json"),
            )
            .unwrap();
        let Message::ConnectApplied {
            server, warning, ..
        } = ask(remove(6, Some([4; 16]))).await
        else {
            panic!("expected the removal to apply");
        };
        assert_eq!(server, "linear");
        assert!(
            warning
                .as_deref()
                .is_some_and(|w| w.contains("couldn't cancel this sign-in at")
                    && w.contains("account settings")),
            "{warning:?}"
        );
        assert_eq!(
            secrets
                .get(&dn_secrets::SecretId::mcp(dn_connect::oauth_secret_id(
                    "linear"
                )))
                .unwrap(),
            None
        );
        assert_eq!(
            outcome(&ask(remove(7, None)).await),
            "refused:unknown_server"
        );
        let Message::ConnectServers { servers } = ask(Message::ConnectServersRequest).await else {
            panic!("expected the servers");
        };
        assert!(servers.is_empty());
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    /// A removal that names an old revision is refused before anything is ended: the tokens of
    /// the server in force stay where they are.
    #[tokio::test]
    async fn a_stale_removal_leaves_the_tokens_in_place() {
        use dn_connect::remove::RemoveBody;
        use dn_connect::server::ServerBody;
        let dir = TempDir::new("connect-stale");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let (node_id, node_key) = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            let m = &DeviceList::members(&conn).unwrap()[0];
            (m.id, m.keys.ed25519)
        };
        let laptop = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &laptop.public(), "Laptop");
        let node = started(&dir.0).await;
        let addr = node.local_addr().unwrap();
        let secrets = node.secrets.clone();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));
        let ask = |m: Message| send_one(addr, &laptop, &node_key, m);
        let reason = |m: &Message| match m {
            Message::ConnectApplied { .. } => "applied".to_owned(),
            Message::ConnectRefused { reason, .. } => reason.clone(),
            other => panic!("unexpected {other:?}"),
        };

        let catalogue = include_str!("../../../../apps/desktop/connect/catalogue.json");
        let sig = include_str!("../../../../apps/desktop/connect/catalogue.json.sig").trim();
        let (m, s) = ServerBody {
            node: node_id,
            signer: laptop.id(),
            signed_at: dn_store::now_ms() - 1_000,
            nonce: [2; 16],
            replaces: None,
            catalogue: catalogue.into(),
            catalogue_sig: sig.into(),
            entry: "linear".into(),
            client_id: None,
            tools_off: Vec::new(),
        }
        .sign(&laptop)
        .unwrap();
        let added = ask(Message::ConnectServer {
            message: dn_sync::b64::encode(&m),
            signature: dn_sync::b64::encode(&s),
        })
        .await;
        assert_eq!(reason(&added), "applied");

        let token = dn_secrets::SecretId::mcp(dn_connect::oauth_secret_id("linear"));
        secrets
            .set(&token, &dn_secrets::Secret::new("a-token"))
            .unwrap();
        for (nonce, replaces) in [(5u8, None), (6, Some([9; 16]))] {
            let (m, s) = RemoveBody {
                node: node_id,
                signer: laptop.id(),
                signed_at: dn_store::now_ms() - 1_000,
                nonce: [nonce; 16],
                replaces,
                server: "linear".into(),
            }
            .sign(&laptop)
            .unwrap();
            let answer = ask(Message::ConnectRemove {
                message: dn_sync::b64::encode(&m),
                signature: dn_sync::b64::encode(&s),
            })
            .await;
            assert_eq!(reason(&answer), "superseded");
            assert!(
                secrets.get(&token).unwrap().is_some(),
                "the tokens survived a stale removal"
            );
        }
        let Message::ConnectServers { servers } = ask(Message::ConnectServersRequest).await else {
            panic!("expected the servers");
        };
        assert_eq!(servers.len(), 1);
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    /// One message to the Node as `keys`, and its one answer.
    async fn send_one(addr: SocketAddr, keys: &DeviceKeys, node: &[u8; 32], m: Message) -> Message {
        request(addr, keys, node, &[m]).await.unwrap().remove(0)
    }

    /// `dn-held-answer v1` (design note "Connect on the Node" §3a): a desktop's signed answer
    /// settles a held call once, and only for exactly what it showed.
    #[tokio::test]
    async fn a_desktop_answers_a_held_call_once() {
        use dn_sync_engine::held_answer::{AnswerBody, call_sha256};
        let dir = TempDir::new("held-answer");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let hold = |conn: &Connection, tool: &str, to: &str, expires_at: Option<i64>| {
            dn_jobs::held::hold(
                conn,
                &dn_jobs::held::HoldRequest {
                    job: dn_jobs::JobKey::new(
                        dn_plugin_api::PluginId::new("brief").unwrap(),
                        "morning",
                    ),
                    run: dn_core::Id::new(),
                    tool: tool.into(),
                    arguments: serde_json::json!({ "to": [to] }),
                    summary: "Send an email".into(),
                },
                expires_at,
                now_secs(),
            )
            .unwrap()
        };
        let (node_id, node_key, calls) = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            let m = &DeviceList::members(&conn).unwrap()[0];
            let calls: Vec<_> = [
                ("a", None),
                ("b", None),
                ("c", None),
                ("old", Some(now_secs() - 5)),
                ("race", None),
            ]
            .into_iter()
            .map(|(to, exp)| hold(&conn, "plugin.brief.send_mail", to, exp))
            .collect();
            (m.id, m.keys.ed25519, calls)
        };
        let (laptop, other, gone) = (
            DeviceKeys::generate().unwrap(),
            DeviceKeys::generate().unwrap(),
            DeviceKeys::generate().unwrap(),
        );
        add_device(&dir.0, &laptop.public(), "Laptop");
        add_device(&dir.0, &other.public(), "Other");
        add_device(&dir.0, &gone.public(), "Gone");
        {
            let conn = dn_store::open(
                &dir.0.join(config::DATABASE_FILE),
                &[
                    MigrationSet::new("sync", dn_sync::migrations()),
                    MigrationSet::new("jobs", dn_jobs::migrations()),
                ],
            )
            .unwrap();
            DeviceList::remove(&conn, gone.id(), dn_store::now_ms()).unwrap();
        }
        let node = started(&dir.0).await;
        let db = node.db.clone();
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let answer = |keys: &DeviceKeys,
                      call: &dn_jobs::held::HeldApproval,
                      nonce: u8,
                      allow: bool,
                      hash: Option<[u8; 32]>| {
            let id = call.id.to_string();
            let (message, signature) = AnswerBody {
                node: node_id,
                signer: keys.id(),
                signed_at: dn_store::now_ms() - 1_000,
                nonce: [nonce; 16],
                call_sha256: hash
                    .unwrap_or_else(|| call_sha256(&id, &call.tool, &call.arguments, &[])),
                approval: id,
                allow,
            }
            .sign(keys)
            .unwrap();
            Message::HeldAnswer {
                message: dn_sync::b64::encode(&message),
                signature: dn_sync::b64::encode(&signature),
            }
        };
        let outcome = |m: &Message| match m {
            Message::HeldAnswered { state } => state.clone(),
            Message::HeldAnswerRefused { reason, .. } => format!("refused:{reason}"),
            other => panic!("unexpected {other:?}"),
        };
        let state_of = |call: &dn_jobs::held::HeldApproval| {
            dn_jobs::held::get(&lock(&db), call.id).unwrap().state
        };

        // An allow settles it; the same message again, or another one for it, doesn't.
        let first = answer(&laptop, &calls[0], 1, true, None);
        assert_eq!(
            outcome(&send_one(addr, &laptop, &node_key, first.clone()).await),
            "approved"
        );
        assert_eq!(state_of(&calls[0]), dn_jobs::held::HeldState::Approved);
        assert_eq!(
            outcome(&send_one(addr, &laptop, &node_key, first).await),
            "refused:replayed"
        );
        assert_eq!(
            outcome(
                &send_one(
                    addr,
                    &other,
                    &node_key,
                    answer(&other, &calls[0], 2, true, None)
                )
                .await
            ),
            "refused:not_held"
        );
        // An answer for other arguments settles nothing; the right one denies.
        let other_args = call_sha256(
            &calls[1].id.to_string(),
            &calls[1].tool,
            "{\"to\":[\"x\"]}",
            &[],
        );
        assert_eq!(
            outcome(
                &send_one(
                    addr,
                    &laptop,
                    &node_key,
                    answer(&laptop, &calls[1], 3, true, Some(other_args))
                )
                .await
            ),
            "refused:call_changed"
        );
        assert_eq!(state_of(&calls[1]), dn_jobs::held::HeldState::Held);
        // An answer that names other origins than the call has is for something else.
        let with_origin = call_sha256(
            &calls[1].id.to_string(),
            &calls[1].tool,
            &calls[1].arguments,
            &["mcp:gmail".into()],
        );
        assert_eq!(
            outcome(
                &send_one(
                    addr,
                    &laptop,
                    &node_key,
                    answer(&laptop, &calls[1], 4, true, Some(with_origin))
                )
                .await
            ),
            "refused:call_changed"
        );
        assert_eq!(
            outcome(
                &send_one(
                    addr,
                    &laptop,
                    &node_key,
                    answer(&laptop, &calls[1], 5, false, None)
                )
                .await
            ),
            "denied"
        );
        assert_eq!(state_of(&calls[1]), dn_jobs::held::HeldState::Denied);
        // A device that was removed signs nothing, even over a member's connection.
        assert_eq!(
            outcome(
                &send_one(
                    addr,
                    &laptop,
                    &node_key,
                    answer(&gone, &calls[2], 6, true, None)
                )
                .await
            ),
            "refused:not_a_member"
        );
        assert_eq!(state_of(&calls[2]), dn_jobs::held::HeldState::Held);
        // A call that ran out of time isn't answered.
        assert_eq!(
            outcome(
                &send_one(
                    addr,
                    &laptop,
                    &node_key,
                    answer(&laptop, &calls[3], 7, true, None)
                )
                .await
            ),
            "refused:expired"
        );
        // Two answers at once settle the call once.
        let (a, b) = tokio::join!(
            send_one(
                addr,
                &laptop,
                &node_key,
                answer(&laptop, &calls[4], 8, true, None)
            ),
            send_one(
                addr,
                &other,
                &node_key,
                answer(&other, &calls[4], 9, false, None)
            ),
        );
        let mut both = [outcome(&a), outcome(&b)];
        both.sort();
        assert!(
            both[0] == "approved" && both[1] == "refused:not_held"
                || both[0] == "denied" && both[1] == "refused:not_held",
            "{both:?}"
        );
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    async fn request(
        addr: SocketAddr,
        keys: &DeviceKeys,
        node: &[u8; 32],
        messages: &[Message],
    ) -> Result<Vec<Message>, SyncError> {
        let stream = TcpStream::connect(addr).await.unwrap();
        let mut ch = transport::connect(stream, keys, node).await?;
        let mut out = Vec::new();
        for m in messages {
            ch.send(m).await?;
            out.push(ch.recv().await?);
        }
        Ok(out)
    }

    /// An alpha licence that ended yesterday.
    fn ended_licence() -> String {
        let now = now_secs();
        licence::test_key::file(
            dn_licence::Kind::Alpha,
            &[dn_licence::NODE],
            now - 10 * 86_400,
            Some(now - 86_400),
        )
    }

    fn sync_start() -> Message {
        Message::SyncStart {
            chain_len: 0,
            vector: Default::default(),
            applied: Default::default(),
            versions_on: false,
        }
    }

    /// #377: no licence, no Node, and nothing is made on the way.
    #[tokio::test]
    async fn without_a_licence_the_node_doesnt_start_and_nothing_is_made() {
        let dir = TempDir::new("nolicence");
        init_unlicensed(&dir.0, SecretsConfig::InsecurePlaintext);
        let Err(e) = Node::start(&dir.0, Vec::new(), &no_env).await else {
            panic!("expected a refusal");
        };
        assert!(e.starts_with("The Node is part of Almend Pro"), "{e}");
        assert!(e.contains("dn node licence add"), "{e}");
        let store =
            server::open(&SecretsConfig::InsecurePlaintext.choice(), &dir.0, &no_env).unwrap();
        assert!(
            store
                .get(&dn_sync::identity::secret_id())
                .unwrap()
                .is_none(),
            "no keys were made"
        );
    }

    /// #377: a licence that ended keeps the Node answering status, so devices can say why,
    /// but it doesn't sync. Nothing is deleted.
    #[tokio::test]
    async fn an_ended_licence_answers_status_but_refuses_sync() {
        let dir = TempDir::new("ended");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let node_key = {
            let node = started(&dir.0).await;
            let conn = lock(&node.db);
            DeviceList::members(&conn).unwrap()[0].keys.ed25519
        };
        let laptop = DeviceKeys::generate().unwrap();
        add_device(&dir.0, &laptop.public(), "MacBook Pro");
        add_licence(&dir.0, &SecretsConfig::InsecurePlaintext, &ended_licence());

        let node = started(&dir.0).await;
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let Message::Status(s) = ask_status(addr, &laptop, &node_key).await.unwrap() else {
            panic!("expected the status");
        };
        assert!(
            matches!(s.licence, Some(dn_licence::Status::Ended { .. })),
            "{:?}",
            s.licence
        );
        assert_eq!(s.devices, 2, "nothing was removed");
        let replies = request(addr, &laptop, &node_key, &[sync_start()])
            .await
            .unwrap();
        assert_eq!(
            replies,
            vec![Message::Refused {
                reason: "the Node's licence ended".into()
            }]
        );
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_paired_device_lists_devices_and_removes_one_but_not_the_node() {
        let dir = TempDir::new("devices");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let laptop = DeviceKeys::generate().unwrap();
        let phone = DeviceKeys::generate().unwrap();
        let node = started(&dir.0).await;
        let node_key = DeviceList::members(&lock(&node.db)).unwrap()[0]
            .keys
            .ed25519;
        let node_id = node.device_id();
        {
            let conn = lock(&node.db);
            DeviceList::add(
                &conn,
                &laptop.public(),
                "Laptop",
                DeviceKind::Desktop,
                None,
                1,
            )
            .unwrap();
            DeviceList::add(
                &conn,
                &phone.public(),
                "Work phone",
                DeviceKind::Phone,
                None,
                2,
            )
            .unwrap();
        }
        // As pairing does: the devices join the group too.
        let regrouped = node_group(
            &lock(&node.db),
            &*node.secrets,
            &node.keys,
            "Home server",
            None,
        )
        .unwrap();
        *lock_group(&node.group) = regrouped;
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let replies = request(
            addr,
            &laptop,
            &node_key,
            &[
                Message::DevicesRequest,
                Message::RemoveDevice {
                    id: node_id.to_hex(),
                },
                Message::RemoveDevice {
                    id: phone.id().to_hex(),
                },
                Message::DevicesRequest,
            ],
        )
        .await
        .unwrap();
        let Message::Devices { devices: before } = &replies[0] else {
            panic!("{:?}", replies[0])
        };
        assert_eq!(before.len(), 3);
        assert!(before.iter().any(|d| d.this_device && d.name == "Laptop"));
        assert!(before.iter().any(|d| d.kind == "node"));
        assert!(
            matches!(&replies[1], Message::Refused { .. }),
            "the Node stays"
        );
        assert_eq!(replies[2], Message::Done);
        let Message::Devices { devices: after } = &replies[3] else {
            panic!()
        };
        assert_eq!(after.len(), 2);
        // The removed phone is refused from now on, and told why.
        let refused = request(addr, &phone, &node_key, &[Message::StatusRequest])
            .await
            .unwrap();
        assert!(
            matches!(&refused[0], Message::Refused { .. }),
            "{refused:?}"
        );
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    fn remembering(id: &str) -> dn_plugin_api::PluginManifest {
        dn_plugin_api::PluginManifest::new(dn_plugin_api::PluginId::new(id).unwrap(), id, "1.0.0")
            .with_permission(dn_plugin_api::PermissionRequest::Memory)
    }

    /// Whether the add-on may use its memory, asked through a real `Host`.
    async fn may_remember(node_grants: &AddonGrants, m: &dn_plugin_api::PluginManifest) -> bool {
        let grants = &node_grants
            .iter()
            .find(|a| a.manifest.id == m.id)
            .unwrap()
            .grants;
        let host = dn_plugin_api::Host::new(
            Arc::new(dn_plugin_api::testing::FakeBackend::new()),
            grants.clone(),
            dn_plugin_api::Caller::for_job(m, "daily", dn_core::Id::new()),
        );
        host.memory().list().await.is_ok()
    }

    /// A Node with the add-ons `diary` and `brief`, and the desktops `laptop` and `desk`
    /// paired: `laptop` signed diary's consent and `desk` brief's. The consents are stored with
    /// placeholder messages, so the grants they'd give are set here.
    async fn node_with_consents(
        dir: &Path,
    ) -> (
        Node,
        DeviceKeys,
        DeviceKeys,
        [dn_plugin_api::PluginManifest; 2],
    ) {
        init(dir, SecretsConfig::InsecurePlaintext);
        let manifests = [remembering("diary"), remembering("brief")];
        let node = Node::start_with_addons(
            dir,
            Vec::new(),
            &no_env,
            manifests
                .iter()
                .map(|m| Arc::new(Addon(m.clone())) as Arc<dyn Plugin>)
                .collect(),
        )
        .await
        .unwrap();
        let (laptop, desk) = (
            DeviceKeys::generate().unwrap(),
            DeviceKeys::generate().unwrap(),
        );
        {
            let conn = lock(&node.db);
            for (keys, name) in [(&laptop, "Laptop"), (&desk, "Desk")] {
                DeviceList::add(&conn, &keys.public(), name, DeviceKind::Desktop, None, 1).unwrap();
            }
            for (m, signer, nonce) in [(&manifests[0], &laptop, 1u128), (&manifests[1], &desk, 2)] {
                let a = node
                    .addon_grants
                    .iter()
                    .find(|a| a.manifest.id == m.id)
                    .unwrap();
                dn_addon_consent::consent::apply_consent(
                    &conn,
                    &dn_addon_consent::consent::SignedConsent {
                        plugin: m.id.clone(),
                        signer: signer.id().to_hex(),
                        signed_at: 1,
                        version: m.version.clone(),
                        manifest_sha256: dn_plugin_api::manifest_sha256(m),
                        nonce: nonce.to_be_bytes(),
                        replaces: None,
                        message: b"dn-addon-consent v1\n{}".to_vec(),
                        signature: vec![1; 64],
                    },
                    2,
                    |_| true,
                    || {
                        a.grants.replace(
                            dn_plugin_api::Grants::new(
                                m,
                                dn_plugin_api::Consent::new([dn_plugin_api::Permission::Memory]),
                            )
                            .unwrap(),
                        )
                    },
                )
                .unwrap();
            }
        }
        let regrouped = node_group(
            &lock(&node.db),
            &*node.secrets,
            &node.keys,
            "Home server",
            None,
        )
        .unwrap();
        *lock_group(&node.group) = regrouped;
        (node, laptop, desk, manifests)
    }

    /// ADR-0014 §6a: at start, the Node grants from each stored consent that holds again,
    /// and nothing from one whose signer was removed since, though its row is still there.
    #[tokio::test]
    async fn the_node_grants_at_start_from_the_stored_consents_that_hold() {
        let dir = TempDir::new("cload");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let m = dn_addon_consent::signed_consent::test_util::diary();
        let start = || {
            Node::start_with_addons(
                &dir.0,
                Vec::new(),
                &no_env,
                vec![Arc::new(Addon(m.clone())) as Arc<dyn Plugin>],
            )
        };
        let node = start().await.unwrap();
        assert!(
            !may_remember(&node.addon_grants, &m).await,
            "no consent yet"
        );
        let laptop = DeviceKeys::generate().unwrap();
        {
            let conn = lock(&node.db);
            DeviceList::add(
                &conn,
                &laptop.public(),
                "Laptop",
                DeviceKind::Desktop,
                None,
                1,
            )
            .unwrap();
            let now = dn_store::now_ms();
            let (msg, sig) = dn_addon_consent::signed_consent::test_util::signed(
                &laptop,
                &dn_addon_consent::signed_consent::test_util::consent_body(
                    node.device_id(),
                    laptop.id(),
                    &m,
                    now,
                ),
            );
            let ctx = dn_addon_consent::signed_consent::VerifyCtx {
                node: node.device_id(),
                devices: &conn,
                now_ms: now,
                addons: std::slice::from_ref(&m),
            };
            let v = dn_addon_consent::signed_consent::verify_consent(&msg, &sig, &ctx).unwrap();
            dn_addon_consent::consent::apply_consent(&conn, &v.consent, now, |_| true, || {})
                .unwrap();
        }
        drop(node);
        let node = start().await.unwrap();
        assert!(may_remember(&node.addon_grants, &m).await);
        // Removed in the device list alone: the row stays, and fails the member check.
        DeviceList::remove(&lock(&node.db), laptop.id(), dn_store::now_ms()).unwrap();
        drop(node);
        let node = start().await.unwrap();
        assert!(
            dn_addon_consent::consent::signed_consent(&lock(&node.db), &m.id)
                .unwrap()
                .is_some()
        );
        assert!(!may_remember(&node.addon_grants, &m).await);
    }

    /// A serving Node with `diary` (memory, a network host, Gmail's tools, chats) running,
    /// and `brief` and `brief.more`, whose ids overlap so neither runs; the desktop `laptop`
    /// and the phone `phone` are paired.
    struct Served {
        _dir: TempDir,
        addr: SocketAddr,
        node_key: [u8; 32],
        node_id: dn_sync::DeviceId,
        db: Arc<Mutex<Connection>>,
        grants: AddonGrants,
        laptop: DeviceKeys,
        phone: DeviceKeys,
        diary: dn_plugin_api::PluginManifest,
        stop: Arc<Notify>,
        serving: tokio::task::JoinHandle<Result<(), String>>,
    }

    impl Served {
        async fn new(tag: &str) -> Self {
            Self::with_diary(tag, dn_addon_consent::signed_consent::test_util::diary()).await
        }

        /// As `new`, with `diary` as the add-on the tests send consents for.
        async fn with_diary(tag: &str, diary: dn_plugin_api::PluginManifest) -> Self {
            let dir = TempDir::new(tag);
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = Node::start_with_addons(
                &dir.0,
                Vec::new(),
                &no_env,
                vec![
                    Arc::new(Addon(diary.clone())) as Arc<dyn Plugin>,
                    addon("brief"),
                    addon("brief.more"),
                ],
            )
            .await
            .unwrap();
            let (laptop, phone) = (
                DeviceKeys::generate().unwrap(),
                DeviceKeys::generate().unwrap(),
            );
            {
                let conn = lock(&node.db);
                DeviceList::add(
                    &conn,
                    &laptop.public(),
                    "Laptop",
                    DeviceKind::Desktop,
                    None,
                    1,
                )
                .unwrap();
                DeviceList::add(&conn, &phone.public(), "Phone", DeviceKind::Phone, None, 1)
                    .unwrap();
            }
            let regrouped = node_group(
                &lock(&node.db),
                &*node.secrets,
                &node.keys,
                "Home server",
                None,
            )
            .unwrap();
            *lock_group(&node.group) = regrouped;
            let stop = Arc::new(Notify::new());
            Self {
                addr: node.local_addr().unwrap(),
                node_key: node.keys.public().ed25519,
                node_id: node.device_id(),
                db: node.db.clone(),
                grants: node.addon_grants.clone(),
                laptop,
                phone,
                diary,
                serving: tokio::spawn(node.serve(stop.clone())),
                stop,
                _dir: dir,
            }
        }

        /// The laptop's consent for diary, signed now with `nonce`, replacing `replaces`.
        fn body(&self, nonce: &str, replaces: Option<&str>) -> serde_json::Value {
            let mut b = dn_addon_consent::signed_consent::test_util::consent_body(
                self.node_id,
                self.laptop.id(),
                &self.diary,
                dn_store::now_ms(),
            );
            b["nonce"] = serde_json::json!(nonce);
            b["replaces"] = serde_json::json!(replaces);
            b
        }

        /// `body` signed by `signer`, sent by the laptop as a paired desktop would.
        async fn send(
            &self,
            signer: &DeviceKeys,
            body: &serde_json::Value,
        ) -> node_wire::ConsentAnswer {
            let (m, s) = dn_addon_consent::signed_consent::sign_consent(signer, body).unwrap();
            let stream = TcpStream::connect(self.addr).await.unwrap();
            let mut ch = transport::connect(stream, &self.laptop, &self.node_key)
                .await
                .unwrap();
            let answer = node_wire::send_addon_consent(&mut ch, &m, &s)
                .await
                .unwrap();
            ch.send(&Message::Done).await.unwrap();
            answer
        }

        async fn list(&self) -> Vec<transport::NodeAddon> {
            let stream = TcpStream::connect(self.addr).await.unwrap();
            let mut ch = transport::connect(stream, &self.phone, &self.node_key)
                .await
                .unwrap();
            let (node, minor, addons) = node_wire::request_addons(&mut ch).await.unwrap();
            assert_eq!(
                (node.as_str(), minor),
                ("Home server", transport::PROTOCOL_MINOR)
            );
            ch.send(&Message::Done).await.unwrap();
            addons
        }

        fn diary_grants(&self) -> dn_plugin_api::GrantsHandle {
            self.grants
                .iter()
                .find(|a| a.manifest.id == self.diary.id)
                .unwrap()
                .grants
                .clone()
        }

        fn may(&self, p: dn_plugin_api::Permission) -> bool {
            !consent::tests::denied(&self.diary_grants(), &self.diary, p)
        }

        fn diary_extras(&self) -> SignedExtras {
            let e = self.grants.iter().find(|a| a.manifest.id == self.diary.id);
            e.unwrap().extras.lock().unwrap().clone()
        }

        fn stored_nonce(&self) -> Option<[u8; 16]> {
            dn_addon_consent::consent::signed_consent(&lock(&self.db), &self.diary.id)
                .unwrap()
                .map(|c| c.nonce)
        }

        async fn stop(self) {
            self.stop.notify_waiters();
            self.serving.await.unwrap().unwrap();
        }
    }

    const N1: &str = "00000000000000000000000000000001";
    const N2: &str = "00000000000000000000000000000002";
    const N3: &str = "00000000000000000000000000000003";
    const N4: &str = "00000000000000000000000000000004";

    fn refused(answer: &node_wire::ConsentAnswer) -> &str {
        match answer {
            node_wire::ConsentAnswer::Refused { reason, .. } => reason,
            node_wire::ConsentAnswer::Applied(a) => panic!("applied: {a:?}"),
        }
    }

    /// ADR-0014 §6a: a consent sent from a paired desktop is in force for the running
    /// add-on at once, with no restart; a later one that denies replaces it live; a refused
    /// one changes nothing. The list shows what's in force.
    #[tokio::test]
    async fn a_consent_from_a_paired_desktop_is_in_force_at_once() {
        use dn_plugin_api::Permission::{Memory, Network};
        let s = Served::new("clive").await;
        let before = s.list().await;
        assert_eq!(before.len(), 3);
        let diary = &before[0];
        assert_eq!(
            (
                diary.id.as_str(),
                diary.enabled,
                &diary.consent,
                &diary.last_nonce
            ),
            ("diary", false, &None, &None)
        );
        assert_eq!(diary.needs_consent.len(), 4);
        assert_eq!(diary.permissions[1].permission, "network");
        assert_eq!(
            diary.permissions[1].request,
            serde_json::json!({"permission": "network", "hosts": ["api.example.com"]})
        );
        assert!(diary.not_running.is_none());
        assert!(
            before[1]
                .not_running
                .as_deref()
                .unwrap()
                .contains("overlaps")
        );
        assert!(!s.may(Memory) && !s.may(Network));

        // Allowed: in force at once.
        let node_wire::ConsentAnswer::Applied(applied) = s.send(&s.laptop, &s.body(N1, None)).await
        else {
            panic!("refused");
        };
        assert!(s.may(Memory) && s.may(Network), "no restart needed");
        assert!(applied.enabled);
        let c = applied.consent.as_ref().unwrap();
        assert_eq!(
            (c.signer.as_str(), c.signer_name.as_deref(), c.holds),
            (s.laptop.id().to_hex().as_str(), Some("Laptop"), true)
        );
        assert_eq!(applied.last_nonce.as_deref(), Some(N1));
        assert_eq!(applied.allowed.len(), 3, "chats was decided no");
        assert_eq!(applied.origins, vec!["mcp:google-gmail".to_owned()]);
        assert!(applied.needs_consent.is_empty());
        assert_eq!(s.list().await[0], *applied, "the list shows the same");
        let gmail = dn_core::origin::OriginId::mcp("google-gmail").unwrap();
        assert_eq!(
            s.diary_extras().origins,
            vec![dn_addon_consent::load::GrantedOrigin {
                origin: gmail,
                cloud: true
            }],
            "the origin is live too"
        );

        // Memory denied: replaced live, network still allowed.
        let mut deny = s.body(N2, Some(N1));
        deny["permissions"][0]["allowed"] = serde_json::json!(false);
        let answer = s.send(&s.laptop, &deny).await;
        assert!(
            matches!(answer, node_wire::ConsentAnswer::Applied(_)),
            "{answer:?}"
        );
        assert!(!s.may(Memory) && s.may(Network));

        // The tools request denied: its origin goes live with it, in the same step.
        let mut tools_off = s.body(N4, Some(N2));
        let i = tools_off["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .position(|p| p["permission"] == "tools_call")
            .unwrap();
        tools_off["permissions"][i]["allowed"] = serde_json::json!(false);
        tools_off["permissions"][0]["allowed"] = serde_json::json!(false);
        let answer = s.send(&s.laptop, &tools_off).await;
        assert!(
            matches!(answer, node_wire::ConsentAnswer::Applied(_)),
            "{answer:?}"
        );
        assert!(s.diary_extras().origins.is_empty());

        // Refused: another desktop changed it meanwhile (`replaces` isn't the last nonce).
        // Nothing changes, though it would allow memory again.
        let answer = s.send(&s.laptop, &s.body(N3, Some(N1))).await;
        assert_eq!(refused(&answer), "superseded");
        assert!(!s.may(Memory) && s.may(Network));
        assert_eq!(s.stored_nonce(), Some(0x4_u128.to_be_bytes()));
        s.stop().await;
    }

    /// Every refusal code, once, on the wire; each changes nothing.
    #[tokio::test]
    async fn each_refusal_reaches_the_desktop_and_changes_nothing() {
        use dn_plugin_api::Permission::Memory;
        let s = Served::new("crefuse").await;
        let stranger = DeviceKeys::generate().unwrap();
        let ok = |n| s.body(n, None);
        let with = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut b = ok(N1);
            edit(&mut b);
            b
        };
        let cases: Vec<(&str, &DeviceKeys, serde_json::Value)> = vec![
            (
                "malformed",
                &s.laptop,
                with(&|b| b["nonce"] = serde_json::json!(N1.to_uppercase().replace('0', "A"))),
            ),
            (
                "wrong_node",
                &s.laptop,
                with(&|b| b["node"] = serde_json::json!(s.laptop.id().to_hex())),
            ),
            (
                "not_a_member",
                &stranger,
                with(&|b| b["signer"] = serde_json::json!(stranger.id().to_hex())),
            ),
            (
                "not_a_desktop",
                &s.phone,
                with(&|b| b["signer"] = serde_json::json!(s.phone.id().to_hex())),
            ),
            ("bad_signature", &s.phone, ok(N1)),
            (
                "before_pairing",
                &s.laptop,
                with(&|b| b["signed_at"] = serde_json::json!(0)),
            ),
            (
                "clock",
                &s.laptop,
                with(&|b| {
                    b["signed_at"] = serde_json::json!(
                        dn_store::now_ms() - dn_sync_engine::signed::WINDOW_MS - 60_000
                    )
                }),
            ),
            // `brief` is in the build but doesn't run.
            (
                "unknown_addon",
                &s.laptop,
                with(&|b| b["addon"] = serde_json::json!("brief")),
            ),
            (
                "manifest_changed",
                &s.laptop,
                with(&|b| b["version"] = serde_json::json!("2.0.0")),
            ),
            (
                "not_asked",
                &s.laptop,
                with(&|b| {
                    b["permissions"][1]["request_sha256"] =
                        serde_json::json!(dn_addon_consent::signed_consent::test_util::request_hex(
                            &dn_addon_consent::signed_consent::test_util::diary(),
                            &dn_addon_consent::signed_consent::test_util::network(
                                "evil.example.com"
                            )
                        ))
                }),
            ),
            ("superseded", &s.laptop, s.body(N1, Some(N2))),
        ];
        for (code, signer, body) in &cases {
            let answer = s.send(signer, body).await;
            assert_eq!(refused(&answer), *code, "{answer:?}");
            let node_wire::ConsentAnswer::Refused { detail, .. } = &answer else {
                unreachable!()
            };
            assert!(
                detail.as_deref().is_some_and(|d| !d.is_empty()),
                "{code}: a sentence"
            );
            assert!(!answer.retryable(), "{code}");
            assert_eq!(s.stored_nonce(), None, "{code} changed nothing");
            assert!(!s.may(Memory), "{code} granted nothing");
        }

        // One applied (memory denied), then the steps that need a recorded nonce.
        let mut first = ok(N1);
        first["permissions"][0]["allowed"] = serde_json::json!(false);
        assert!(matches!(
            s.send(&s.laptop, &first).await,
            node_wire::ConsentAnswer::Applied(_)
        ));
        let replay = s.body(N1, Some(N1));
        assert_eq!(refused(&s.send(&s.laptop, &replay).await), "replayed");
        {
            let conn = lock(&s.db);
            let far = dn_store::now_ms() + 600_000;
            for i in 0..dn_sync_engine::signed::NONCES_PER_SIGNER {
                conn.execute(
                    "INSERT INTO sync_signed_nonces (signer, nonce, recorded_at, expires_at)
                     VALUES (?1, ?2, 0, ?3)",
                    (
                        s.laptop.id().to_hex(),
                        (1000 + i as u128).to_be_bytes(),
                        far,
                    ),
                )
                .unwrap();
            }
        }
        assert_eq!(
            refused(&s.send(&s.laptop, &s.body(N2, Some(N1))).await),
            "too_many"
        );
        // The Node's database fails while storing it: `unavailable`, retryable, no detail.
        lock(&s.db)
            .execute_batch("DROP TABLE sync_signed_nonces")
            .unwrap();
        let answer = s.send(&s.laptop, &s.body(N2, Some(N1))).await;
        assert_eq!(
            answer,
            node_wire::ConsentAnswer::Refused {
                reason: "unavailable".into(),
                detail: None
            }
        );
        assert!(answer.retryable());
        assert_eq!(s.stored_nonce(), Some(0x1_u128.to_be_bytes()));
        assert!(!s.may(Memory), "still the first consent's grants");
        s.stop().await;
    }

    /// From minor 2, a message the Node can't read is answered with its version, and the
    /// channel stays open.
    #[tokio::test]
    async fn a_message_the_node_cant_read_is_answered_and_the_channel_stays_open() {
        let s = Served::new("cfuture").await;
        let stream = TcpStream::connect(s.addr).await.unwrap();
        let mut ch = transport::connect(stream, &s.laptop, &s.node_key)
            .await
            .unwrap();
        ch.send_frame(br#"{"type":"from_a_later_version"}"#)
            .await
            .unwrap();
        let Message::Refused { reason } = ch.recv().await.unwrap() else {
            panic!("expected a refusal");
        };
        assert!(
            reason.contains(&format!("protocol 1.{}", transport::PROTOCOL_MINOR)),
            "{reason}"
        );
        ch.send(&Message::StatusRequest).await.unwrap();
        assert!(matches!(ch.recv().await.unwrap(), Message::Status(_)));
        ch.send(&Message::Done).await.unwrap();
        s.stop().await;
    }

    fn consent_signer(db: &Mutex<Connection>, m: &dn_plugin_api::PluginManifest) -> Option<String> {
        dn_addon_consent::consent::signed_consent(&lock(db), &m.id)
            .unwrap()
            .map(|c| c.signer)
    }

    /// ADR-0014 §6a: removing a desktop deletes the consents it signed with the removal, and
    /// their add-ons' next host call is refused. Another desktop's consent stays.
    #[tokio::test]
    async fn removing_a_desktop_ends_the_add_on_consent_it_signed() {
        let dir = TempDir::new("cgone");
        let (node, laptop, desk, [diary, brief]) = node_with_consents(&dir.0).await;
        let node_key = node.keys.public().ed25519;
        let (db, grants) = (node.db.clone(), node.addon_grants.clone());
        assert!(may_remember(&grants, &diary).await && may_remember(&grants, &brief).await);
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));

        let replies = request(
            addr,
            &desk,
            &node_key,
            &[Message::RemoveDevice {
                id: laptop.id().to_hex(),
            }],
        )
        .await
        .unwrap();
        assert_eq!(replies[0], Message::Done);
        assert_eq!(consent_signer(&db, &diary), None);
        assert!(
            !may_remember(&grants, &diary).await,
            "diary's grants are none"
        );
        assert_eq!(consent_signer(&db, &brief), Some(desk.id().to_hex()));
        assert!(may_remember(&grants, &brief).await);
        // Its nonce and tombstone stay.
        assert!(
            dn_addon_consent::consent::last_nonce(&lock(&db), &diary.id)
                .unwrap()
                .is_some()
        );
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    /// A consent that allows cloud models turns the choice on at once, through the handler,
    /// and removing the desktop that signed it turns it off again with the grants.
    #[tokio::test]
    async fn an_applied_consent_turns_cloud_models_on_and_removal_turns_them_off() {
        let diary = dn_plugin_api::PluginManifest::new(
            dn_plugin_api::PluginId::new("diary").unwrap(),
            "Diary",
            "1.0.0",
        )
        .with_permission(dn_plugin_api::PermissionRequest::Memory)
        .with_permission(dn_plugin_api::PermissionRequest::Models);
        let s = Served::with_diary("ccloud", diary).await;
        assert!(!s.diary_extras().models_cloud);
        let answer = s.send(&s.laptop, &s.body(N1, None)).await;
        assert!(
            matches!(answer, node_wire::ConsentAnswer::Applied(_)),
            "{answer:?}"
        );
        assert!(s.diary_extras().models_cloud, "cloud is on at once");
        assert!(s.may(dn_plugin_api::Permission::Memory));
        // Another member removes the desktop that signed it.
        let stream = TcpStream::connect(s.addr).await.unwrap();
        let mut ch = transport::connect(stream, &s.phone, &s.node_key)
            .await
            .unwrap();
        ch.send(&Message::RemoveDevice {
            id: s.laptop.id().to_hex(),
        })
        .await
        .unwrap();
        assert_eq!(ch.recv().await.unwrap(), Message::Done);
        assert!(!s.diary_extras().models_cloud, "and off again");
        assert!(!s.may(dn_plugin_api::Permission::Memory));
        s.stop().await;
    }

    /// Putting a consent in force and taking it away change the grants, the origins and the
    /// cloud-models choice together.
    #[test]
    fn grants_origins_and_the_cloud_choice_change_together() {
        let m = dn_plugin_api::PluginManifest::new(
            dn_plugin_api::PluginId::new("diary").unwrap(),
            "Diary",
            "1.0.0",
        );
        let entry = AddonEntry {
            manifest: m,
            grants: dn_plugin_api::GrantsHandle::new(dn_plugin_api::Grants::none()),
            extras: Arc::new(Mutex::new(SignedExtras::default())),
            running: true,
            not_running: None,
        };
        let on = SignedExtras {
            origins: vec![dn_addon_consent::load::GrantedOrigin {
                origin: dn_core::origin::OriginId::mcp("google-gmail").unwrap(),
                cloud: true,
            }],
            models_cloud: true,
        };
        entry.set_in_force(dn_plugin_api::Grants::none(), on.clone());
        assert_eq!(*entry.extras.lock().unwrap(), on);
        entry.clear_in_force();
        assert_eq!(*entry.extras.lock().unwrap(), SignedExtras::default());
    }

    /// A plain add-on tool, to make a real capability call on the Node.
    struct Echo;
    impl dn_tools::InProcessTool for Echo {
        fn call<'a>(
            &'a self,
            _ctx: &'a dn_tools::CallContext,
            _arguments: serde_json::Value,
        ) -> dn_agent::BoxFuture<'a, Result<dn_tools::McpCallOutput, dn_tools::error::ToolError>>
        {
            Box::pin(async {
                Ok(dn_tools::McpCallOutput {
                    content: serde_json::json!([{"type": "text", "text": "ok"}]),
                    structured_content: None,
                    is_error: false,
                    origins: Default::default(),
                })
            })
        }
    }

    fn echo_tool() -> dn_tools::PluginTool {
        dn_tools::PluginTool {
            name: "echo".into(),
            title: "Echo".into(),
            description: "echo".into(),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            risk: dn_core::capability::RiskTier::Read,
            floor: dn_core::capability::RiskTier::Read,
            idempotency_key_field: None,
            approval_required: false,
            handler: Arc::new(Echo),
        }
    }

    fn job_call(run: dn_core::Id) -> (dn_tools::CallContext, dn_core::chat::ToolCall) {
        let ctx = dn_tools::CallContext::for_plugin(
            run,
            dn_tools::PluginCall {
                plugin_id: "brief".into(),
                name: "Brief".into(),
                max_tier: dn_core::capability::RiskTier::Read,
                job: None,
            },
            Vec::new(),
        );
        // A key-shaped value, built at run time.
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let call = dn_core::chat::ToolCall {
            id: "c1".into(),
            name: "plugin.brief.echo".into(),
            arguments: serde_json::json!({"note": token}),
        };
        (ctx, call)
    }

    /// #976, through the real start-up: a Node that has just started records what its tools
    /// do (a start that doesn't begin the record counts the call unrecorded), the row is the
    /// add-on's, and a key-shaped value in the arguments never reaches it.
    #[tokio::test]
    async fn a_started_node_records_a_real_tool_call_redacted() {
        let dir = TempDir::new("nodecall");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let node = started(&dir.0).await;
        let exec = node.tools.executor();
        exec.add_plugin("brief", vec![echo_tool()]).unwrap();
        let (ctx, call) = job_call(dn_core::Id::new());
        // A key in the arguments asks first (#1244); nobody answers on a Node, so it is
        // declined, and that is recorded too.
        assert!(exec.execute(&ctx, &call).await.is_err());
        assert!(exec.flush_activity(std::time::Duration::from_secs(5)));
        assert_eq!(exec.activity_unrecorded(), 0, "the call was recorded");
        let rows =
            dn_tools::activity::list(&lock(&node.db), &dn_tools::activity::Filter::default(), 10)
                .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(matches!(rows[0].who, dn_tools::activity::Who::Addon { .. }));
        let shown = format!("{:?}", rows[0]);
        assert!(
            !shown.contains("ghp_"),
            "no key-shaped value in the row: {shown}"
        );
        assert!(
            rows[0].arguments.is_some(),
            "the rest of the arguments is kept"
        );
    }

    /// Told by the writer's busy handler that it is waiting on the database lock.
    static WRITER_WAITING: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> =
        std::sync::Mutex::new(None);

    fn writer_is_waiting(_tries: i32) -> bool {
        if let Some(tx) = WRITER_WAITING.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        true
    }

    /// A stop writes the rows still queued first. Another connection holds the database's
    /// write lock until the test lets go, so the row can only be there once the stop has
    /// waited for it: no timing involved.
    #[tokio::test]
    async fn stopping_the_node_writes_the_activity_still_queued() {
        let dir = TempDir::new("nodeflush");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let node = started(&dir.0).await;
        let tools = node.tools.clone();
        let db = Arc::clone(&node.db);
        let (tx, waiting) = std::sync::mpsc::channel();
        *WRITER_WAITING.lock().unwrap() = Some(tx);
        tools
            .executor()
            .set_activity_busy_handler_for_test(writer_is_waiting);
        let blocker = dn_store::open_connection(&dir.0.join(config::DATABASE_FILE)).unwrap();
        blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
        tools
            .executor()
            .write_activity_for_test(dn_tools::activity::NewEntry {
                capability_id: "mcp.s.late".into(),
                title: "Late".into(),
                server_id: "s".into(),
                risk: None,
                who: dn_tools::activity::Who::Chat { id: None },
                approval: None,
                outcome: dn_tools::activity::Outcome::Done,
                reason: None,
                arguments: serde_json::json!({}),
                origins: Default::default(),
                via_device: None,
                ledger_key: None,
                output: None,
            });
        // The writer has the row and is stuck behind the lock.
        waiting
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the writer never reached the lock");
        let stopping = tokio::spawn({
            let tools = tools.clone();
            async move { flush_activity_at_stop(&tools).await }
        });
        // Let go once the stop is under way; the writer then finishes the row.
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            blocker.execute_batch("COMMIT").unwrap();
        });
        assert!(stopping.await.unwrap());
        release.join().unwrap();
        let rows = dn_tools::activity::list(&lock(&db), &dn_tools::activity::Filter::default(), 10)
            .unwrap();
        *WRITER_WAITING.lock().unwrap() = None;
        assert_eq!(
            rows.len(),
            1,
            "the queued row was written before the stop finished"
        );
    }

    /// #976: the Node records its executor's calls in the activity table, on a connection of
    /// its own; a call that can't be recorded is counted, not silently lost.
    #[test]
    fn the_node_records_what_its_tools_do() {
        let dir = TempDir::new("nodeact");
        let path = dir.0.join("db.sqlite3");
        let sets = [dn_store::MigrationSet::new(
            "tool_ledger",
            dn_tools::migrations(),
        )];
        let conn = dn_store::open(&path, &sets).unwrap();
        let tools = connect_tools::ConnectTools::new(
            Arc::new(Mutex::new(conn)),
            dn_store::open_connection(&path).unwrap(),
            Arc::new(dn_secrets::MemoryStore::default()),
            DeviceKeys::generate().unwrap().id(),
        );
        tools
            .record_activity(dn_store::open_connection(&path).unwrap())
            .unwrap();
        tools
            .executor()
            .write_activity_for_test(dn_tools::activity::NewEntry {
                capability_id: "mcp.fixture.echo".into(),
                title: "Echo".into(),
                server_id: "fixture".into(),
                risk: None,
                who: dn_tools::activity::Who::Addon {
                    id: "brief".into(),
                    name: "Brief".into(),
                    job: Some("morning".into()),
                },
                approval: None,
                outcome: dn_tools::activity::Outcome::Done,
                reason: None,
                arguments: serde_json::json!({}),
                origins: Default::default(),
                via_device: None,
                ledger_key: None,
                output: None,
            });
        assert!(
            tools
                .executor()
                .flush_activity(std::time::Duration::from_secs(5))
        );
        let rows = dn_tools::activity::list(
            &dn_store::open_connection(&path).unwrap(),
            &dn_tools::activity::Filter::default(),
            10,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(tools.executor().activity_unrecorded(), 0);
    }

    /// With no connection started, a call's row is counted as not recorded (what a Node did
    /// before #976, and what the desktop warns about).
    #[test]
    fn without_a_record_connection_a_node_call_is_counted_not_recorded() {
        let conn = dn_store::open_in_memory(&[]).unwrap();
        let ledger = dn_store::open_in_memory(&[dn_store::MigrationSet::new(
            "tool_ledger",
            dn_tools::migrations(),
        )])
        .unwrap();
        let tools = connect_tools::ConnectTools::new(
            Arc::new(Mutex::new(conn)),
            ledger,
            Arc::new(dn_secrets::MemoryStore::default()),
            DeviceKeys::generate().unwrap().id(),
        );
        tools
            .executor()
            .write_activity_for_test(dn_tools::activity::NewEntry {
                capability_id: "x".into(),
                title: "X".into(),
                server_id: "s".into(),
                risk: None,
                who: dn_tools::activity::Who::Chat { id: None },
                approval: None,
                outcome: dn_tools::activity::Outcome::Done,
                reason: None,
                arguments: serde_json::json!({}),
                origins: Default::default(),
                via_device: None,
                ledger_key: None,
                output: None,
            });
        assert_eq!(tools.executor().activity_unrecorded(), 1);
    }

    /// The executor's ledger hashes a write's arguments under a key in the Node's keystore: with
    /// no key store every idempotent write would fail.
    #[test]
    fn the_connect_executor_has_a_key_store_for_the_ledger() {
        let conn = dn_store::open_in_memory(&[]).unwrap();
        let ledger = dn_store::open_in_memory(&[dn_store::MigrationSet::new(
            "tool_ledger",
            dn_tools::migrations(),
        )])
        .unwrap();
        let tools = connect_tools::ConnectTools::new(
            Arc::new(Mutex::new(conn)),
            ledger,
            Arc::new(dn_secrets::MemoryStore::default()),
            DeviceKeys::generate().unwrap().id(),
        );
        // Makes the key (there is no row yet) and finds no old row to protect.
        assert_eq!(tools.executor().protect_ledger().unwrap(), 0);
    }

    /// An add-on may use a Connect server's tools only while its consent in force holds the
    /// origin `mcp:<server>`: not without it, not for another server, not after it is taken
    /// away.
    #[test]
    fn an_addon_uses_a_server_only_with_its_grant() {
        let id = dn_plugin_api::PluginId::new("diary").unwrap();
        let entry = AddonEntry {
            manifest: dn_plugin_api::PluginManifest::new(id.clone(), "Diary", "1.0.0"),
            grants: dn_plugin_api::GrantsHandle::new(dn_plugin_api::Grants::none()),
            extras: Arc::new(Mutex::new(SignedExtras::default())),
            running: true,
            not_running: None,
        };
        let addons: AddonGrants = Arc::from(vec![entry]);
        let conn = dn_store::open_in_memory(&[]).unwrap();
        let ledger = dn_store::open_in_memory(&[dn_store::MigrationSet::new(
            "tool_ledger",
            dn_tools::migrations(),
        )])
        .unwrap();
        let tools = connect_tools::ConnectTools::new(
            Arc::new(Mutex::new(conn)),
            ledger,
            Arc::new(dn_secrets::MemoryStore::default()),
            DeviceKeys::generate().unwrap().id(),
        );
        assert!(!tools.may_use(&id, "linear"), "nothing set up refuses");
        tools.set_addons(addons.clone());
        assert!(!tools.may_use(&id, "linear"), "no grant refuses");
        addons[0].set_in_force(
            dn_plugin_api::Grants::none(),
            SignedExtras {
                origins: vec![dn_addon_consent::load::GrantedOrigin {
                    origin: dn_core::origin::OriginId::mcp("linear").unwrap(),
                    cloud: false,
                }],
                models_cloud: false,
            },
        );
        assert!(tools.may_use(&id, "linear"));
        assert!(!tools.may_use(&id, "notion"), "another server refuses");
        let other = dn_plugin_api::PluginId::new("brief").unwrap();
        assert!(!tools.may_use(&other, "linear"), "another add-on refuses");
        addons[0].clear_in_force();
        assert!(
            !tools.may_use(&id, "linear"),
            "a consent taken away refuses"
        );
    }

    /// A pairing that fails after the device was listed takes it off again with the consents
    /// it signed in that moment and the grants from them (both rollback paths call this).
    #[tokio::test]
    async fn a_failed_pairing_drops_the_consent_the_device_signed() {
        let dir = TempDir::new("cundo");
        let (node, laptop, desk, [diary, brief]) = node_with_consents(&dir.0).await;
        assert!(may_remember(&node.addon_grants, &diary).await);
        undo_pairing(&node.db, &node.addon_grants, laptop.id()).unwrap();
        assert!(
            !DeviceList::get(&lock(&node.db), laptop.id())
                .unwrap()
                .unwrap()
                .is_member()
        );
        assert_eq!(consent_signer(&node.db, &diary), None);
        assert!(!may_remember(&node.addon_grants, &diary).await);
        // Another desktop's consent stays, and the nonce of the dropped one is kept.
        assert_eq!(consent_signer(&node.db, &brief), Some(desk.id().to_hex()));
        assert!(may_remember(&node.addon_grants, &brief).await);
        assert!(
            dn_addon_consent::consent::last_nonce(&lock(&node.db), &diary.id)
                .unwrap()
                .is_some()
        );
    }

    /// A removal that fails changes nothing: the device stays, and so do the consents it
    /// signed and their grants.
    #[tokio::test]
    async fn a_removal_that_fails_leaves_the_consent_in_place() {
        /// Reads from the Node's store; writing the rotated group key fails.
        struct NoWrites(Arc<dyn SecretStore>);
        impl SecretStore for NoWrites {
            fn get(
                &self,
                id: &dn_secrets::SecretId,
            ) -> Result<Option<dn_secrets::Secret>, dn_secrets::SecretError> {
                self.0.get(id)
            }
            fn set(
                &self,
                _: &dn_secrets::SecretId,
                _: &dn_secrets::Secret,
            ) -> Result<(), dn_secrets::SecretError> {
                Err(dn_secrets::SecretError::Unavailable("full".into()))
            }
            fn delete(&self, _: &dn_secrets::SecretId) -> Result<bool, dn_secrets::SecretError> {
                Err(dn_secrets::SecretError::Unavailable("full".into()))
            }
        }
        let dir = TempDir::new("ckept");
        let (node, laptop, _, [diary, _]) = node_with_consents(&dir.0).await;
        let shared = |secrets: Arc<dyn SecretStore>| Shared {
            #[cfg(unix)]
            app_pairings: Default::default(),
            keys: node.keys.clone(),
            db: node.db.clone(),
            base: Arc::new(StatusBase {
                name: node.name.clone(),
                store: node.store.clone(),
                reach: node.reach,
                licence: node.licence.clone(),
            }),
            #[cfg(unix)]
            pairing: node.pairing.clone(),
            #[cfg(unix)]
            recheck: node.recheck.clone(),
            secrets,
            group: node.group.clone(),
            records: node.records.clone(),
            addon_grants: node.addon_grants.clone(),
            scheduler: node.scheduler.clone(),
            signins: node.signins.clone(),
            tools: node.tools.clone(),
        };
        let failing = shared(Arc::new(NoWrites(node.secrets.clone())));
        assert!(remove_member(&failing, laptop.id(), node.keys.id()).is_err());
        assert!(
            DeviceList::get(&lock(&node.db), laptop.id())
                .unwrap()
                .unwrap()
                .is_member()
        );
        assert_eq!(consent_signer(&node.db, &diary), Some(laptop.id().to_hex()));
        assert!(may_remember(&node.addon_grants, &diary).await);
        // Once it can, the same removal goes through, consent and grants with it.
        remove_member(&shared(node.secrets.clone()), laptop.id(), node.keys.id()).unwrap();
        assert_eq!(consent_signer(&node.db, &diary), None);
        assert!(!may_remember(&node.addon_grants, &diary).await);
    }

    /// What every connection uses, for a Node that isn't serving.
    fn shared_of(node: &Node) -> Shared {
        Shared {
            #[cfg(unix)]
            app_pairings: Default::default(),
            keys: node.keys.clone(),
            db: node.db.clone(),
            base: Arc::new(StatusBase {
                name: node.name.clone(),
                store: node.store.clone(),
                reach: node.reach,
                licence: node.licence.clone(),
            }),
            #[cfg(unix)]
            pairing: node.pairing.clone(),
            secrets: node.secrets.clone(),
            group: node.group.clone(),
            records: node.records.clone(),
            #[cfg(unix)]
            recheck: node.recheck.clone(),
            addon_grants: node.addon_grants.clone(),
            scheduler: node.scheduler.clone(),
            signins: node.signins.clone(),
            tools: node.tools.clone(),
        }
    }

    fn entry<'a>(node: &'a Node, m: &dn_plugin_api::PluginManifest) -> &'a AddonEntry {
        node.addon_grants
            .iter()
            .find(|a| a.manifest.id == m.id)
            .unwrap()
    }

    /// A removal of the signer that comes right after a consent's commit, while its live
    /// grants are being put in force, waits for them and then drops them: it can't land
    /// between the commit and the live grants and leave them behind.
    #[tokio::test]
    async fn a_removal_right_after_the_commit_drops_the_grants_put_in_force() {
        let dir = TempDir::new("cafter");
        let (node, laptop, _, [diary, _]) = node_with_consents(&dir.0).await;
        let shared = shared_of(&node);
        let entry = entry(&node, &diary);
        let may =
            || !consent::tests::denied(&entry.grants, &diary, dn_plugin_api::Permission::Memory);
        entry.clear_in_force();
        let (committed_tx, committed) = std::sync::mpsc::channel();
        let replaced = std::sync::atomic::AtomicBool::new(false);
        let next = dn_addon_consent::consent::SignedConsent {
            plugin: diary.id.clone(),
            signer: laptop.id().to_hex(),
            signed_at: 1,
            version: diary.version.clone(),
            manifest_sha256: dn_plugin_api::manifest_sha256(&diary),
            nonce: 3u128.to_be_bytes(),
            replaces: Some(1u128.to_be_bytes()),
            message: b"dn-addon-consent v1\n{}".to_vec(),
            signature: vec![1; 64],
        };
        std::thread::scope(|s| {
            s.spawn(|| {
                let conn = lock(&node.db);
                dn_addon_consent::consent::apply_consent(
                    &conn,
                    &next,
                    3,
                    |_| true,
                    || {
                        committed_tx.send(()).unwrap();
                        // Every chance for the removal to slip in, if it could.
                        std::thread::sleep(Duration::from_millis(200));
                        entry.set_in_force(
                            dn_plugin_api::Grants::new(
                                &diary,
                                dn_plugin_api::Consent::new([dn_plugin_api::Permission::Memory]),
                            )
                            .unwrap(),
                            SignedExtras {
                                origins: Vec::new(),
                                models_cloud: true,
                            },
                        );
                        replaced.store(true, std::sync::atomic::Ordering::SeqCst);
                    },
                )
                .unwrap();
            });
            committed.recv().unwrap();
            remove_member(&shared, laptop.id(), node.keys.id()).unwrap();
            assert!(
                replaced.load(std::sync::atomic::Ordering::SeqCst),
                "the removal waited for the live grants"
            );
            assert!(!may(), "and dropped them");
            assert_eq!(*entry.extras.lock().unwrap(), SignedExtras::default());
        });
        assert!(!may());
        assert_eq!(consent_signer(&node.db, &diary), None);
    }

    /// A consent applied through the paired channel's handler and its signer removed, from
    /// two threads with only the database lock between them, many times: whichever goes
    /// first, once the removal returns the add-on's live grants are none, and stay none.
    #[tokio::test]
    async fn applying_and_removing_at_once_never_leaves_a_removed_signers_grants() {
        let dir = TempDir::new("crace");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let diary = dn_addon_consent::signed_consent::test_util::diary();
        let node = Node::start_with_addons(
            &dir.0,
            Vec::new(),
            &no_env,
            vec![Arc::new(Addon(diary.clone())) as Arc<dyn Plugin>],
        )
        .await
        .unwrap();
        let shared = shared_of(&node);
        let entry = entry(&node, &diary);
        let may =
            || !consent::tests::denied(&entry.grants, &diary, dn_plugin_api::Permission::Memory);
        let (mut applied, mut refused) = (0, 0);
        for round in 0..48u128 {
            let desk = DeviceKeys::generate().unwrap();
            let device = {
                let conn = lock(&node.db);
                let name = format!("Desk {round}");
                DeviceList::add(&conn, &desk.public(), &name, DeviceKind::Desktop, None, 1)
                    .unwrap();
                DeviceList::get(&conn, desk.id()).unwrap().unwrap()
            };
            let regrouped = node_group(
                &lock(&node.db),
                &*node.secrets,
                &node.keys,
                "Home server",
                None,
            )
            .unwrap();
            *lock_group(&node.group) = regrouped;
            let last = dn_addon_consent::consent::last_nonce(&lock(&node.db), &diary.id).unwrap();
            let mut body = dn_addon_consent::signed_consent::test_util::consent_body(
                node.device_id(),
                desk.id(),
                &diary,
                dn_store::now_ms(),
            );
            body["nonce"] = serde_json::json!(format!("{:032x}", round + 1));
            body["replaces"] =
                serde_json::json!(last.map(|n| dn_addon_consent::signed_consent::hex(&n)));
            let (m, s) = dn_addon_consent::signed_consent::test_util::signed(&desk, &body);
            let (m, s) = (dn_sync::b64::encode(&m), dn_sync::b64::encode(&s));
            let start = std::sync::Barrier::new(2);
            let answer = std::thread::scope(|sc| {
                let applying = sc.spawn(|| {
                    start.wait();
                    addon_messages::apply(&shared, &device, &m, &s)
                });
                let removing = sc.spawn(|| {
                    start.wait();
                    // Staggered, so that each of the two goes first in some rounds.
                    std::thread::sleep(Duration::from_micros(
                        [0, 0, 100, 300, 1_000, 20_000][round as usize % 6],
                    ));
                    remove_member(&shared, desk.id(), node.keys.id()).unwrap();
                    assert!(!may(), "round {round}: none once the removal returned");
                });
                removing.join().unwrap();
                applying.join().unwrap()
            });
            assert!(!may(), "round {round}: and still none");
            assert_eq!(*entry.extras.lock().unwrap(), SignedExtras::default());
            match answer {
                Message::AddonConsentApplied { .. } => applied += 1,
                Message::AddonConsentRefused { reason, .. } => {
                    assert_eq!(reason, "not_a_member", "round {round}");
                    refused += 1;
                }
                other => panic!("round {round}: {other:?}"),
            }
        }
        assert!(
            applied > 0 && refused > 0,
            "both orders ran: applied first {applied} times, removed first {refused} times"
        );
    }

    /// Pause-all: a signed message sets the scheduler's flag, the list says so, and an older
    /// resume or a removed device changes nothing.
    #[tokio::test]
    async fn a_signed_pause_sets_the_jobs_flag_and_the_list_says_so() {
        let dir = TempDir::new("pause");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let node = started(&dir.0).await;
        let shared = shared_of(&node);
        let desk = DeviceKeys::generate().unwrap();
        let device = {
            let conn = lock(&node.db);
            DeviceList::add(&conn, &desk.public(), "Desk", DeviceKind::Desktop, None, 1).unwrap();
            DeviceList::get(&conn, desk.id()).unwrap().unwrap()
        };
        let send = |paused: bool, at: i64, n: u8| {
            let (m, s) =
                dn_sync_engine::pause::sign_pause(&desk, node.device_id(), paused, at, [n; 16])
                    .unwrap();
            addon_messages::set_paused(
                &shared,
                &device,
                &dn_sync::b64::encode(&m),
                &dn_sync::b64::encode(&s),
            )
        };
        let flag = || dn_jobs::store::paused(&lock(&node.db)).unwrap();
        let now = dn_store::now_ms();
        match send(true, now, 1) {
            Message::SetPausedApplied {
                paused,
                signer_name,
                at,
            } => {
                assert!(paused);
                assert_eq!(signer_name.as_deref(), Some("Desk"));
                assert_eq!(at, now);
            }
            other => panic!("{other:?}"),
        }
        assert!(flag());
        match addon_messages::list(&shared) {
            Message::Addons {
                jobs_paused,
                paused_by,
                paused_at,
                ..
            } => {
                assert!(jobs_paused);
                assert_eq!(paused_by, Some(desk.id().to_hex()));
                assert_eq!(paused_at, Some(now));
            }
            other => panic!("{other:?}"),
        }
        match send(false, now - 1000, 2) {
            Message::SetPausedRefused { reason, .. } => assert_eq!(reason, "superseded"),
            other => panic!("{other:?}"),
        }
        assert!(flag(), "an older resume changed nothing");
        assert!(matches!(
            send(false, now + 1, 3),
            Message::SetPausedApplied { paused: false, .. }
        ));
        assert!(!flag());
    }

    #[tokio::test]
    async fn a_removed_device_is_refused() {
        let dir = TempDir::new("removed");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let phone = DeviceKeys::generate().unwrap();
        let node = started(&dir.0).await;
        let node_key = DeviceList::members(&lock(&node.db)).unwrap()[0]
            .keys
            .ed25519;
        {
            let conn = lock(&node.db);
            DeviceList::add(
                &conn,
                &phone.public(),
                "Work phone",
                DeviceKind::Phone,
                None,
                1,
            )
            .unwrap();
            DeviceList::remove(&conn, phone.id(), 2).unwrap();
        }
        let addr = node.local_addr().unwrap();
        let stop = Arc::new(Notify::new());
        let serving = tokio::spawn(node.serve(stop.clone()));
        assert!(matches!(
            ask_status(addr, &phone, &node_key).await,
            Ok(Message::Refused { .. })
        ));
        stop.notify_waiters();
        serving.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_node_refuses_to_start_with_secrets_in_the_environment() {
        let dir = TempDir::new("env");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let vars = vec![(
            OsString::from("ANTHROPIC_API_KEY"),
            OsString::from("sk-test"),
        )];
        let Err(e) = Node::start(&dir.0, vars, &no_env).await else {
            panic!("expected a refusal");
        };
        assert!(e.contains("ANTHROPIC_API_KEY"));
        assert!(!e.contains("sk-test"));
    }

    #[tokio::test]
    async fn a_passphrase_store_is_refused_until_unlock_exists() {
        let dir = TempDir::new("locked");
        init_unlicensed(&dir.0, SecretsConfig::Passphrase);
        let Err(e) = Node::start(&dir.0, Vec::new(), &no_env).await else {
            panic!("expected a refusal");
        };
        assert!(e.contains("#255"));
    }

    #[tokio::test]
    async fn a_store_that_cannot_open_stops_the_node_with_the_reason() {
        let dir = TempDir::new("nostore");
        init_unlicensed(
            &dir.0,
            SecretsConfig::SystemdCredential {
                name: "almend".into(),
            },
        );
        let Err(e) = Node::start(&dir.0, Vec::new(), &no_env).await else {
            panic!("expected a refusal");
        };
        assert!(e.contains("systemd unit"), "{e}");
        assert!(
            !dir.0.join(config::DATABASE_FILE).exists(),
            "nothing else was set up"
        );
    }

    #[tokio::test]
    async fn the_node_keeps_its_identity_across_restarts() {
        let dir = TempDir::new("identity");
        init(&dir.0, SecretsConfig::InsecurePlaintext);
        let first = started(&dir.0).await.device_id();
        let again = started(&dir.0).await;
        assert_eq!(first, again.device_id());
        assert_eq!(DeviceList::members(&lock(&again.db)).unwrap().len(), 1);
    }

    #[cfg(unix)]
    mod pairing {
        use super::*;
        use dn_sync::pairing::{CheckNumbers, PairingLink};

        /// Starts a Node, runs `dn node pair` with `answer`, and has `laptop` join with the
        /// link it shows. Returns what `dn node pair` and the device each saw.
        async fn pair_with(
            dir: &Path,
            laptop: &DeviceKeys,
            answer: bool,
        ) -> (Result<String, String>, Result<(), SyncError>, Node2) {
            let node = started(dir).await;
            let addr = node.local_addr().unwrap();
            let node_pub = DeviceList::members(&lock(&node.db)).unwrap()[0].keys;
            let db = node.db.clone();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let (cli, device) = pair_one(dir, addr, &node_pub, laptop, answer).await;
            (cli, device, Node2 { db, stop, serving })
        }

        /// Runs `dn node pair` against a serving Node with `answer`, and has `device` join
        /// with the link it shows, as the app does.
        async fn pair_one(
            dir: &Path,
            addr: SocketAddr,
            node_pub: &PublicIdentity,
            device: &DeviceKeys,
            answer: bool,
        ) -> (Result<String, String>, Result<(), SyncError>) {
            let (link_tx, mut link_rx) = tokio::sync::watch::channel(String::new());
            let want = CheckNumbers::new(node_pub, &device.public()).to_string();
            let cli = control::client_pair(
                dir,
                addr.to_string(),
                move |_, _, numbers| {
                    assert_eq!(numbers, want, "both sides show the same numbers");
                    answer
                },
                move |text| {
                    if let Some(link) = text
                        .lines()
                        .map(str::trim)
                        .find(|l| l.starts_with("almend://"))
                    {
                        let _ = link_tx.send(link.to_owned());
                    }
                },
            );
            let joining = async {
                link_rx.changed().await.unwrap();
                let link =
                    PairingLink::parse(&link_rx.borrow().clone(), now_secs() as u64).unwrap();
                let stream = TcpStream::connect(addr).await.unwrap();
                let pending =
                    transport::join(stream, device, &link, "MacBook Pro", DeviceKind::Desktop)
                        .await?;
                pending.answer().await.map(|_| ())
            };
            tokio::join!(cli, joining)
        }

        struct Node2 {
            db: Arc<Mutex<Connection>>,
            stop: Arc<Notify>,
            serving: tokio::task::JoinHandle<Result<(), String>>,
        }

        impl Node2 {
            async fn stop(self) {
                self.stop.notify_waiters();
                self.serving.await.unwrap().unwrap();
            }
        }

        /// An app can drive a pairing as events and answers: the code comes out, the device
        /// joins, both sides show the same numbers, the app answers yes and the device is in.
        #[tokio::test]
        async fn an_app_drives_a_pairing_through_a_session() {
            let dir = TempDir::new("session");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let node_pub = DeviceList::members(&lock(&node.db)).unwrap()[0].keys;
            let db = node.db.clone();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let laptop = DeviceKeys::generate().unwrap();

            let mut session = control::pair_session(&dir.0, addr.to_string());
            let Some(control::PairEvent::Offer { link, expires_at }) = session.events.recv().await
            else {
                panic!("no code");
            };
            assert!(expires_at > now_secs() as u64);
            let link = PairingLink::parse(&link, now_secs() as u64).unwrap();
            let want = CheckNumbers::new(&node_pub, &laptop.public()).to_string();
            let device = {
                tokio::spawn(async move {
                    let stream = TcpStream::connect(addr).await.unwrap();
                    let pending =
                        transport::join(stream, &laptop, &link, "MacBook Pro", DeviceKind::Desktop)
                            .await?;
                    pending.answer().await.map(|_| ())
                })
            };
            let Some(control::PairEvent::Joining { name, numbers, .. }) =
                session.events.recv().await
            else {
                panic!("no joining device");
            };
            assert_eq!(name, "MacBook Pro");
            assert_eq!(numbers, want);
            session.answer(true).await;
            assert!(matches!(
                session.events.recv().await,
                Some(control::PairEvent::Paired { .. })
            ));
            device.await.unwrap().unwrap();
            let members = DeviceList::members(&lock(&db)).unwrap();
            assert_eq!(members.len(), 2);
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// The app's pairing (a session) is refused with the licence's reason when the Node's
        /// licence has ended, as `dn node pair` is, and no code is made.
        #[tokio::test]
        async fn a_session_is_refused_when_the_licence_has_ended() {
            let dir = TempDir::new("sessionended");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            add_licence(&dir.0, &SecretsConfig::InsecurePlaintext, &ended_licence());
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let Some(control::PairEvent::Ended { reason }) = session.events.recv().await else {
                panic!("expected the refusal");
            };
            assert!(
                reason.contains("can't pair devices: the Node's licence ended"),
                "{reason}"
            );
            // Nothing else follows: no code was made.
            assert!(session.events.recv().await.is_none());
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// Puts a licence bound to this Node, with room for `computers` and `phones`, in the
        /// running Node's own secret store. Its own check of the licence ran at its start; the
        /// limits are read when a device pairs.
        fn bind_limits(node: &Node, computers: u32, phones: u32) {
            let key: String = node
                .keys
                .public()
                .ed25519
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let text = licence::test_key::bound(
                &key,
                computers,
                phones,
                licence::test_key::CERT_FROM + 86_400,
                licence::test_key::CERT_FROM + 30 * 86_400,
            );
            node.secrets
                .set(&licence::licence_id(), &dn_secrets::Secret::new(text))
                .unwrap();
        }

        /// When every kind of device the licence allows is paired, a code would be useless: the
        /// app's pairing is refused with the numbers, and no code is made.
        #[tokio::test]
        async fn a_session_is_refused_when_nothing_the_licence_allows_fits() {
            let dir = TempDir::new("sessionfull");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            // Room for one computer (the Node) and no phones.
            bind_limits(&node, 1, 0);
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let first = session.events.recv().await;
            let Some(control::PairEvent::Full(full)) = first else {
                panic!("expected the refusal, got {first:?}");
            };
            assert_eq!(full.counts.computers, 1);
            assert_eq!((full.limits.computers, full.limits.phones), (1, 0));
            assert!(session.events.recv().await.is_none(), "no code was made");
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// A third computer is refused before the numbers are shown, while a phone still fits:
        /// the device is told no, the person why, and nothing is added.
        #[tokio::test]
        async fn a_third_computer_is_refused_and_a_phone_still_pairs() {
            let dir = TempDir::new("thirdcomputer");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let second = DeviceKeys::generate().unwrap();
            add_device(&dir.0, &second.public(), "MacBook Air");
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let db = node.db.clone();
            bind_limits(&node, 2, 1);
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let join = |kind: DeviceKind, link: String, name: &'static str| async move {
                let keys = DeviceKeys::generate().unwrap();
                let link = PairingLink::parse(&link, now_secs() as u64).unwrap();
                let stream = TcpStream::connect(addr).await.unwrap();
                match transport::join(stream, &keys, &link, name, kind).await {
                    Ok(pending) => pending.answer().await.map(|_| ()),
                    Err(e) => Err(e),
                }
            };
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let Some(control::PairEvent::Offer { link, .. }) = session.events.recv().await else {
                panic!("a phone still fits, so a code is made");
            };
            let device = tokio::spawn(join(DeviceKind::Desktop, link, "Work PC"));
            let Some(control::PairEvent::Full(full)) = session.events.recv().await else {
                panic!("the third computer is refused before the numbers");
            };
            assert_eq!(full.class, device_limits::Class::Computer);
            assert_eq!((full.counts.computers, full.limits.computers), (2, 2));
            assert!(device.await.unwrap().is_err(), "the device was told no");
            assert_eq!(DeviceList::members(&lock(&db)).unwrap().len(), 2);
            // A phone, with a new code, pairs.
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let Some(control::PairEvent::Offer { link, .. }) = session.events.recv().await else {
                panic!("no code");
            };
            let phone = tokio::spawn(join(DeviceKind::Phone, link, "Jo's iPhone"));
            let Some(control::PairEvent::Joining { .. }) = session.events.recv().await else {
                panic!("the phone fits");
            };
            session.answer(true).await;
            assert!(matches!(
                session.events.recv().await,
                Some(control::PairEvent::Paired { .. })
            ));
            phone.await.unwrap().unwrap();
            assert_eq!(DeviceList::members(&lock(&db)).unwrap().len(), 3);
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// Puts a licence bound to a different Node in the running Node's store.
        fn bind_to_another_node(node: &Node) {
            let text = licence::test_key::bound(
                &"cd".repeat(32),
                5,
                5,
                licence::test_key::CERT_FROM + 86_400,
                licence::test_key::CERT_FROM + 30 * 86_400,
            );
            node.secrets
                .set(&licence::licence_id(), &dn_secrets::Secret::new(text))
                .unwrap();
        }

        /// A licence bound to another Node gives none of its limits: a pairing is refused with
        /// the reason, and no code is made.
        #[tokio::test]
        async fn a_licence_bound_to_another_node_refuses_a_pairing() {
            let dir = TempDir::new("otherbound");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            bind_to_another_node(&node);
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let first = session.events.recv().await;
            let Some(control::PairEvent::Ended { reason }) = first else {
                panic!("expected the refusal, got {first:?}");
            };
            assert!(reason.contains("another Node"), "{reason}");
            assert!(session.events.recv().await.is_none(), "no code was made");
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// The licence becomes unreadable for limits after the code is shown: the joining
        /// device is refused at once and the person is told why, not left waiting for the
        /// code to expire.
        #[tokio::test]
        async fn an_unreadable_licence_at_join_time_ends_the_pairing_with_the_reason() {
            let dir = TempDir::new("unreadable");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            bind_limits(&node, 3, 1);
            let secrets = node.secrets.clone();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let Some(control::PairEvent::Offer { link, .. }) = session.events.recv().await else {
                panic!("no code");
            };
            // The licence now belongs to another Node.
            let text = licence::test_key::bound(
                &"cd".repeat(32),
                5,
                5,
                licence::test_key::CERT_FROM + 86_400,
                licence::test_key::CERT_FROM + 30 * 86_400,
            );
            secrets
                .set(&licence::licence_id(), &dn_secrets::Secret::new(text))
                .unwrap();
            let link = PairingLink::parse(&link, now_secs() as u64).unwrap();
            let device = tokio::spawn(async move {
                let keys = DeviceKeys::generate().unwrap();
                let stream = TcpStream::connect(addr).await.unwrap();
                match transport::join(stream, &keys, &link, "Work PC", DeviceKind::Desktop).await {
                    Ok(pending) => pending.answer().await.map(|_| ()),
                    Err(e) => Err(e),
                }
            });
            let event = tokio::time::timeout(Duration::from_secs(10), session.events.recv())
                .await
                .expect("the person is told at once, not when the code expires");
            let Some(control::PairEvent::Ended { reason }) = event else {
                panic!("expected the reason, got {event:?}");
            };
            assert!(reason.contains("another Node"), "{reason}");
            assert!(device.await.unwrap().is_err(), "the device was told no");
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// The room fills while the person compares the numbers (another computer is added):
        /// answering yes adds nothing, and the person is told the licence is full, typed, not
        /// as a generic failure.
        #[tokio::test]
        async fn a_room_that_fills_after_the_numbers_are_shown_is_refused_as_full() {
            let dir = TempDir::new("fills");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let db = node.db.clone();
            // The Node and one more computer.
            bind_limits(&node, 2, 1);
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut session = control::pair_session(&dir.0, addr.to_string());
            let Some(control::PairEvent::Offer { link, .. }) = session.events.recv().await else {
                panic!("no code");
            };
            let link = PairingLink::parse(&link, now_secs() as u64).unwrap();
            let device = tokio::spawn(async move {
                let keys = DeviceKeys::generate().unwrap();
                let stream = TcpStream::connect(addr).await.unwrap();
                match transport::join(stream, &keys, &link, "Work PC", DeviceKind::Desktop).await {
                    Ok(pending) => pending.answer().await.map(|_| ()),
                    Err(e) => Err(e),
                }
            });
            let Some(control::PairEvent::Joining { .. }) = session.events.recv().await else {
                panic!("the computer fits when the numbers are shown");
            };
            // Meanwhile another computer is paired.
            let other = DeviceKeys::generate().unwrap();
            DeviceList::add(
                &lock(&db),
                &other.public(),
                "MacBook Air",
                DeviceKind::Desktop,
                None,
                1,
            )
            .unwrap();
            session.answer(true).await;
            let event = session.events.recv().await;
            let Some(control::PairEvent::Full(full)) = event else {
                panic!("expected Full, got {event:?}");
            };
            assert_eq!(full.class, device_limits::Class::Computer);
            assert_eq!((full.counts.computers, full.limits.computers), (2, 2));
            assert!(device.await.unwrap().is_err(), "the device was told no");
            assert_eq!(DeviceList::members(&lock(&db)).unwrap().len(), 2);
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// Dropping the session closes the pairing, so the code stops working and a new one
        /// can be opened.
        #[tokio::test]
        async fn dropping_a_session_frees_the_pairing_for_the_next() {
            let dir = TempDir::new("sessiondrop");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut first = control::pair_session(&dir.0, addr.to_string());
            assert!(matches!(
                first.events.recv().await,
                Some(control::PairEvent::Offer { .. })
            ));
            // A second one while the first is open is refused.
            let mut second = control::pair_session(&dir.0, addr.to_string());
            assert!(matches!(
                second.events.recv().await,
                Some(control::PairEvent::Busy)
            ));
            drop(first);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let mut third = control::pair_session(&dir.0, addr.to_string());
            assert!(matches!(
                third.events.recv().await,
                Some(control::PairEvent::Offer { .. })
            ));
            stop.notify_one();
            serving.await.unwrap().unwrap();
        }

        /// #377: while the licence has ended, `dn node pair` is refused. A new licence added
        /// to the running Node with `dn node licence add` lets it sync again at once.
        #[tokio::test]
        async fn a_new_licence_on_a_running_node_ends_the_refusal() {
            let dir = TempDir::new("relicence");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node_key = {
                let node = started(&dir.0).await;
                let conn = lock(&node.db);
                DeviceList::members(&conn).unwrap()[0].keys.ed25519
            };
            let laptop = DeviceKeys::generate().unwrap();
            add_device(&dir.0, &laptop.public(), "MacBook Pro");
            add_licence(&dir.0, &SecretsConfig::InsecurePlaintext, &ended_licence());
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));

            let refused = control::client_pair(
                &dir.0,
                addr.to_string(),
                |_, _, _| panic!("no pairing should start"),
                |_| {},
            )
            .await
            .unwrap_err();
            assert!(
                refused.contains("can't pair devices: the Node's licence ended"),
                "{refused}"
            );

            let junk = dir.0.join("junk.json");
            std::fs::write(&junk, "not a licence").unwrap();
            let err = licence_add_command(&dir.0, &junk).await.unwrap_err();
            assert!(err.contains("Nothing was changed"), "{err}");

            let file = dir.0.join("pro.json");
            std::fs::write(&file, licence::test_key::pro()).unwrap();
            licence_add_command(&dir.0, &file).await.unwrap();
            let mut synced = false;
            for _ in 0..50 {
                let replies = request(addr, &laptop, &node_key, &[sync_start()])
                    .await
                    .unwrap();
                if !matches!(replies[0], Message::Refused { .. }) {
                    synced = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(synced, "sync is allowed again once the licence is added");
            stop.notify_waiters();
            serving.await.unwrap().unwrap();
        }

        /// #309: `dn node devices` lists the device, `dn node remove-device` removes it for
        /// good (it can't connect again), and the Node itself can't be removed that way.
        #[tokio::test]
        async fn dn_node_remove_device_removes_it_for_good() {
            let dir = TempDir::new("remove");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let (cli, device, node) = pair_with(&dir.0, &laptop, true).await;
            cli.unwrap();
            device.unwrap();

            let control::Reply::Devices { devices } =
                control::client_request(&dir.0, &control::Request::Devices)
                    .await
                    .unwrap()
            else {
                panic!("expected the device list");
            };
            let row = devices.iter().find(|d| d.name == "MacBook Pro").unwrap();
            let node_row = devices.iter().find(|d| d.kind == "node").unwrap();
            assert!(
                control::client_request(
                    &dir.0,
                    &control::Request::RemoveDevice {
                        id: node_row.id.clone()
                    }
                )
                .await
                .unwrap_err()
                .contains("delete-all")
            );
            let removed = control::client_request(
                &dir.0,
                &control::Request::RemoveDevice { id: row.id.clone() },
            )
            .await
            .unwrap();
            assert_eq!(
                removed,
                control::Reply::Removed {
                    name: "MacBook Pro".into()
                }
            );
            let members = DeviceList::members(&lock(&node.db)).unwrap();
            assert!(!members.iter().any(|d| d.keys == laptop.public()));
            // Removing it again names the list to check.
            assert!(
                control::client_request(
                    &dir.0,
                    &control::Request::RemoveDevice { id: row.id.clone() }
                )
                .await
                .unwrap_err()
                .contains("dn node devices")
            );
            node.stop().await;
        }

        #[tokio::test]
        async fn dn_node_rotate_records_key_reseals_and_the_node_restarts_with_the_new_key() {
            let dir = TempDir::new("rotate");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            assert_eq!(node.records.keys().current(), 1, "made on the first start");
            let (db, secrets) = (node.db.clone(), node.secrets.clone());
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let mut shown = Vec::new();
            let key = control::client_rotate(&dir.0, |t| shown.push(t.to_owned()))
                .await
                .unwrap();
            assert_eq!(key, 2);
            assert_eq!(shown, ["Re-sealing with key 2: 0 left"]);
            let records_key = |n: u32| dn_secrets::SecretId::device(format!("records.{n}"));
            assert!(
                secrets.get(&records_key(1)).unwrap().is_none(),
                "old key deleted"
            );
            assert!(secrets.get(&records_key(2)).unwrap().is_some());
            Node2 { db, stop, serving }.stop().await;
            let again = started(&dir.0).await;
            assert_eq!(again.records.keys().current(), 2);
            drop(again);
            // A secret store without the key is an error at start; no new key replaces it.
            secrets.delete(&records_key(2)).unwrap();
            let err = Node::start(&dir.0, Vec::new(), &no_env)
                .await
                .err()
                .unwrap();
            assert!(err.contains("records.2"), "{err}");
            assert!(secrets.get(&records_key(2)).unwrap().is_none());
        }

        #[tokio::test]
        async fn dn_node_pair_adds_a_device_only_after_the_numbers_are_confirmed() {
            let dir = TempDir::new("pair");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let (cli, device, node) = pair_with(&dir.0, &laptop, true).await;
            assert_eq!(cli.unwrap(), "MacBook Pro");
            device.unwrap();
            let members = DeviceList::members(&lock(&node.db)).unwrap();
            assert!(members.iter().any(|d| d.keys == laptop.public()));
            node.stop().await;
        }

        #[tokio::test]
        async fn answering_no_adds_nothing() {
            let dir = TempDir::new("decline");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let (cli, device, node) = pair_with(&dir.0, &laptop, false).await;
            assert!(cli.unwrap_err().contains("Nothing was added"));
            assert!(matches!(device, Err(SyncError::Declined)));
            assert_eq!(DeviceList::members(&lock(&node.db)).unwrap().len(), 1);
            node.stop().await;
        }

        /// A device as the app is: its own store, keys in its secret store, sync logging on.
        struct App {
            keys: DeviceKeys,
            db: Mutex<Connection>,
            secrets: dn_secrets::MemoryStore,
        }

        impl App {
            fn new() -> Self {
                let conn =
                    dn_store::open_in_memory(&[MigrationSet::new("sync", dn_sync::migrations())])
                        .unwrap();
                dn_store::sync_rows::enable(&conn).unwrap();
                Self {
                    keys: DeviceKeys::generate().unwrap(),
                    db: Mutex::new(conn),
                    secrets: dn_secrets::MemoryStore::new(),
                }
            }

            /// One sync round over TCP, as the app's background task runs it.
            async fn sync(
                &self,
                addr: SocketAddr,
                node: &PublicIdentity,
            ) -> Result<dn_sync_engine::session::Report, SyncError> {
                let stream = TcpStream::connect(addr).await?;
                let mut ch = transport::connect(stream, &self.keys, &node.ed25519).await?;
                let cols = dn_sync_engine::records::store_collections();
                let now = || dn_store::now_ms() as u64;
                let dev = dn_sync_engine::session::Device {
                    db: &self.db,
                    store: &self.secrets,
                    me: &self.keys,
                    node,
                    collections: &cols,
                    now_ms: &now,
                };
                let report = dn_sync_engine::session::run(&mut ch, &dev).await;
                let _ = ch.close().await;
                report
            }

            fn titles(&self) -> Vec<String> {
                let mut v: Vec<String> = dn_store::chat::list_conversations(&lock(&self.db))
                    .unwrap()
                    .into_iter()
                    .map(|c| c.title)
                    .collect();
                v.sort();
                v
            }

            fn new_chat(&self, title: &str) -> dn_core::Id {
                let conn = lock(&self.db);
                let c = dn_store::chat::create_conversation(&conn, title).unwrap();
                dn_store::chat::add_message(
                    &conn,
                    c.id,
                    dn_store::chat::NewMessage::user_text(format!("About {title}")),
                )
                .unwrap();
                c.id
            }
        }

        /// End to end over the real transport: `dn node run`, two devices paired with
        /// `dn node pair`, edits going both ways, a removal that rotates the key, and a
        /// restart of the Node.
        #[tokio::test]
        async fn two_devices_sync_through_a_running_node() {
            let dir = TempDir::new("e2e");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let node_pub = DeviceList::members(&lock(&node.db)).unwrap()[0].keys;
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            let (laptop, phone) = (App::new(), App::new());

            // Before pairing, the Node refuses to sync.
            assert!(laptop.sync(addr, &node_pub).await.is_err());

            for app in [&laptop, &phone] {
                let (cli, joined) = pair_one(&dir.0, addr, &node_pub, &app.keys, true).await;
                cli.unwrap();
                joined.unwrap();
            }

            let chat = laptop.new_chat("Trip");
            let r = laptop.sync(addr, &node_pub).await.unwrap();
            assert!(r.pushed > 0);
            let r = phone.sync(addr, &node_pub).await.unwrap();
            assert!(r.applied > 0);
            assert_eq!(phone.titles(), ["Trip"]);
            assert_eq!(
                dn_store::chat::list_messages(&lock(&phone.db), chat)
                    .unwrap()
                    .len(),
                1
            );
            dn_store::chat::rename_conversation(&lock(&phone.db), chat, "Trip in May").unwrap();
            phone.sync(addr, &node_pub).await.unwrap();
            laptop.sync(addr, &node_pub).await.unwrap();
            assert_eq!(laptop.titles(), ["Trip in May"]);

            // The laptop removes the phone: the phone can't sync any more.
            let stream = TcpStream::connect(addr).await.unwrap();
            let mut ch = transport::connect(stream, &laptop.keys, &node_pub.ed25519)
                .await
                .unwrap();
            ch.send(&Message::RemoveDevice {
                id: phone.keys.id().to_hex(),
            })
            .await
            .unwrap();
            assert_eq!(ch.recv().await.unwrap(), Message::Done);
            let _ = ch.close().await;
            phone.new_chat("After removal");
            let err = phone.sync(addr, &node_pub).await.unwrap_err();
            assert!(matches!(err, SyncError::Refused(_)), "{err}");

            // The Node restarts with the same group; the laptop syncs under the new key.
            stop.notify_waiters();
            serving.await.unwrap().unwrap();
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            laptop.new_chat("Packing list");
            laptop.sync(addr, &node_pub).await.unwrap();
            assert!(phone.sync(addr, &node_pub).await.is_err());
            assert_eq!(laptop.titles(), ["Packing list", "Trip in May"]);
            stop.notify_waiters();
            serving.await.unwrap().unwrap();
        }

        #[tokio::test]
        async fn one_pairing_at_a_time_and_closing_it_ends_the_code() {
            let dir = TempDir::new("one");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            // The first `dn node pair` holds the code open until it's dropped.
            let (shown_tx, shown_rx) = tokio::sync::oneshot::channel();
            let mut shown_tx = Some(shown_tx);
            let first = tokio::spawn({
                let dir = dir.0.clone();
                async move {
                    control::client_pair(
                        &dir,
                        addr.to_string(),
                        |_, _, _| false,
                        move |_| {
                            if let Some(tx) = shown_tx.take() {
                                let _ = tx.send(());
                            }
                        },
                    )
                    .await
                }
            });
            shown_rx.await.unwrap();
            let second =
                control::client_pair(&dir.0, addr.to_string(), |_, _, _| true, |_| {}).await;
            assert!(second.unwrap_err().contains("already open"));
            first.abort();
            let _ = first.await;
            // With no pairing open, an unknown device is refused again.
            let stranger = DeviceKeys::generate().unwrap();
            let node_key = {
                let conn = dn_store::open(
                    &dir.0.join(config::DATABASE_FILE),
                    &[
                        MigrationSet::new("sync", dn_sync::migrations()),
                        MigrationSet::new("jobs", dn_jobs::migrations()),
                    ],
                )
                .unwrap();
                DeviceList::members(&conn).unwrap()[0].keys.ed25519
            };
            let mut refused = false;
            for _ in 0..50 {
                if ask_status(addr, &stranger, &node_key).await.is_err() {
                    refused = true;
                    break;
                }
            }
            assert!(refused);
            let third = control::client_pair(&dir.0, addr.to_string(), |_, _, _| false, |_| {});
            // A new pairing can start once the first one closed.
            let third = tokio::time::timeout(Duration::from_millis(500), third).await;
            assert!(third.is_err(), "it waits for a device, so it's still open");
            stop.notify_waiters();
            serving.await.unwrap().unwrap();
        }

        /// A running Node with `laptop` (a desktop) paired. Returns its address, key, and the
        /// handle to stop it.
        async fn serving_with(
            dir: &Path,
            members: &[(&DeviceKeys, &str, DeviceKind)],
        ) -> (SocketAddr, [u8; 32], PublicIdentity, Node2) {
            let node_pub = {
                let node = started(dir).await;
                let conn = lock(&node.db);
                DeviceList::members(&conn).unwrap()[0].keys
            };
            {
                let conn = dn_store::open(
                    &dir.join(config::DATABASE_FILE),
                    &[
                        MigrationSet::new("sync", dn_sync::migrations()),
                        MigrationSet::new("jobs", dn_jobs::migrations()),
                    ],
                )
                .unwrap();
                for (keys, name, kind) in members {
                    DeviceList::add(&conn, &keys.public(), name, *kind, None, 1).unwrap();
                }
            }
            let node = started(dir).await;
            let addr = node.local_addr().unwrap();
            let db = node.db.clone();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));
            (
                addr,
                node_pub.ed25519,
                node_pub,
                Node2 { db, stop, serving },
            )
        }

        async fn member(
            addr: SocketAddr,
            keys: &DeviceKeys,
            node: &[u8; 32],
        ) -> transport::Channel<TcpStream> {
            let stream = TcpStream::connect(addr).await.unwrap();
            transport::connect(stream, keys, node).await.unwrap()
        }

        async fn progress(
            addr: SocketAddr,
            keys: &DeviceKeys,
            node: &[u8; 32],
        ) -> transport::PairProgress {
            let mut ch = member(addr, keys, node).await;
            node_wire::request_pair_progress(&mut ch).await.unwrap()
        }

        /// Until `want` says so; a joining device needs a moment to reach the Node.
        async fn progress_until(
            addr: SocketAddr,
            keys: &DeviceKeys,
            node: &[u8; 32],
            want: impl Fn(&transport::PairProgress) -> bool,
        ) -> transport::PairProgress {
            for _ in 0..100 {
                let p = progress(addr, keys, node).await;
                if want(&p) {
                    return p;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!(
                "the pairing never got there: {:?}",
                progress(addr, keys, node).await
            );
        }

        async fn open(
            addr: SocketAddr,
            keys: &DeviceKeys,
            node: &[u8; 32],
        ) -> node_wire::PairStartOutcome {
            let mut ch = member(addr, keys, node).await;
            node_wire::send_pair_start(&mut ch, Some(addr.to_string()), None)
                .await
                .unwrap()
        }

        fn link_of(offer: node_wire::PairStartOutcome) -> PairingLink {
            let node_wire::PairStartOutcome::Offer { link, expires_at } = offer else {
                panic!("expected a code: {offer:?}");
            };
            assert!(expires_at > now_secs() as u64);
            PairingLink::parse(link.as_str(), now_secs() as u64).unwrap()
        }

        /// ADR-0014 §2: a paired desktop opens the pairing, a phone joins with the code, and
        /// the desktop that opened it confirms the numbers.
        #[tokio::test]
        async fn a_paired_desktop_opens_a_pairing_and_confirms_the_numbers() {
            let dir = TempDir::new("ap-ok");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let phone = DeviceKeys::generate().unwrap();
            let (addr, node_key, node_pub, node) =
                serving_with(&dir.0, &[(&laptop, "MacBook Pro", DeviceKind::Desktop)]).await;
            assert_eq!(
                progress(addr, &laptop, &node_key).await,
                transport::PairProgress::None
            );
            let link = link_of(open(addr, &laptop, &node_key).await);
            assert!(matches!(
                progress(addr, &laptop, &node_key).await,
                transport::PairProgress::Waiting { .. }
            ));
            let phone_pub = phone.public();
            let joining = tokio::spawn({
                async move {
                    let stream = TcpStream::connect(addr).await.unwrap();
                    let pending =
                        transport::join(stream, &phone, &link, "Work phone", DeviceKind::Phone)
                            .await?;
                    pending.answer().await.map(|_| ())
                }
            });
            let want = CheckNumbers::new(&node_pub, &phone_pub).to_string();
            let seen = progress_until(addr, &laptop, &node_key, |p| {
                matches!(p, transport::PairProgress::Joining { .. })
            })
            .await;
            let transport::PairProgress::Joining {
                name,
                kind,
                numbers,
                attempt,
            } = seen
            else {
                unreachable!()
            };
            assert_eq!((name.as_str(), kind.as_str()), ("Work phone", "phone"));
            assert_eq!(numbers, want, "the desktop shows what the phone shows");
            let mut ch = member(addr, &laptop, &node_key).await;
            let done = node_wire::send_pair_answer(&mut ch, true, &attempt, &numbers)
                .await
                .unwrap();
            assert_eq!(
                done,
                transport::PairProgress::Paired {
                    name: "Work phone".into()
                }
            );
            joining.await.unwrap().unwrap();
            let members = DeviceList::members(&lock(&node.db)).unwrap();
            assert!(
                members
                    .iter()
                    .any(|d| d.name == "Work phone" && d.kind == DeviceKind::Phone)
            );
            node.stop().await;
        }

        #[tokio::test]
        async fn a_no_from_the_desktop_adds_nothing() {
            let dir = TempDir::new("ap-no");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let phone = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) =
                serving_with(&dir.0, &[(&laptop, "MacBook Pro", DeviceKind::Desktop)]).await;
            let link = link_of(open(addr, &laptop, &node_key).await);
            let joining = tokio::spawn({
                async move {
                    let stream = TcpStream::connect(addr).await.unwrap();
                    let pending =
                        transport::join(stream, &phone, &link, "Work phone", DeviceKind::Phone)
                            .await?;
                    pending.answer().await.map(|_| ())
                }
            });
            let transport::PairProgress::Joining {
                numbers, attempt, ..
            } = progress_until(addr, &laptop, &node_key, |p| {
                matches!(p, transport::PairProgress::Joining { .. })
            })
            .await
            else {
                unreachable!()
            };
            let mut ch = member(addr, &laptop, &node_key).await;
            assert_eq!(
                node_wire::send_pair_answer(&mut ch, false, &attempt, &numbers)
                    .await
                    .unwrap(),
                transport::PairProgress::Declined
            );
            assert!(joining.await.unwrap().is_err());
            assert_eq!(DeviceList::members(&lock(&node.db)).unwrap().len(), 2);
            node.stop().await;
        }

        /// The answer is for the attempt and numbers on screen: a "yes" from an earlier attempt,
        /// even for the very same device and numbers, or for other numbers, confirms nothing.
        #[tokio::test]
        async fn an_answer_for_an_earlier_attempt_or_other_numbers_is_refused() {
            let dir = TempDir::new("ap-stale");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let phone = Arc::new(DeviceKeys::generate().unwrap());
            let (addr, node_key, _, node) =
                serving_with(&dir.0, &[(&laptop, "MacBook Pro", DeviceKind::Desktop)]).await;
            let joiner = |link: PairingLink| {
                let phone = phone.clone();
                tokio::spawn(async move {
                    let stream = TcpStream::connect(addr).await.unwrap();
                    let pending =
                        transport::join(stream, &phone, &link, "Work phone", DeviceKind::Phone)
                            .await?;
                    pending.answer().await.map(|_| ())
                })
            };
            let joining =
                |p: &transport::PairProgress| matches!(p, transport::PairProgress::Joining { .. });
            let wanted = |p: transport::PairProgress| match p {
                transport::PairProgress::Joining {
                    numbers, attempt, ..
                } => (attempt, numbers),
                other => panic!("expected numbers to compare: {other:?}"),
            };

            // First attempt: shown, then answered "no" (so it is over).
            let first = joiner(link_of(open(addr, &laptop, &node_key).await));
            let (old_attempt, old_numbers) =
                wanted(progress_until(addr, &laptop, &node_key, joining).await);
            let mut ch = member(addr, &laptop, &node_key).await;
            node_wire::send_pair_answer(&mut ch, false, &old_attempt, &old_numbers)
                .await
                .unwrap();
            assert!(first.await.unwrap().is_err());

            // Second attempt, by the same device (so the same numbers).
            let second = joiner(link_of(open(addr, &laptop, &node_key).await));
            let (attempt, numbers) =
                wanted(progress_until(addr, &laptop, &node_key, joining).await);
            assert_eq!(
                numbers, old_numbers,
                "the same device shows the same numbers"
            );
            assert_ne!(attempt, old_attempt);

            // The earlier attempt's "yes" changes nothing: still waiting on the same numbers.
            let mut ch = member(addr, &laptop, &node_key).await;
            let stale = node_wire::send_pair_answer(&mut ch, true, &old_attempt, &numbers)
                .await
                .unwrap();
            assert!(
                matches!(stale, transport::PairProgress::Joining { .. }),
                "{stale:?}"
            );
            // So does a "yes" for other numbers on the current attempt.
            let other = node_wire::send_pair_answer(&mut ch, true, &attempt, "0000 0000 0000")
                .await
                .unwrap();
            assert!(
                matches!(other, transport::PairProgress::Joining { .. }),
                "{other:?}"
            );
            assert_eq!(DeviceList::members(&lock(&node.db)).unwrap().len(), 2);
            // The answer for this attempt and these numbers is acted on.
            let done = node_wire::send_pair_answer(&mut ch, true, &attempt, &numbers)
                .await
                .unwrap();
            assert_eq!(
                done,
                transport::PairProgress::Paired {
                    name: "Work phone".into()
                }
            );
            second.await.unwrap().unwrap();
            node.stop().await;
        }

        /// A device that proved the code and isn't answered for would hold the Node's one
        /// pairing for ever: it is declined after a limit.
        #[tokio::test]
        async fn numbers_nobody_answers_are_declined() {
            let dir = TempDir::new("ap-sil");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let phone = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) =
                serving_with(&dir.0, &[(&laptop, "MacBook Pro", DeviceKind::Desktop)]).await;
            let link = link_of(open(addr, &laptop, &node_key).await);
            let joining = tokio::spawn({
                async move {
                    let stream = TcpStream::connect(addr).await.unwrap();
                    let pending =
                        transport::join(stream, &phone, &link, "Work phone", DeviceKind::Phone)
                            .await?;
                    pending.answer().await.map(|_| ())
                }
            });
            progress_until(addr, &laptop, &node_key, |p| {
                matches!(p, transport::PairProgress::Joining { .. })
            })
            .await;
            let ended = progress_until(addr, &laptop, &node_key, |p| {
                !matches!(p, transport::PairProgress::Joining { .. })
            })
            .await;
            assert_eq!(ended, transport::PairProgress::Declined);
            assert!(joining.await.unwrap().is_err());
            // And the Node takes a new pairing again.
            assert!(matches!(
                open(addr, &laptop, &node_key).await,
                node_wire::PairStartOutcome::Offer { .. }
            ));
            node.stop().await;
        }

        /// A phone, or another Node, can't open a pairing: only a computer can.
        #[tokio::test]
        async fn a_node_cant_open_a_pairing_either() {
            let dir = TempDir::new("ap-node-kind");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let other_node = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) =
                serving_with(&dir.0, &[(&other_node, "Second Node", DeviceKind::Node)]).await;
            let refused = open(addr, &other_node, &node_key).await;
            assert!(
                matches!(&refused, node_wire::PairStartOutcome::Refused { reason, detail }
                    if reason == node_wire::PAIR_KIND && detail.is_some()),
                "{refused:?}"
            );
            // Nothing was opened for it to see.
            assert_eq!(
                progress(addr, &other_node, &node_key).await,
                transport::PairProgress::None
            );
            node.stop().await;
        }

        /// While the Node's licence has ended it refuses to open a pairing, says so with the
        /// licence code and a sentence, and opens nothing.
        #[tokio::test]
        async fn an_ended_licence_refuses_a_pairing_from_the_app() {
            let dir = TempDir::new("ap-licence");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node_key = {
                let node = started(&dir.0).await;
                let conn = lock(&node.db);
                DeviceList::members(&conn).unwrap()[0].keys.ed25519
            };
            let laptop = DeviceKeys::generate().unwrap();
            add_device(&dir.0, &laptop.public(), "MacBook Pro");
            add_licence(&dir.0, &SecretsConfig::InsecurePlaintext, &ended_licence());
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));

            let refused = open(addr, &laptop, &node_key).await;
            let node_wire::PairStartOutcome::Refused { reason, detail } = refused else {
                panic!("expected a refusal: {refused:?}");
            };
            assert_eq!(reason, node_wire::PAIR_LICENCE);
            assert_eq!(
                detail.as_deref(),
                Some("Pairing is off while the Node's licence can't be used.")
            );
            assert_eq!(
                progress(addr, &laptop, &node_key).await,
                transport::PairProgress::None
            );
            stop.notify_waiters();
            serving.await.unwrap().unwrap();
        }

        /// When every kind of device the licence allows is paired, a paired desktop's request
        /// for a code is refused with its own code (`full`) and the numbers in a sentence,
        /// and opens nothing, as `dn node pair` is.
        #[tokio::test]
        async fn a_pairing_from_the_app_is_refused_when_the_licence_has_no_room() {
            let dir = TempDir::new("ap-full");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let node_key = {
                let node = started(&dir.0).await;
                let conn = lock(&node.db);
                DeviceList::members(&conn).unwrap()[0].keys.ed25519
            };
            let laptop = DeviceKeys::generate().unwrap();
            add_device(&dir.0, &laptop.public(), "MacBook Pro");
            let node = started(&dir.0).await;
            let addr = node.local_addr().unwrap();
            // The Node and the laptop fill the two computers; no phones are allowed.
            bind_limits(&node, 2, 0);
            let stop = Arc::new(Notify::new());
            let serving = tokio::spawn(node.serve(stop.clone()));

            let refused = open(addr, &laptop, &node_key).await;
            let node_wire::PairStartOutcome::Refused { reason, detail } = refused else {
                panic!("expected a refusal: {refused:?}");
            };
            assert_eq!(reason, node_wire::PAIR_FULL);
            assert!(
                detail
                    .as_deref()
                    .unwrap_or_default()
                    .contains("room for 2 computers"),
                "{detail:?}"
            );
            assert_eq!(
                progress(addr, &laptop, &node_key).await,
                transport::PairProgress::None
            );
            stop.notify_waiters();
            serving.await.unwrap().unwrap();
        }

        #[tokio::test]
        async fn only_the_desktop_that_opened_a_pairing_sees_it_and_only_one_is_open() {
            let dir = TempDir::new("ap-own");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let other = DeviceKeys::generate().unwrap();
            let phone = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) = serving_with(
                &dir.0,
                &[
                    (&laptop, "MacBook Pro", DeviceKind::Desktop),
                    (&other, "Mac mini", DeviceKind::Desktop),
                    (&phone, "Work phone", DeviceKind::Phone),
                ],
            )
            .await;
            // A phone can't open one.
            let refused = open(addr, &phone, &node_key).await;
            assert!(
                matches!(&refused, node_wire::PairStartOutcome::Refused { reason, .. } if reason == node_wire::PAIR_KIND),
                "{refused:?}"
            );
            let first = open(addr, &laptop, &node_key).await;
            assert!(matches!(first, node_wire::PairStartOutcome::Offer { .. }));
            // Another desktop is told the Node is busy, sees nothing, and can't answer or close it.
            let busy = open(addr, &other, &node_key).await;
            assert!(
                matches!(&busy, node_wire::PairStartOutcome::Refused { reason, .. } if reason == node_wire::PAIR_BUSY),
                "{busy:?}"
            );
            assert_eq!(
                progress(addr, &other, &node_key).await,
                transport::PairProgress::None
            );
            let mut ch = member(addr, &other, &node_key).await;
            assert_eq!(
                node_wire::send_pair_answer(&mut ch, true, "a", "1 2 3")
                    .await
                    .unwrap(),
                transport::PairProgress::None
            );
            node_wire::send_pair_cancel(&mut ch).await.unwrap();
            assert!(matches!(
                progress(addr, &laptop, &node_key).await,
                transport::PairProgress::Waiting { .. }
            ));
            // `dn node pair` is told the same.
            let cli = control::client_pair(&dir.0, addr.to_string(), |_, _, _| true, |_| {}).await;
            assert!(cli.unwrap_err().contains("already open"));
            // Closing it by its owner ends the code, and a new one can open.
            let mut ch = member(addr, &laptop, &node_key).await;
            node_wire::send_pair_cancel(&mut ch).await.unwrap();
            assert_eq!(
                progress(addr, &laptop, &node_key).await,
                transport::PairProgress::None
            );
            let mut reopened = false;
            for _ in 0..50 {
                if matches!(
                    open(addr, &other, &node_key).await,
                    node_wire::PairStartOutcome::Offer { .. }
                ) {
                    reopened = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(reopened, "the Node's pairing slot is free again");
            node.stop().await;
        }

        /// A screen that lost track of its code asks again: the desktop's own open pairing is
        /// closed for the new one, and a cancel frees the Node's slot before it answers.
        #[tokio::test]
        async fn a_desktop_can_ask_again_while_its_own_pairing_is_open() {
            let dir = TempDir::new("ap-again");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) =
                serving_with(&dir.0, &[(&laptop, "MacBook Pro", DeviceKind::Desktop)]).await;
            let text = |o: node_wire::PairStartOutcome| match o {
                node_wire::PairStartOutcome::Offer { link, .. } => link.into_string(),
                other => panic!("expected a code: {other:?}"),
            };
            let first = text(open(addr, &laptop, &node_key).await);
            let second = text(open(addr, &laptop, &node_key).await);
            assert_ne!(first, second, "a new code, the old one closed");
            let mut ch = member(addr, &laptop, &node_key).await;
            node_wire::send_pair_cancel(&mut ch).await.unwrap();
            // No waiting: the slot is free when the cancel is answered.
            assert!(matches!(
                open(addr, &laptop, &node_key).await,
                node_wire::PairStartOutcome::Offer { .. }
            ));
            node.stop().await;
        }

        /// A desktop removed while its pairing is open loses the pairing and its code.
        #[tokio::test]
        async fn removing_the_desktop_that_opened_a_pairing_closes_it() {
            let dir = TempDir::new("ap-rm");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let other = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) = serving_with(
                &dir.0,
                &[
                    (&laptop, "MacBook Pro", DeviceKind::Desktop),
                    (&other, "Mac mini", DeviceKind::Desktop),
                ],
            )
            .await;
            assert!(matches!(
                open(addr, &laptop, &node_key).await,
                node_wire::PairStartOutcome::Offer { .. }
            ));
            let mut ch = member(addr, &other, &node_key).await;
            ch.send(&Message::RemoveDevice {
                id: laptop.id().to_hex(),
            })
            .await
            .unwrap();
            assert_eq!(ch.recv().await.unwrap(), Message::Done);
            // The Node's slot is free again at once.
            let mut reopened = false;
            for _ in 0..50 {
                if matches!(
                    open(addr, &other, &node_key).await,
                    node_wire::PairStartOutcome::Offer { .. }
                ) {
                    reopened = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert!(reopened);
            node.stop().await;
        }

        /// Five wrong proofs close the code (it can't be guessed at); the desktop is told
        /// the code stopped working, not that it ran out.
        #[tokio::test]
        async fn a_code_that_was_tried_wrongly_too_often_is_reported_as_locked() {
            let dir = TempDir::new("ap-lck");
            init(&dir.0, SecretsConfig::InsecurePlaintext);
            let laptop = DeviceKeys::generate().unwrap();
            let (addr, node_key, _, node) =
                serving_with(&dir.0, &[(&laptop, "MacBook Pro", DeviceKind::Desktop)]).await;
            let node_wire::PairStartOutcome::Offer { link, .. } =
                open(addr, &laptop, &node_key).await
            else {
                panic!("expected a code");
            };
            let link = link.into_string();
            // The same link with another secret: every try has a wrong proof.
            let forged = link
                .split('&')
                .map(|part| {
                    if part.starts_with("s=") {
                        format!("s={}", dn_sync::b64::encode(&[9; 16]))
                    } else {
                        part.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("&");
            let forged = PairingLink::parse(&forged, now_secs() as u64).unwrap();
            for _ in 0..dn_sync_engine::node_pairing::MAX_WRONG_PROOFS {
                let stranger = DeviceKeys::generate().unwrap();
                let stream = TcpStream::connect(addr).await.unwrap();
                // The device can't tell until the Node answers: the proof was wrong.
                let pending =
                    transport::join(stream, &stranger, &forged, "Intruder", DeviceKind::Phone)
                        .await
                        .unwrap();
                assert!(pending.answer().await.is_err());
            }
            let seen = progress_until(addr, &laptop, &node_key, |p| {
                !matches!(p, transport::PairProgress::Waiting { .. })
            })
            .await;
            assert_eq!(seen, transport::PairProgress::Locked);
            node.stop().await;
        }

        #[test]
        fn the_address_must_be_one_devices_can_reach() {
            let config = |listen: &str| {
                NodeConfig::new(
                    "N".into(),
                    listen.parse().unwrap(),
                    SecretsConfig::InsecurePlaintext,
                    "UTC".into(),
                )
                .unwrap()
            };
            assert!(
                pair_address(&config("0.0.0.0:7443"), None)
                    .unwrap_err()
                    .contains("--address")
            );
            assert_eq!(
                pair_address(&config("192.168.1.20:7443"), None).unwrap(),
                "192.168.1.20:7443"
            );
            assert_eq!(
                pair_address(&config("0.0.0.0:7443"), Some("nas:7443".into())).unwrap(),
                "nas:7443"
            );
        }
    }
}
