//! Process-wide state shared by IPC commands.

use crate::agent::Agent;
use crate::error::{IpcError, IpcResult};
use crate::models::ModelRegistry;
use crate::secrets::{Keys, Secret};
use crate::settings::{self, Settings};
use dn_agent::{CancelToken, NoTools, ToolExecutor};
use dn_core::Id;
use dn_store::{Connection, MigrationSet, chat as store};
use dn_tools::{ApprovalDecision, ApprovalPrompt, ApprovalRequest};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// dn-tools' secret store over the keychain that also records each id it writes in
/// `app_mcp_secret_ids` (T-STORE-11), so a later "Delete all local data" can find it.
struct TrackedMcpSecrets {
    inner: dn_tools::DnSecrets,
    state: std::sync::Weak<AppState>,
    /// `AppState::mcp_epoch` when made; writes are refused once it changes.
    epoch: u64,
}

impl dn_tools::SecretStore for TrackedMcpSecrets {
    fn get(&self, id: &str) -> Result<Option<String>, dn_tools::secrets::SecretError> {
        self.inner.get(id)
    }
    fn set(&self, id: &str, value: &str) -> Result<(), dn_tools::secrets::SecretError> {
        // Record first: an id we fail to record could outlive a wipe.
        if let Some(st) = self.state.upgrade() {
            if st.mcp_epoch.load(Ordering::SeqCst) != self.epoch {
                return Err(dn_tools::secrets::SecretError(
                    "local data was deleted; not storing tool-server credentials".into(),
                ));
            }
            let db = st
                .db()
                .map_err(|e| dn_tools::secrets::SecretError(e.message))?;
            settings::record_mcp_secret_id(&db, id)
                .map_err(|e| dn_tools::secrets::SecretError(e.to_string()))?;
        }
        self.inner.set(id, value)
    }
    fn delete(&self, id: &str) -> Result<(), dn_tools::secrets::SecretError> {
        self.inner.delete(id)
    }
}

/// How long "Delete all local data" waits for cancelled replies to end (shorter in tests).
const REPLY_STOP_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(5)
};

/// Key-store id of the Hugging Face token (`dn_models::hub::hf_token_secret()`).
pub const HF_TOKEN_PROVIDER_ID: &str = "huggingface";

/// Keychain ids (dn-tools secret ids) an MCP server config refers to: secret env vars and
/// headers, and the OAuth token set.
pub fn mcp_secret_ids(servers: &[dn_tools::McpServerConfig]) -> Vec<String> {
    use dn_tools::{McpTransport, ValueRef};
    let mut out = Vec::new();
    for s in servers {
        let refs: Vec<&ValueRef> = match &s.transport {
            McpTransport::Stdio { env, .. } => env.values().collect(),
            McpTransport::StreamableHttp { headers, oauth, .. } => {
                if let Some(o) = oauth {
                    out.push(o.credential_secret_id.clone());
                    out.extend(o.client_secret_id.clone());
                }
                headers.values().collect()
            }
        };
        for r in refs {
            if let ValueRef::Secret { secret_id } = r {
                out.push(secret_id.clone());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Every migration set the app composes into its database. Add a crate's
/// `migrations()` here when the app starts using that crate's tables.
pub fn migration_sets() -> Vec<MigrationSet> {
    let mut sets = vec![
        MigrationSet::new("app", settings::migrations()),
        MigrationSet::new("app_skills", crate::skills::migrations()),
        MigrationSet::new("app_chat_thinking", crate::chat_thinking::migrations()),
        MigrationSet::new("tool_ledger", dn_tools::migrations()),
        MigrationSet::new("tool_result", dn_tools::results::migrations()),
        MigrationSet::new("artifact", dn_artifacts::migrations()),
        MigrationSet::new("knowledge", dn_knowledge::migrations()),
        MigrationSet::new("memory", dn_memory::migrations()),
        MigrationSet::new("sync", dn_sync::migrations()),
        MigrationSet::new("app_addons", crate::addons::store::migrations()),
        MigrationSet::new("jobs", dn_jobs::migrations()),
        MigrationSet::new("app_runs", crate::runs::migrations()),
        MigrationSet::new("app_chat_files", crate::chat_files::migrations()),
        MigrationSet::new("data_def", dn_data::definitions::store::migrations()),
        MigrationSet::new("app_chat_profile", crate::chat_profile::migrations()),
        MigrationSet::new("oml", dn_oml::migrations()),
    ];
    sets.extend(crate::node_host::migration_sets());
    sets
}

/// Tool-runtime traffic to the UI: approval cards (design-system §4) and MCP server status.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolEvent {
    Requested {
        prompt: ApprovalPrompt,
    },
    /// Answered (`expired: false`), or timed out / abandoned because its run ended or was
    /// stopped (`expired: true`): remove the card.
    Resolved {
        request_id: Id,
        expired: bool,
    },
    McpServer {
        status: McpServerStatus,
    },
    /// The server was removed from settings.
    McpServerRemoved {
        server_id: String,
    },
}

/// Connection state of one configured MCP server, for toasts and the Models page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct McpServerStatus {
    pub server_id: String,
    pub name: String,
    /// `connecting`, `connected`, `needs_auth` (an OAuth server without a valid sign-in),
    /// `signing_in` (waiting for the browser) or `failed`.
    pub state: &'static str,
    /// User-facing reason when `failed` or `needs_auth`.
    pub message: Option<String>,
    pub tools: usize,
    /// Tools that are new or changed since they were reviewed (they always ask meanwhile).
    pub review: usize,
    /// Bumped each time the server changed its tools mid-session (#178), so the Tools view
    /// reloads even when the counts stay the same.
    pub revision: u32,
}

/// What the UI gets when it subscribes.
#[derive(Clone, Debug, Serialize)]
pub struct ToolSnapshot {
    pub approvals: Vec<ApprovalPrompt>,
    pub servers: Vec<McpServerStatus>,
}

type ToolSink = Arc<dyn Fn(ToolEvent) + Send + Sync>;

/// How long a removed provider key can be restored with Undo (it is gone from the key
/// store immediately and held only in memory meanwhile).
pub const KEY_UNDO_WINDOW: Duration = Duration::from_secs(15);

/// A running answer in one conversation. `token` identifies this run, so a finished
/// run never releases the slot of a newer one.
struct Running {
    token: u64,
    cancel: CancelToken,
}

/// Text streamed so far for an assistant message, so reopening a chat mid-stream shows it.
#[derive(Default)]
struct Live {
    text: String,
    utf16_len: u32,
}

/// What Undo of a removed key puts back: the key, the tasks it was the model for, and the
/// provider's on/off choices (#1964).
pub type RestoredKey = (Secret, Vec<(String, String)>, crate::commands::ModelChoices);

struct RemovedKey {
    secret: Secret,
    slots: Vec<(String, String)>,
    choices: crate::commands::ModelChoices,
    at: Instant,
}

/// A removed OpenAI-compatible server, kept for [`KEY_UNDO_WINDOW`] so Undo can put it back
/// with its key and the tasks that used it (T-PRV-05).
pub struct RemovedServer {
    pub server: settings::RemoteServer,
    pub key: Option<Secret>,
    pub slots: Vec<(String, String)>,
    at: Instant,
}

pub struct AppState {
    db: Mutex<Connection>,
    pub models: ModelRegistry,
    pub keys: Keys,
    /// The keychain check Settings › Models waits for (#200).
    pub key_checks: crate::secrets::KeyChecks,
    pub agent: Agent,
    /// Chat skills the user can pick per chat (T-SKL-01).
    pub skills: crate::skills::Library,
    /// What the agent loop may call (the manifest-filtered dn-tools executor in the app).
    pub tools: Arc<dyn ToolExecutor>,
    /// Token estimates for models that can't count, calibrated per provider for the app's
    /// lifetime (ADR-0020 §2.1).
    pub estimator: Arc<dn_runtime::Estimator>,
    /// The dn-tools executor itself, for outcome-unknown resolution. `None` in tests.
    pub executor: Option<Arc<dn_tools::Executor>>,
    approvals: Mutex<HashMap<Id, ApprovalRequest>>,
    approval_sink: Mutex<Option<ToolSink>>,
    mcp_status: Mutex<std::collections::BTreeMap<String, McpServerStatus>>,
    running: Mutex<HashMap<Id, Running>>,
    /// Every reserved run by token, until it ends: unlike `running`, Stop does not remove it, so
    /// deleting an incognito chat can wait for a stopped run that is still storing its text.
    alive: Mutex<HashMap<u64, Id>>,
    /// Chats being deleted for good: no answer can start in them.
    discarding: Mutex<HashMap<Id, u32>>,
    /// Model calls that belong to no chat (an artifact's), so Stop everything can end them.
    side_calls: Mutex<HashMap<u64, CancelToken>>,
    /// Set while Stop everything runs, so a second one is refused (#1252).
    pub(crate) stopping: std::sync::atomic::AtomicBool,
    /// Set while Stop everything stops what runs here: no answer starts and no model call of no
    /// chat keeps running meanwhile (#1252), so nothing slips in between the look and the stop.
    pub(crate) refusing: std::sync::atomic::AtomicBool,
    /// Per chat, the model its "allow for this chat" answers were given under (#878). Kept
    /// here, not read from the chat, whose model can also change by sync.
    pub grants_model: Mutex<HashMap<Id, String>>,
    live: Mutex<HashMap<Id, Live>>,
    removed_keys: Mutex<HashMap<String, RemovedKey>>,
    removed_servers: Mutex<HashMap<String, RemovedServer>>,
    /// Removed tool servers, held for [`KEY_UNDO_WINDOW`] so Undo can put them back (#189).
    pub(crate) removed_mcp: Mutex<HashMap<String, crate::mcp::RemovedMcpServer>>,
    /// Local models removed with Undo still possible (#176): the tasks they were the model
    /// for, put back by Undo.
    local_removals: Mutex<HashMap<String, Vec<(String, String)>>>,
    next_token: AtomicU64,
    /// Bumped by "Delete all local data": a background MCP connect started before it must
    /// not add its server afterwards.
    mcp_epoch: AtomicU64,
    /// Whether this build may start local (stdio) MCP servers (not in Flatpak).
    pub local_servers: bool,
    /// The folder the app keeps its data in (next to the database): the sandboxed servers'
    /// own folders live under it. `None` for an in-memory state.
    data_dir: Option<std::path::PathBuf>,
    /// The sandbox launcher to use; the one next to this program unless a test sets another.
    sandbox_launcher: Option<std::path::PathBuf>,
    /// Reads the documents attached to chats, in a helper process (#1190).
    pub docs: dn_docs::Client,
    /// The sandbox for local tool servers (ADR-0021 Amendment A), checked on first use.
    sandbox: std::sync::OnceLock<crate::sandbox::Setup>,
    /// Running Hugging Face downloads (add-model screen).
    pub hub_pulls: Arc<crate::hub::HubPulls>,
    /// Settings › Devices: a join waiting for the person to confirm on the Node.
    #[cfg(feature = "commercial")]
    pub node: crate::node::NodeState,
    /// `almend://models/add` links waiting for or shown on the confirmation screen.
    pub add_links: crate::deeplink::AddLinks,
    /// Matches of a "search again" waiting for the person to choose (#484), in memory only.
    pub removed_searches: crate::removed::Pending,
    /// Asks before a local MCP server starts (native dialog in the app; tests set a fake).
    pub launch_approver: std::sync::OnceLock<Arc<dyn crate::mcp::LaunchApprover>>,
    /// Servers whose tools are hidden from the model while they connect (T-SHELL-11).
    pub tools_settling: Arc<crate::tool_review::Settling>,
    /// Local copies of project files (`<data dir>/project-files`). `None` in tests that
    /// don't use them.
    pub project_files: Option<std::path::PathBuf>,
    /// Folder of the files attached to chats (#370); `None` in in-memory states.
    pub chat_files: Option<std::path::PathBuf>,
    /// The add-ons of this build (none in the regular build) (ADR-0013).
    pub addons: crate::addons::Addons,
    /// dn-jobs' own connection to the app database (its scheduler and held calls). `None`
    /// in tests that don't use jobs.
    pub jobs_db: Option<Arc<Mutex<Connection>>>,
    /// The connection of the memory pass that reads a finished answer for things to
    /// remember: its own, so a model call never holds the main one. `None` in most tests.
    pub memory_db: Option<Arc<Mutex<Connection>>>,
    /// How the main database was opened (ADR-0038); set by `open`. A state made around an
    /// in-memory connection says what is true of a database that was never encrypted.
    pub(crate) protection: crate::data_key::Protection,
    /// This start encrypted a database that was plain (for the message once it is open).
    pub(crate) encrypted_now: bool,
    /// A recovery key that was made for the person to save and isn't stored until they say
    /// they did (`recovery_key_confirm`); never written anywhere.
    pub(crate) recovery_pending: Mutex<Option<(u64, crate::recovery_key::RecoveryKey)>>,
}

/// [`AppState::keychain_entries`]: what was found, and why the list may be incomplete.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct KeychainEntries {
    pub entries: Vec<String>,
    /// The keychain failed: the entries may be incomplete, and this says why.
    pub problem: Option<String>,
}

/// A reserved generation slot. Dropping it without [`Reservation::into_parts`] releases
/// the slot, so an early return (failed DB write) never leaves a chat stuck "busy".
pub struct Reservation {
    state: Arc<AppState>,
    pub conversation_id: Id,
    pub token: u64,
    cancel: CancelToken,
    armed: bool,
}

impl Reservation {
    /// Hands the cancel token to the running task; the task must call
    /// [`AppState::release`] with `token` when it ends.
    pub fn into_parts(mut self) -> (u64, CancelToken) {
        self.armed = false;
        (self.token, self.cancel.clone())
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.armed {
            self.state.release(self.conversation_id, self.token);
        }
    }
}

/// A model call that belongs to no chat, listed while it runs ([`AppState::track_side_call`]).
pub struct SideCall {
    state: Arc<AppState>,
    id: u64,
}

impl Drop for SideCall {
    fn drop(&mut self) {
        lock(&self.state.side_calls).remove(&self.id);
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // These maps only hold handles and buffers; recover rather than fail chats.
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Removes what the app keeps for chats that have no row any more (not even a deleted one):
/// their artifacts and attached files. Run at start, before sync, so no chat that is still on
/// its way in is touched. Best effort: what fails is logged and tried again at the next start.
///
/// This deletes for good, so it rests on facts that tests hold: an artifact and an attached file
/// always name a chat (the columns are NOT NULL; nothing is standalone), a chat in the trash
/// still has its row (and so keeps its data), artifacts and chat files are never written by sync
/// or an import ahead of their chat's row, and the folder swept holds chat folders only. If any
/// of those changes (artifacts in a space or a library, children arriving before the chat), limit
/// this to chats recorded as incognito before it is used again.
fn forget_orphaned_chats(
    conn: &Connection,
    executor: Option<&dn_tools::Executor>,
    chat_files: Option<&std::path::Path>,
) {
    let mut ids = match dn_artifacts::ArtifactStore::new(conn).conversation_ids() {
        Ok(ids) => ids,
        Err(e) => {
            tracing::warn!("could not look for artifacts of deleted chats: {e}");
            vec![]
        }
    };
    match crate::chat_files::conversation_ids(conn, chat_files) {
        Ok(more) => {
            for id in more {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        Err(e) => tracing::warn!("could not look for files of deleted chats: {e}"),
    }
    for id in ids {
        match store::conversation_exists(conn, id) {
            Ok(false) => {
                forget_chat_data(conn, executor, chat_files, id);
            }
            Ok(true) => {}
            Err(e) => tracing::warn!("could not check a chat's data against its chat: {e}"),
        }
    }
}

/// Removes what the app keeps for a chat outside dn-store's tables: its artifacts, its
/// skill, its knowledge citations, its tool history (unknown writes stay until resolved)
/// and its "allow for this chat" grants. Keeps going after a failure and returns the parts
/// it could not remove, in the user's words. Idempotent.
fn forget_chat_data(
    conn: &Connection,
    executor: Option<&dn_tools::Executor>,
    chat_files: Option<&std::path::Path>,
    id: Id,
) -> Vec<&'static str> {
    let mut failed = Vec::new();
    if let Err(e) = crate::chat_files::forget_chat(conn, chat_files, id) {
        tracing::warn!("could not delete the files of a deleted chat: {e}");
        failed.push("its attached files");
    }
    if let Err(e) = dn_artifacts::ArtifactStore::new(conn).delete_conversation(id) {
        tracing::warn!("could not delete the artifacts of a deleted chat: {e}");
        failed.push("its artifacts");
    }
    if let Err(e) = crate::skills::forget_chat(conn, id) {
        tracing::warn!("could not forget the skill of a deleted chat: {e}");
        failed.push("its skill");
    }
    if let Err(e) = crate::chat_thinking::forget_chat(conn, id) {
        tracing::warn!("could not forget the thinking level of a deleted chat: {e}");
        failed.push("its thinking level");
    }
    if let Err(e) = crate::runs::forget_chat(conn, id) {
        tracing::warn!("could not delete the run records of a deleted chat: {e}");
        failed.push("its usage records");
    }
    if let Err(e) = crate::chat_profile::forget_chat(conn, id) {
        tracing::warn!("could not delete the core profile copy of a deleted chat: {e}");
        failed.push("its copy of your memory");
    }
    if let Err(e) = dn_sync::versions::forget_chat_forks(conn, &[id.to_string()]) {
        tracing::warn!("could not forget the version forks of a deleted chat: {e}");
        failed.push("its version marks");
    }
    if let Err(e) = dn_tools::results::remove_conversation(conn, &id.to_string()) {
        tracing::warn!("could not delete the kept tool results of a deleted chat: {e}");
        failed.push("its tool results");
    }
    if let Err(e) = dn_knowledge::remove_conversation_sources(conn, &id.to_string()) {
        tracing::warn!("could not delete the sources of a deleted chat: {e}");
        failed.push("its sources");
    }
    // Memories whose only source was this chat, every frozen profile copy of them, and its
    // entry in the past-chats index (#346).
    if let Err(e) =
        crate::chat_profile::forget_memory(conn, dn_memory::Forget::Conversation(&id.to_string()))
    {
        tracing::warn!("could not forget the memories of a deleted chat: {e}");
        failed.push("its memories");
    }
    if let Err(e) = dn_memory::chats::forget_chat(conn, id) {
        tracing::warn!("could not remove a deleted chat from the chat search: {e}");
        failed.push("its entry in the chat search");
    }
    if let Some(exec) = executor {
        if let Err(e) = exec.forget_conversation(&id.to_string()) {
            tracing::warn!("could not clear the tool ledger of a deleted chat: {e}");
            failed.push("its tool history");
        }
        exec.gate().clear_conversation(&format!("conv:{id}"));
        exec.gate().forget_reads(&format!("conv:{id}"));
    }
    failed
}

impl AppState {
    pub fn new(conn: Connection, models: ModelRegistry, keys: Keys) -> Self {
        // The registry serves the OpenAI-compatible servers saved in settings.
        if let Ok(s) = settings::load(&conn) {
            models.set_remote_servers(&s.remote_servers);
            models.set_provider_models(&s.provider_models);
            models.set_models_off(&s.models_off);
        }
        Self {
            db: Mutex::new(conn),
            models,
            keys,
            key_checks: Default::default(),
            encrypted_now: false,
            recovery_pending: Mutex::new(None),
            agent: Agent::empty(),
            skills: Default::default(),
            tools: Arc::new(NoTools),
            estimator: Default::default(),
            executor: None,
            approvals: Mutex::new(HashMap::new()),
            approval_sink: Mutex::new(None),
            mcp_status: Mutex::new(Default::default()),
            running: Mutex::new(HashMap::new()),
            alive: Mutex::new(HashMap::new()),
            discarding: Mutex::new(HashMap::new()),
            side_calls: Mutex::new(HashMap::new()),
            stopping: std::sync::atomic::AtomicBool::new(false),
            refusing: std::sync::atomic::AtomicBool::new(false),
            grants_model: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            removed_keys: Mutex::new(HashMap::new()),
            removed_servers: Mutex::new(HashMap::new()),
            removed_mcp: Mutex::new(HashMap::new()),
            local_removals: Mutex::new(HashMap::new()),
            next_token: AtomicU64::new(1),
            mcp_epoch: AtomicU64::new(0),
            local_servers: crate::mcp::local_servers_allowed(),
            data_dir: None,
            sandbox_launcher: crate::sandbox::launcher_path(),
            docs: crate::docs_reader::client(),
            sandbox: std::sync::OnceLock::new(),
            hub_pulls: Default::default(),
            #[cfg(feature = "commercial")]
            node: Default::default(),
            add_links: Default::default(),
            removed_searches: Default::default(),
            launch_approver: std::sync::OnceLock::new(),
            tools_settling: Default::default(),
            project_files: None,
            chat_files: None,
            addons: Default::default(),
            jobs_db: None,
            memory_db: None,
            protection: crate::data_key::Protection::Plain(
                crate::data_key::PlainWhy::NotYetEncrypted,
            ),
        }
    }

    /// Opens the database at `path` (creating it with every migration set), marks
    /// interrupted streams cancelled, purges chats deleted in an earlier session, gives
    /// dn-tools its own ledger connection (interrupted writes become `unknown` before any
    /// run), loads the agent and starts the approval bridge.
    pub fn open(
        path: &std::path::Path,
        skills: Option<&std::path::Path>,
    ) -> Result<Arc<Self>, crate::data_key::OpenError> {
        Self::open_with(path, skills, None, &|| {})
    }

    /// [`Self::open`] with the launch approver for local MCP servers, set before the saved
    /// servers start connecting.
    ///
    /// `on_encrypting` is called once if the database was plain and its encryption begins (it
    /// takes a few seconds), so the window can say what the wait is for.
    pub fn open_with(
        path: &std::path::Path,
        skills: Option<&std::path::Path>,
        launch_approver: Option<Arc<dyn crate::mcp::LaunchApprover>>,
        on_encrypting: &dyn Fn(),
    ) -> Result<Arc<Self>, crate::data_key::OpenError> {
        Self::open_with_keys(
            path,
            skills,
            launch_approver,
            Keys::os_keychain(),
            on_encrypting,
        )
    }

    /// [`Self::open`] with the in-memory secret store, for tests that need the on-disk state
    /// (executor, jobs database) but must never reach the OS keychain (CI runners have none).
    #[cfg(test)]
    pub fn open_for_tests(path: &std::path::Path) -> Result<Arc<Self>, crate::data_key::OpenError> {
        Self::open_with_keys(path, None, None, Keys::memory(), &|| {})
    }

    /// Opens the database again as a restart does: with the same password store, which holds
    /// the key to an encrypted database. (`open_for_tests` makes a new store each time, like a
    /// computer that lost its keys.)
    #[cfg(test)]
    pub fn reopen_for_tests(
        path: &std::path::Path,
        keys: Keys,
    ) -> Result<Arc<Self>, crate::data_key::OpenError> {
        Self::open_with_keys(path, None, None, keys, &|| {})
    }

    /// [`Self::open_for_tests`] with the repository's skills folder, so the default
    /// assistant's manifest (its allowed tools) is the real one.
    #[cfg(test)]
    pub fn open_for_tests_with_agent(
        path: &std::path::Path,
    ) -> Result<Arc<Self>, crate::data_key::OpenError> {
        let skills = crate::agent::skills_dir(None);
        Self::open_with_keys(path, skills.as_deref(), None, Keys::memory(), &|| {})
    }

    fn open_with_keys(
        path: &std::path::Path,
        skills: Option<&std::path::Path>,
        launch_approver: Option<Arc<dyn crate::mcp::LaunchApprover>>,
        keys: Keys,
        on_encrypting: &dyn Fn(),
    ) -> Result<Arc<Self>, crate::data_key::OpenError> {
        let crate::data_key::Opened {
            conn,
            key,
            protection,
            migrated,
        } = crate::data_key::open_main_with(
            path,
            keys.store.as_ref(),
            &migration_sets(),
            on_encrypting,
        )?;
        tracing::info!("the database is opened: {protection:?}");
        let n = store::recover_interrupted(&conn)?;
        if n > 0 {
            tracing::info!("marked {n} interrupted answer(s) as cancelled");
        }
        store::purge_deleted(&conn, dn_store::now_ms())?;
        // Artifacts deleted from the library in an earlier session (their Undo is over).
        if let Err(e) = dn_artifacts::ArtifactStore::new(&conn).purge_removed() {
            tracing::warn!("could not delete the artifacts removed earlier: {e}");
        }
        // Then projects and project files deleted earlier (their chats went just above).
        let project_files = path.parent().map(|d| d.join(crate::projects::FILES_DIR));
        let chat_files = path.parent().map(|d| d.join(crate::chat_files::FILES_DIR));
        if let Some(root) = &project_files {
            crate::projects::purge_on_start(&conn, root)?;
        }
        // Copies of chat files removed in an earlier session (their Undo is long over).
        if let Some(root) = &chat_files {
            crate::chat_files::expire_removed(&conn, root, dn_store::now_ms())?;
        }
        // Every purged chat, including ones purged by older builds that kept ledger rows.
        let tombstones = store::list_tombstones(&conn)?;

        let ledger = crate::data_key::open_more(path, key.as_ref())?;
        match dn_tools::ledger::mark_interrupted(&ledger) {
            Ok(0) => {}
            Ok(n) => tracing::info!("{n} tool call(s) were interrupted; their outcome is unknown"),
            Err(e) => tracing::warn!("could not check the tool ledger: {e}"),
        }
        let (gate, approvals) = dn_tools::ApprovalGate::new(16);
        let executor = Arc::new(dn_tools::Executor::new(
            Arc::new(gate),
            Arc::new(Mutex::new(ledger)),
        ));
        // Activity rows are written on a connection of their own, off the call path.
        // Without it, rows are counted as not recorded and the list says so.
        match crate::data_key::open_more(path, key.as_ref()) {
            Ok(c) => {
                if let Err(e) = executor.set_activity_connection(c) {
                    tracing::warn!("activity won't be recorded: {}", e.developer_message);
                }
            }
            Err(e) => tracing::warn!("activity won't be recorded: {e}"),
        }
        // The activity list's fingerprint key lives in the keychain, never in the database.
        executor.set_activity_key_store(Arc::new(dn_tools::DnSecrets(Arc::clone(&keys.store))));
        // Activity past its 90 days goes at start (and every hour after, with the other
        // sweeps).
        if let Err(e) = executor.sweep_activity() {
            tracing::warn!("could not sweep the activity list: {}", e.developer_message);
        }
        // Ledger rows from before arguments were hashed: redacted once, now the key is there.
        if let Err(e) = executor.protect_ledger() {
            tracing::warn!("could not protect the ledger rows: {}", e.developer_message);
        }
        // Incognito chats left from an earlier session (a crash, or quitting): gone with their
        // artifacts and files, before sync, the knowledge index or memory start (#346). Their
        // rows leave no tombstone, so they're forgotten here rather than below.
        for id in store::purge_incognito(&conn)? {
            forget_chat_data(&conn, Some(&executor), chat_files.as_deref(), id);
        }
        // A purged chat keeps none of the app's data either (idempotent: runs on every start).
        for (id, _) in &tombstones {
            forget_chat_data(&conn, Some(&executor), chat_files.as_deref(), *id);
        }
        // And what a chat that no longer exists left anywhere else (a deletion that stopped
        // half-way, or a run that wrote after it): artifacts and attached files with no chat.
        forget_orphaned_chats(&conn, Some(&executor), chat_files.as_deref());
        // Content from connected services (ADR-0022): revocations again, then the age sweep.
        let mut conn = conn;
        let saved = settings::load(&conn)?;
        // The built-in web tools (#369). Search needs a SearXNG address in the settings
        // (`web_search_url`); without one there is no search tool. If a tool can't be
        // registered, the log says so.
        {
            let search: Option<Arc<dyn dn_web::search::SearchProvider>> = match saved
                .web_search_url
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
            {
                None => None,
                Some(url) => match dn_web::search::client()
                    .and_then(|c| dn_web::search::Searxng::new(c, url))
                {
                    Ok(p) => Some(Arc::new(p)),
                    Err(e) => {
                        tracing::warn!("web search isn't available: {e}");
                        None
                    }
                },
            };
            match dn_web::Fetcher::new(dn_web::FetcherConfig::default()) {
                Ok(fetcher) => {
                    if let Err(e) = executor.add_plugin(
                        dn_tools::web::WEB_PLUGIN,
                        dn_tools::web::web_tools(Arc::new(fetcher), search),
                    ) {
                        tracing::warn!("the web tools aren't available: {e}");
                    }
                }
                Err(e) => tracing::warn!("the web tools aren't available: {e}"),
            }
        }
        let n = crate::origins::on_start(&mut conn, &saved)?;
        if n > 0 {
            tracing::info!("removed {n} item(s) of content from connected services");
        }
        let agent = Agent::load(skills);
        let settling: Arc<crate::tool_review::Settling> = Default::default();
        let tools = Arc::new(crate::agent::ManifestTools {
            executor: Arc::clone(&executor),
            manifest: agent.manifest.clone(),
            settling: Arc::clone(&settling),
        });
        let mut models = ModelRegistry::with_builtin();
        // Tests get a models folder of their own, never the person's (#448).
        #[cfg(not(test))]
        let local = crate::local::LocalModels::open();
        #[cfg(test)]
        let local = crate::local::LocalModels::for_tests(
            path.parent().unwrap_or_else(|| std::path::Path::new(".")),
        );
        models.local = Some(local);
        let mut state = Self::new(conn, models, keys);
        state.agent = agent;
        // The user's own skills sit next to the database, in the app's data directory.
        let user_skills = path.parent().map(|d| d.join(crate::skills::USER_DIR));
        state.skills = crate::skills::Library::load(skills, user_skills);
        state.tools = tools;
        state.executor = Some(Arc::clone(&executor));
        state.tools_settling = settling;
        state.project_files = project_files;
        state.chat_files = chat_files;
        state.data_dir = path.parent().map(std::path::Path::to_path_buf);
        state.jobs_db = Some(Arc::new(Mutex::new(crate::data_key::open_more(
            path,
            key.as_ref(),
        )?)));
        state.memory_db = Some(Arc::new(Mutex::new(crate::data_key::open_more(
            path,
            key.as_ref(),
        )?)));
        state.protection = protection;
        state.encrypted_now = migrated;
        if let Some(a) = launch_approver {
            let _ = state.launch_approver.set(a);
        }
        let state = Arc::new(state);
        state.start_approval_bridge(approvals);
        state.watch_tool_changes(Arc::clone(&executor));
        state.connect_mcp_servers(executor);
        state.start_retention_sweep();
        Ok(state)
    }

    /// The sandbox for local tool servers, or why there isn't one (checked once, on first
    /// use: a sandboxed server starting, or the servers screen).
    pub fn sandbox(&self) -> &crate::sandbox::Setup {
        self.sandbox.get_or_init(|| {
            crate::sandbox::open(self.sandbox_launcher.as_deref(), self.data_dir.as_deref())
        })
    }

    /// The main database's file, if this state was opened from one.
    pub(crate) fn main_db_path(&self) -> Option<std::path::PathBuf> {
        self.data_dir
            .as_ref()
            .map(|d| d.join(dn_store::paths::DB_FILE))
    }

    /// What a sandboxed server may never be given to read (home, the data folder, the disk).
    pub fn sandbox_limits(&self) -> crate::sandbox::Limits {
        crate::sandbox::Limits::new(self.data_dir.as_deref())
    }

    /// Adds the MCP servers saved in settings (in the background: connecting can be slow).
    fn connect_mcp_servers(self: &Arc<Self>, executor: Arc<dn_tools::Executor>) {
        let servers = match self.settings() {
            Ok(s) => s.mcp_servers,
            Err(e) => {
                tracing::warn!("could not read MCP servers from settings: {}", e.message);
                return;
            }
        };
        if servers.is_empty() {
            return;
        }
        let epoch = self.mcp_epoch.load(Ordering::SeqCst);
        for cfg in &servers {
            self.set_mcp_status(McpServerStatus {
                server_id: cfg.id.clone(),
                name: cfg.display_name.clone().unwrap_or_else(|| cfg.id.clone()),
                state: "connecting",
                message: None,
                tools: 0,
                review: 0,
                revision: 0,
            });
        }
        let state = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            for cfg in servers {
                if !state.connect_mcp_server(&executor, cfg, epoch).await {
                    return; // "Delete all local data" ran meanwhile.
                }
            }
        });
    }

    #[cfg(test)]
    pub fn in_memory() -> dn_store::Result<Self> {
        Ok(Self::new(
            dn_store::open_in_memory(&migration_sets())?,
            ModelRegistry::with_builtin(),
            Keys::memory(),
        ))
    }

    /// Folder of the project files' local copies (`<data dir>/project-files`), if this
    /// state has one. Read-only for everything but [`crate::projects`].
    pub fn project_files_root(&self) -> Option<&std::path::Path> {
        self.project_files.as_deref()
    }

    /// Folder of the files attached to chats (`<data dir>/chat-files`), if this state has
    /// one (#370). Read-only for everything but [`crate::chat_files`].
    pub fn chat_files_root(&self) -> Option<&std::path::Path> {
        self.chat_files.as_deref()
    }

    /// The database connection itself, for code that locks it on its own terms (the tool
    /// result cap, #526; sync, which takes and lets go of it in batches). Everything else
    /// uses [`Self::db`].
    pub fn db_handle(&self) -> &Mutex<Connection> {
        &self.db
    }

    /// After a first start that brought the earlier app's data over: copies the keys that are
    /// named in that data (tool servers and their sign-ins, remote servers). See
    /// [`crate::old_install`].
    pub(crate) fn bring_over_later_keys(
        &self,
        dir: &std::path::Path,
    ) -> Result<(), crate::old_install::MoveError> {
        use dn_secrets::SecretId;
        let fail = |e: &str| crate::old_install::MoveError(e.to_owned());
        let settings = self.settings().map_err(|e| fail(&e.message))?;
        let mut ids: Vec<SecretId> = settings
            .remote_servers
            .iter()
            .map(|r| SecretId::provider(r.key_id()))
            .collect();
        let mut mcp = mcp_secret_ids(&settings.mcp_servers);
        mcp.extend(
            settings::known_mcp_secret_ids(&*self.db().map_err(|e| fail(&e.message))?)
                .map_err(|e| fail(&e.to_string()))?,
        );
        mcp.sort();
        mcp.dedup();
        ids.extend(mcp.into_iter().map(SecretId::mcp));
        crate::old_install::bring_over_later_keys(
            dir,
            &dn_secrets::KeyringStore::new(crate::old_install::OLD_APP_ID),
            self.keys.store.as_ref(),
            &ids,
        )
    }

    /// The folder the app keeps its data in, or `None` for an in-memory state.
    pub(crate) fn data_dir(&self) -> Option<&std::path::Path> {
        self.data_dir.as_deref()
    }

    pub fn db(&self) -> IpcResult<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| IpcError::new("storage", "Local database is unavailable."))
    }

    /// The database, waiting at most `wait` for it: `None` when it stayed held. For callers
    /// that must not block for good (the window's save runs where the UI's event loop does).
    /// `std`'s mutex has no timed lock, so this tries again every few milliseconds.
    pub fn db_within(&self, wait: Duration) -> IpcResult<Option<MutexGuard<'_, Connection>>> {
        let deadline = Instant::now() + wait;
        loop {
            match self.db.try_lock() {
                Ok(guard) => return Ok(Some(guard)),
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(IpcError::new("storage", "Local database is unavailable."));
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn settings(&self) -> IpcResult<Settings> {
        Ok(settings::load(&*self.db()?)?)
    }

    pub fn save_settings(&self, s: &Settings) -> IpcResult<()> {
        s.validate().map_err(IpcError::invalid)?;
        settings::save(&*self.db()?, s)?;
        self.models.set_remote_servers(&s.remote_servers);
        self.models.set_provider_models(&s.provider_models);
        self.models.set_models_off(&s.models_off);
        Ok(())
    }

    pub fn create_conversation(&self) -> IpcResult<store::Conversation> {
        self.create_conversation_in(None)
    }

    /// A new chat, in `project_id` when given.
    pub fn create_conversation_in(&self, project_id: Option<Id>) -> IpcResult<store::Conversation> {
        self.create_conversation_with(project_id, false)
    }

    /// A new chat; an incognito one (#346) is never synced, read or written by memory, or
    /// found by the chat search, and whatever is left of it is purged at the next start.
    pub fn create_conversation_with(
        &self,
        project_id: Option<Id>,
        incognito: bool,
    ) -> IpcResult<store::Conversation> {
        Ok(store::create_conversation_with(
            &*self.db()?,
            "New chat",
            project_id,
            incognito,
        )?)
    }

    // ---- generations

    /// Reserves the conversation's single generation slot *before* anything is written.
    pub fn reserve(self: &Arc<Self>, conversation_id: Id) -> IpcResult<Reservation> {
        let mut running = lock(&self.running);
        // Checked under the lock Stop everything takes its list under: an answer is either in
        // that list or refused here, never missed.
        if self.refusing.load(Ordering::SeqCst) {
            return Err(IpcError::new(
                "stopping",
                "Almend is stopping everything. Try again in a moment.",
            ));
        }
        if running.contains_key(&conversation_id) {
            return Err(IpcError::new(
                "busy",
                "An answer is already streaming in this chat.",
            ));
        }
        // Checked under the same lock `discard_incognito` cancels under, after it has marked the
        // chat: an answer is either seen by the deletion or refused here.
        if lock(&self.discarding).contains_key(&conversation_id) {
            return Err(IpcError::new("busy", "This chat is being deleted."));
        }
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let cancel = CancelToken::new();
        lock(&self.alive).insert(token, conversation_id);
        running.insert(
            conversation_id,
            Running {
                token,
                cancel: cancel.clone(),
            },
        );
        Ok(Reservation {
            state: Arc::clone(self),
            conversation_id,
            token,
            cancel,
            armed: true,
        })
    }

    /// Frees the slot if it still belongs to `token`.
    pub fn release(&self, conversation_id: Id, token: u64) {
        {
            let mut running = lock(&self.running);
            if running
                .get(&conversation_id)
                .is_some_and(|r| r.token == token)
            {
                running.remove(&conversation_id);
            }
        }
        lock(&self.alive).remove(&token);
    }

    /// Stops the running answer. The slot is freed at once so a new message can be sent;
    /// the stopped run still stores its partial text.
    pub fn stop(&self, conversation_id: Id) -> bool {
        match lock(&self.running).remove(&conversation_id) {
            Some(r) => {
                r.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Cancels every running reply and waits (up to `timeout`) until each has ended and
    /// released its slot, so nothing writes after a wipe. Returns whether all ended.
    pub async fn stop_all_and_wait(&self, timeout: Duration) -> bool {
        for r in lock(&self.running).values() {
            r.cancel.cancel();
        }
        let deadline = Instant::now() + timeout;
        loop {
            if lock(&self.running).is_empty() {
                return true;
            }
            if Instant::now() >= deadline {
                lock(&self.running).clear();
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// How many answers are streaming now, in every chat.
    pub fn answers_running(&self) -> usize {
        lock(&self.running).len()
    }

    /// Stop everything, step one (#1252): cancels every running answer, waits up to `timeout`
    /// for each to store what it wrote and end, and frees the slot of any that hasn't, as
    /// Stop does. Returns how many were running and how many had not ended by then (they may
    /// still store their text).
    pub async fn stop_answers(&self, timeout: Duration) -> (usize, usize) {
        // The runs, not the chats: a chat that gets a new answer meanwhile is not waited for
        // and its new answer is not stopped.
        let runs: Vec<(Id, u64)> = {
            let running = lock(&self.running);
            for r in running.values() {
                r.cancel.cancel();
            }
            running.iter().map(|(id, r)| (*id, r.token)).collect()
        };
        let deadline = Instant::now() + timeout;
        loop {
            let left: Vec<(Id, u64)> = {
                let running = lock(&self.running);
                runs.iter()
                    .copied()
                    .filter(|(id, token)| running.get(id).is_some_and(|r| r.token == *token))
                    .collect()
            };
            if left.is_empty() || Instant::now() >= deadline {
                for (id, token) in &left {
                    self.release(*id, *token);
                }
                return (runs.len(), left.len());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Lists a model call that belongs to no chat until the guard is dropped, so Stop
    /// everything can cancel it.
    pub fn track_side_call(self: &Arc<Self>, cancel: &CancelToken) -> SideCall {
        let id = self.next_token.fetch_add(1, Ordering::Relaxed);
        lock(&self.side_calls).insert(id, cancel.clone());
        // One that starts while Stop everything stops the rest is stopped with them.
        if self.refusing.load(Ordering::SeqCst) {
            cancel.cancel();
        }
        SideCall {
            state: Arc::clone(self),
            id,
        }
    }

    pub fn side_calls_running(&self) -> usize {
        lock(&self.side_calls).len()
    }

    /// Stop everything, step three (#1252): cancels the model calls that belong to no chat.
    /// Returns how many were running.
    pub fn stop_side_calls(&self) -> usize {
        let calls = lock(&self.side_calls);
        for c in calls.values() {
            c.cancel();
        }
        calls.len()
    }

    /// Adds an MCP server unless "Delete all local data" ran since `epoch` (before or while
    /// connecting); then the server is removed again and `None` returned.
    pub async fn add_mcp_server_if_current(
        &self,
        executor: &dn_tools::Executor,
        client: dn_tools::McpClient,
        epoch: u64,
    ) -> Option<Result<Vec<dn_tools::McpCapability>, dn_core::CoreError>> {
        if self.mcp_epoch.load(Ordering::SeqCst) != epoch {
            return None;
        }
        let id = client.server_id().to_owned();
        let added = executor.add_server(client).await;
        if self.mcp_epoch.load(Ordering::SeqCst) != epoch {
            executor.remove_server(&id).await;
            return None;
        }
        Some(added)
    }

    /// The secret store MCP servers use: the keychain, recording every id written so
    /// "Delete all local data" finds it later. It refuses writes once a wipe has started
    /// after it was made, so a server still shutting down can't store a token again.
    pub fn mcp_secret_store(self: &Arc<Self>) -> Arc<dyn dn_tools::SecretStore> {
        Arc::new(TrackedMcpSecrets {
            inner: dn_tools::DnSecrets(Arc::clone(&self.keys.store)),
            state: Arc::downgrade(self),
            epoch: self.mcp_epoch.load(Ordering::SeqCst),
        })
    }

    /// Saves a new MCP server list and deletes the keychain secrets no remaining server
    /// refers to (a removed server's tokens and sign-ins). Blocking.
    pub fn set_mcp_servers(&self, servers: Vec<dn_tools::McpServerConfig>) -> IpcResult<()> {
        let mut settings = self.settings()?;
        let before = mcp_secret_ids(&settings.mcp_servers);
        let after = mcp_secret_ids(&servers);
        settings.mcp_servers = servers;
        let ruled_before: Vec<String> = settings.data_rules.keys().cloned().collect();
        crate::tool_review::forget_removed(&mut settings);
        self.save_settings(&settings)?;
        // A service gone with its rules takes the add-ons' grants for it along.
        for gone in ruled_before
            .iter()
            .filter(|o| !settings.data_rules.contains_key(*o))
        {
            if let Ok(origin) = dn_core::origin::OriginId::new(gone) {
                crate::addons::forget_origin_grants(&*self.db()?, &origin)
                    .map_err(IpcError::invalid)?;
            }
        }
        for id in before.iter().filter(|id| !after.contains(id)) {
            self.keys.store.delete(&dn_secrets::SecretId::mcp(id))?;
            settings::forget_mcp_secret_id(&*self.db()?, id)?;
        }
        Ok(())
    }

    /// "Delete all local data", in order: stop replies (and wait for them), remove and
    /// stop every MCP server (so none can write a refreshed token back), delete the models,
    /// then the database and keychain entries ([`Self::wipe_local_data`]). Keeps going after
    /// a failure and returns the parts it could not delete, in the user's words.
    pub async fn delete_all_local_data(self: &Arc<Self>) -> Vec<&'static str> {
        let mut failed = Vec::new();
        // A join waiting for confirmation on a Node must not record it afterwards.
        // A sync round still running must end before its keys and tables are deleted.
        // Held to the end: this computer's own Node can't start while data is being deleted,
        // however the deletion ends.
        let _node_blocked = crate::node_host::stop_for_delete_all(self).await;
        if !self.stop_all_and_wait(REPLY_STOP_TIMEOUT).await {
            tracing::warn!("some replies did not stop in time; deleting anyway");
            failed.push("an answer that was still being written (it may have been saved again)");
        }
        // Add-ons next (ADR-0013 §5): their jobs stop and every Host is revoked before
        // anything is deleted, then each add-on deletes its own data, then the host the rest.
        for what in self.addons.delete_all(self).await {
            tracing::warn!("could not delete add-on data: {what}");
            failed.push("part of an add-on's data");
        }
        self.mcp_epoch.fetch_add(1, Ordering::SeqCst);
        if let Some(exec) = &self.executor {
            let stuck = exec.remove_all_servers(Duration::from_secs(2)).await;
            if stuck > 0 {
                tracing::warn!("{stuck} tool server(s) did not stop in time");
            }
            exec.gate().clear_all();
            if let Err(e) = exec.forget_all_reads() {
                tracing::warn!("could not clear what chats read from outside: {e}");
            }
        }
        lock(&self.mcp_status).clear();
        if let Some(local) = self.models.local.clone()
            && let Err(e) = local.delete_all().await
        {
            tracing::warn!("could not delete the models folder: {e}");
            failed.push("downloaded models");
        }
        let st = Arc::clone(self);
        match tokio::task::spawn_blocking(move || st.wipe_local_data()).await {
            Ok(more) => failed.extend(more),
            Err(e) => {
                tracing::warn!("wipe task failed: {e}");
                failed.push("chats, settings and keys");
            }
        }
        // The log files too (#2107): the file is closed first, so Windows can delete it.
        if let Some(data) = crate::data_dir()
            && let Err(e) = crate::log_file::delete_all(&data)
        {
            tracing::warn!("could not delete the log files: {e}");
            failed.push("the log files");
        }
        // An encrypted database goes with its key: older copies and their keys now; the key
        // to this one and the file itself in the last step, by restarting the app (the
        // command does that, once nothing here has failed).
        if let Some(db) = self.encrypted_db_path() {
            let st = Arc::clone(self);
            match tokio::task::spawn_blocking(move || {
                crate::data_key::delete_older(&db, st.keys.store.as_ref())
            })
            .await
            {
                Ok(more) => failed.extend(more),
                Err(e) => {
                    tracing::warn!("delete task failed: {e}");
                    failed.push("older copies of your data");
                }
            }
        }
        failed
    }

    /// The main database's file when it is encrypted: what "Delete all local data" removes
    /// together with its key, by restarting the app.
    pub fn encrypted_db_path(&self) -> Option<std::path::PathBuf> {
        matches!(self.protection, crate::data_key::Protection::Encrypted)
            .then(|| self.main_db_path())
            .flatten()
    }

    /// What "Delete all local data" would remove from the keychain, in the user's words
    /// (provider names, "Hugging Face token", tool-server secrets). Blocking. If the keychain
    /// fails, the list stops there and `problem` says why (#200): never "none saved".
    pub fn keychain_entries(&self) -> KeychainEntries {
        use dn_secrets::SecretId;
        let mut problem: Option<crate::secrets::KeychainStatus> = None;
        let mut has = |id: SecretId| -> bool {
            if problem.is_some() {
                return false;
            }
            match self.keys.store.get(&id) {
                Ok(v) => v.is_some(),
                Err(e) => {
                    problem = Some(crate::secrets::KeychainStatus::from_error(&e));
                    false
                }
            }
        };
        let mut out = Vec::new();
        for p in crate::models::PROVIDERS {
            if has(SecretId::provider(p.id)) {
                out.push(format!("{} key", p.name));
            }
        }
        if has(SecretId::provider(HF_TOKEN_PROVIDER_ID)) {
            out.push("Hugging Face token".into());
        }
        for r in self
            .settings()
            .map(|s| s.remote_servers)
            .unwrap_or_default()
        {
            if has(SecretId::provider(r.key_id())) {
                out.push(format!("{} server key", r.name));
            }
        }
        let servers = self.settings().map(|s| s.mcp_servers).unwrap_or_default();
        let mut ids = mcp_secret_ids(&servers);
        if let Ok(db) = self.db()
            && let Ok(known) = settings::known_mcp_secret_ids(&db)
        {
            ids.extend(known);
        }
        ids.sort();
        ids.dedup();
        let mcp = ids.into_iter().filter(|id| has(SecretId::mcp(id))).count();
        match mcp {
            0 => {}
            1 => out.push("1 tool-server secret or sign-in".into()),
            n => out.push(format!("{n} tool-server secrets or sign-ins")),
        }
        if crate::node_host::role_active(self) {
            out.push("this computer's Node keys and licence".into());
        }
        KeychainEntries {
            entries: out,
            problem: problem.and_then(|p| p.message().map(String::from)),
        }
    }

    /// "Delete all local data" for everything this state owns: chats, tombstones,
    /// settings, the tool ledger, approval grants, and keychain entries (provider keys, the
    /// Hugging Face token, MCP secrets and sign-ins). Blocking. Keeps going after a failure
    /// and returns the parts it could not delete, in the user's words.
    pub fn wipe_local_data(&self) -> Vec<&'static str> {
        let mut failed = Vec::new();
        // MCP secrets: those the saved servers name, plus every id ever written (servers
        // removed earlier). If settings can't be read, report it: their secrets may remain.
        let (mut mcp_ids, remote_key_ids) = match self.settings() {
            Ok(s) => (
                mcp_secret_ids(&s.mcp_servers),
                s.remote_servers
                    .iter()
                    .map(|r| r.key_id())
                    .collect::<Vec<_>>(),
            ),
            Err(e) => {
                tracing::warn!("could not read settings: {}", e.message);
                failed.push("tool-server sign-ins and server keys (settings unreadable)");
                (Vec::new(), Vec::new())
            }
        };
        match self
            .db()
            .map_err(|e| e.message)
            .and_then(|db| settings::known_mcp_secret_ids(&db).map_err(|e| e.to_string()))
        {
            Ok(ids) => mcp_ids.extend(ids),
            Err(e) => {
                tracing::warn!("could not read the MCP secret list: {e}");
                failed.push("tool-server sign-ins (list unreadable)");
            }
        }
        mcp_ids.sort();
        mcp_ids.dedup();

        // Keychain.
        let mut keys_ok = true;
        let mut provider_ids: Vec<&str> = crate::models::PROVIDERS.iter().map(|p| p.id).collect();
        provider_ids.push(HF_TOKEN_PROVIDER_ID);
        // Keys of OpenAI-compatible servers (removing a server deletes its key at once).
        provider_ids.extend(remote_key_ids.iter().map(String::as_str));
        for id in provider_ids {
            if let Err(e) = self.keys.delete(id) {
                tracing::warn!("could not delete the `{id}` key: {e}");
                keys_ok = false;
            }
            self.models.invalidate(id);
        }
        for id in mcp_ids {
            if let Err(e) = self.keys.store.delete(&dn_secrets::SecretId::mcp(&id)) {
                tracing::warn!("could not delete MCP secret `{id}`: {e}");
                keys_ok = false;
            }
        }
        // Sync with the Node ends first: its group keys are found through the chain.
        match crate::node_host::leave_sync(self) {
            Ok(true) => {}
            // Some group keys may remain in the keychain: the same note as any key left.
            Ok(false) => keys_ok = false,
            Err(e) => {
                tracing::warn!("could not end sync with the Node: {e}");
                failed.push("sync data");
            }
        }
        // A purchase still waiting for its payment (Settings › Plan).
        if let Err(e) = self.keys.store.delete(&crate::node_host::plan_claim_id()) {
            tracing::warn!("could not delete the waiting purchase: {e}");
            keys_ok = false;
        }
        // This computer's device keys (Settings › Devices): a new identity after Delete all.
        if let Err(e) = self.keys.store.delete(&dn_sync::identity::secret_id()) {
            tracing::warn!("could not delete this computer's device keys: {e}");
            keys_ok = false;
        }
        // The Node role (ADR-0025): its keys, licence, database and folder, if this computer
        // holds it.
        if let Err(e) = crate::node_host::delete_role(self) {
            tracing::warn!("could not delete the Node role: {e}");
            failed.push("this computer's Node role (its keys and data)");
        }
        lock(&self.removed_keys).clear();
        lock(&self.removed_servers).clear();
        lock(&self.removed_mcp).clear();
        if !keys_ok {
            failed.push("keys in the system keychain");
        }

        // Database.
        if let Some(exec) = &self.executor {
            exec.gate().clear_all();
            if let Err(e) = exec.forget_all_reads() {
                tracing::warn!("could not clear what chats read from outside: {e}");
                failed.push("what chats read from outside");
            }
            if let Err(e) = exec.forget_all() {
                tracing::warn!("could not clear the tool ledger: {e}");
                failed.push("tool history");
            }
        }
        match self.db() {
            Ok(db) => {
                let r = store::delete_all(&db)
                    .and_then(|()| settings::delete_all(&db))
                    .and_then(|()| crate::skills::delete_all(&db))
                    .and_then(|()| crate::chat_thinking::delete_all(&db))
                    .and_then(|()| crate::runs::delete_all(&db))
                    .and_then(|()| crate::chat_files::delete_all(&db, self.chat_files_root()));
                let artifacts = dn_artifacts::ArtifactStore::new(&db).delete_all();
                if let Err(e) = &artifacts {
                    tracing::warn!("could not delete artifacts: {e}");
                    failed.push("artifacts");
                }
                if r.is_ok() {
                    self.models.set_remote_servers(&[]);
                    self.models.set_provider_models(&Default::default());
                    self.models.set_models_off(&Default::default());
                }
                if let Err(e) = dn_sync::link::forget(&db) {
                    tracing::warn!("could not forget the paired Node: {e}");
                    failed.push("the paired Node");
                }
                if let Err(e) = dn_tools::results::delete_all(&db) {
                    tracing::warn!("could not delete kept tool results: {e}");
                    failed.push("tool results");
                }
                if let Err(e) = dn_knowledge::delete_all(&db) {
                    tracing::warn!("could not delete the knowledge index: {e}");
                    failed.push("knowledge index");
                }
                if let Err(e) = crate::chat_profile::delete_all(&db) {
                    tracing::warn!("could not delete the chats' copies of memory: {e}");
                    failed.push("memories");
                }
                if let Err(e) = dn_memory::delete_all_local(&db) {
                    tracing::warn!("could not delete memories: {e}");
                    failed.push("memories");
                }
                if let Some(root) = &self.project_files {
                    match std::fs::remove_dir_all(root) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => {
                            tracing::warn!("could not delete project files: {e}");
                            failed.push("project files");
                        }
                    }
                }
                if let Err(e) = r {
                    tracing::warn!("could not clear the database: {e}");
                    failed.push("chats and settings");
                } else if artifacts.is_ok()
                    // Rewrite the file so deleted rows don't linger in free pages or the WAL.
                    && let Err(e) = db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
                {
                    // The rows are gone (secure_delete zeroed them); only compaction failed.
                    tracing::warn!("could not compact the database: {e}");
                    failed.push("compacting the database file");
                }
            }
            Err(_) => failed.push("chats and settings"),
        }
        // The host's own add-on data again, so nothing is left even when this runs alone.
        if !crate::addons::wipe(self).is_empty() {
            failed.push("part of an add-on's data");
        }
        lock(&self.live).clear();
        failed
    }

    /// A chat was purged while the app runs (by sync, from another device): stop its reply
    /// if one is being written, and remove what the app keeps for it outside dn-store, as
    /// start-up does for every tombstone. Blocking. Returns the parts it could not remove.
    pub fn forget_purged_chat(&self, conversation_id: Id) -> Vec<&'static str> {
        self.stop(conversation_id);
        self.forget_grants_model(conversation_id);
        match self.db() {
            Ok(db) => forget_chat_data(
                &db,
                self.executor.as_deref(),
                self.chat_files_root(),
                conversation_id,
            ),
            Err(_) => vec!["its artifacts, skill, sources and tool history"],
        }
    }

    /// Deletes one incognito chat for good, with everything the app keeps for it: its messages,
    /// artifacts, attached files, tool history, sources and grants. A running answer is stopped
    /// and waited for first, so nothing is written after. Anything but an incognito chat is
    /// refused and left whole. When a part can't be removed the chat itself stays (the next start
    /// deletes it again), and the error names the parts. Blocking apart from the wait.
    pub async fn discard_incognito(self: &Arc<Self>, conversation_id: Id) -> IpcResult<()> {
        self.discard_incognito_waiting(conversation_id, Duration::from_secs(10))
            .await
    }

    async fn discard_incognito_waiting(
        self: &Arc<Self>,
        conversation_id: Id,
        wait: Duration,
    ) -> IpcResult<()> {
        let this = Arc::clone(self);
        // Found even when the chat was deleted and is waiting for its purge: it is still here,
        // with what it kept, until something removes it.
        let is_incognito = tauri::async_runtime::spawn_blocking(move || {
            Ok::<_, IpcError>(store::is_incognito_chat(&*this.db()?, conversation_id)?)
        })
        .await
        .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))??;
        if !is_incognito {
            return Err(IpcError::invalid(
                "Only an incognito chat is deleted this way.",
            ));
        }
        // No answer can start in the chat from here on (`reserve` refuses it), and the ones
        // running, stopped by Stop earlier or not, are waited for until they have stored their
        // last write, so nothing is written after the rows are gone.
        self.mark_discarding(&[conversation_id]);
        let result = self.discard_marked(conversation_id, wait).await;
        self.unmark_discarding(&[conversation_id]);
        result
    }

    async fn discard_marked(
        self: &Arc<Self>,
        conversation_id: Id,
        wait: Duration,
    ) -> IpcResult<()> {
        if !self.stop_chat_and_wait(conversation_id, wait).await {
            return Err(IpcError::new(
                "busy",
                "The answer is still being stopped. Try again in a moment.",
            ));
        }
        let this = Arc::clone(self);
        tauri::async_runtime::spawn_blocking(move || {
            let failed = this.forget_purged_chat(conversation_id);
            if !failed.is_empty() {
                return Err(IpcError::new(
                    "failed",
                    format!(
                        "Couldn't delete the chat completely: {}. It is deleted again the next time Almend starts.",
                        failed.join(", ")
                    ),
                ));
            }
            let db = this.db()?;
            store::purge_incognito_chat(&db, conversation_id)?;
            dn_store::checkpoint(&db);
            Ok(())
        })
        .await
        .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))?
    }

    /// At quit: deletes every incognito chat left, as [`Self::discard_incognito`] does. Quitting
    /// never stalls: the whole of it (the database, the runs that are ending, the deletions)
    /// gets three seconds, and a chat not removed in time stays for the next start.
    /// Blocking.
    pub fn discard_incognito_at_exit(&self) {
        self.discard_incognito_within(Duration::from_secs(3));
    }

    fn discard_incognito_within(&self, budget: Duration) {
        let deadline = Instant::now() + budget;
        let left = || deadline.saturating_duration_since(Instant::now());
        let ids: Vec<Id> = match self.db_within(left()) {
            Ok(Some(db)) => match store::incognito_chat_ids(&db) {
                Ok(ids) => ids,
                Err(e) => {
                    tracing::warn!("could not list the incognito chats at quit: {e}");
                    return;
                }
            },
            Ok(None) => {
                tracing::warn!(
                    "the database stayed busy at quit; incognito chats are deleted at the next start"
                );
                return;
            }
            Err(_) => return,
        };
        if ids.is_empty() {
            return;
        }
        // No answer starts in them from here on; the ones running are stopped and waited for
        // until they have stored their last write, so none lands after its chat is gone.
        self.mark_discarding(&ids);
        for id in &ids {
            self.stop(*id);
        }
        while ids.iter().any(|id| self.has_live_run(*id)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        // One hold of the database for all of it: what is left is local deletes.
        match self.db_within(left()) {
            Ok(Some(db)) => {
                let mut purged = false;
                for id in &ids {
                    if Instant::now() >= deadline {
                        tracing::warn!("quit ran out of time; the other incognito chats stay");
                        break;
                    }
                    if self.has_live_run(*id) {
                        tracing::warn!("an answer was still ending at quit; its chat stays");
                        continue;
                    }
                    self.forget_grants_model(*id);
                    let failed = forget_chat_data(
                        &db,
                        self.executor.as_deref(),
                        self.chat_files_root(),
                        *id,
                    );
                    if !failed.is_empty() {
                        continue;
                    }
                    match store::purge_incognito_chat(&db, *id) {
                        Ok(_) => purged = true,
                        Err(e) => tracing::warn!("could not delete an incognito chat at quit: {e}"),
                    }
                }
                // One checkpoint for all of them, and only if there is time: it can wait for
                // readers on other connections.
                if purged && Instant::now() < deadline {
                    dn_store::checkpoint(&db);
                }
            }
            Ok(None) => tracing::warn!(
                "the database stayed busy at quit; incognito chats are deleted at the next start"
            ),
            Err(_) => {}
        }
        self.unmark_discarding(&ids);
    }

    /// Marks chats as being deleted (no answer starts in them). Counted, so two deletions of one
    /// chat that overlap don't clear each other's mark.
    fn mark_discarding(&self, ids: &[Id]) {
        let mut marks = lock(&self.discarding);
        for id in ids {
            *marks.entry(*id).or_insert(0) += 1;
        }
    }

    fn unmark_discarding(&self, ids: &[Id]) {
        let mut marks = lock(&self.discarding);
        for id in ids {
            if let Some(n) = marks.get_mut(id) {
                *n -= 1;
                if *n == 0 {
                    marks.remove(id);
                }
            }
        }
    }

    /// Whether a run reserved for the chat has not ended: its slot is taken, or it was stopped
    /// (which frees the slot at once) and is still storing what it wrote.
    fn has_live_run(&self, conversation_id: Id) -> bool {
        lock(&self.running).contains_key(&conversation_id)
            || lock(&self.alive).values().any(|c| *c == conversation_id)
    }

    /// Cancels the chat's running answer, if any, and waits (up to `timeout`) until it has
    /// ended. Returns false when it hadn't ended by then.
    async fn stop_chat_and_wait(&self, conversation_id: Id, timeout: Duration) -> bool {
        if let Some(r) = lock(&self.running).get(&conversation_id) {
            r.cancel.cancel();
        }
        let deadline = Instant::now() + timeout;
        while self.has_live_run(conversation_id) {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    }

    /// The chat's grants end with it: so does the model they were given under (#878).
    pub fn forget_grants_model(&self, conversation_id: Id) {
        lock(&self.grants_model).remove(&conversation_id);
    }

    pub fn is_generating(&self, conversation_id: Id) -> bool {
        lock(&self.running).contains_key(&conversation_id)
    }

    /// Appends streamed text; returns the UTF-16 length before it (the UI's string unit),
    /// which lets the UI skip deltas it already has after reopening a chat.
    pub fn append_live(&self, message_id: Id, text: &str) -> u32 {
        let mut live = lock(&self.live);
        let l = live.entry(message_id).or_default();
        let before = l.utf16_len;
        l.text.push_str(text);
        l.utf16_len += text.encode_utf16().count() as u32;
        before
    }

    pub fn live_len(&self, message_id: Id) -> u32 {
        lock(&self.live).get(&message_id).map_or(0, |l| l.utf16_len)
    }

    pub fn live_text(&self, message_id: Id) -> String {
        lock(&self.live)
            .get(&message_id)
            .map(|l| l.text.clone())
            .unwrap_or_default()
    }

    pub fn end_live(&self, message_id: Id) {
        lock(&self.live).remove(&message_id);
    }

    /// Messages of a conversation, with streaming answers filled in from memory.
    pub fn list_messages(&self, conversation_id: Id) -> IpcResult<Vec<store::StoredMessage>> {
        let mut msgs = store::list_messages(&*self.db()?, conversation_id)?;
        let live = lock(&self.live);
        for m in &mut msgs {
            if m.status == store::MessageStatus::Streaming
                && let Some(l) = live.get(&m.id)
            {
                m.content = vec![dn_core::chat::ContentPart::Text {
                    text: l.text.clone(),
                }];
            }
        }
        Ok(msgs)
    }

    // ---- approvals (dn-tools gate ↔ UI)

    pub(crate) fn start_approval_bridge(
        self: &Arc<Self>,
        mut rx: tokio::sync::mpsc::Receiver<ApprovalRequest>,
    ) {
        let state = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            loop {
                // Sweep for expired requests only while some are waiting; otherwise just
                // wait for the next request.
                let waiting = !lock(&state.approvals).is_empty();
                let req = if waiting {
                    tokio::select! {
                        req = rx.recv() => req,
                        _ = tokio::time::sleep(Duration::from_millis(500)) => {
                            state.prune_closed_approvals();
                            continue;
                        }
                    }
                } else {
                    rx.recv().await
                };
                match req {
                    Some(req) => state.add_approval(req),
                    None => break,
                }
            }
        });
    }

    /// Holds a pending request and shows it in the UI. Never answered here: no
    /// auto-allow, the user decides (or the gate's timeout denies).
    pub fn add_approval(&self, req: ApprovalRequest) {
        self.prune_closed_approvals();
        if req.is_closed() {
            return;
        }
        // Store and announce under the same lock, so an answer (which removes the request
        // under this lock) can't emit `Resolved` before `Requested` reaches the UI. The
        // UI sink only sends on a channel; it never takes this lock.
        let prompt = req.prompt.clone();
        let mut approvals = lock(&self.approvals);
        approvals.insert(prompt.request_id, req);
        self.emit_approval(ToolEvent::Requested { prompt });
        drop(approvals);
    }

    /// Requests whose call is gone (timed out, stopped, run ended) leave the UI as expired.
    /// Keyed by request, so another run's pending approvals are never touched.
    pub fn prune_closed_approvals(&self) {
        let gone: Vec<Id> = {
            let mut m = lock(&self.approvals);
            let ids: Vec<Id> = m
                .iter()
                .filter(|(_, r)| r.is_closed())
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                m.remove(id);
            }
            ids
        };
        for request_id in gone {
            self.emit_approval(ToolEvent::Resolved {
                request_id,
                expired: true,
            });
        }
    }

    fn emit_approval(&self, ev: ToolEvent) {
        let sink = lock(&self.approval_sink).clone();
        if let Some(sink) = sink {
            sink(ev);
        }
    }

    /// The UI subscribes once; it gets the requests already waiting and server states.
    pub fn watch_tools(&self, sink: ToolSink) -> ToolSnapshot {
        *lock(&self.approval_sink) = Some(sink);
        ToolSnapshot {
            approvals: self.pending_approvals(),
            servers: lock(&self.mcp_status).values().cloned().collect(),
        }
    }

    pub fn set_mcp_status(&self, status: McpServerStatus) {
        lock(&self.mcp_status).insert(status.server_id.clone(), status.clone());
        self.emit_approval(ToolEvent::McpServer { status });
    }

    /// Updates the "to review" count of a connected server's status.
    pub fn set_mcp_review_count(&self, server_id: &str, review: usize) {
        let updated = {
            let mut all = lock(&self.mcp_status);
            match all.get_mut(server_id) {
                Some(st) if st.review != review => {
                    st.review = review;
                    Some(st.clone())
                }
                _ => None,
            }
        };
        if let Some(status) = updated {
            self.emit_approval(ToolEvent::McpServer { status });
        }
    }

    pub fn mcp_statuses(&self) -> std::collections::BTreeMap<String, McpServerStatus> {
        lock(&self.mcp_status).clone()
    }

    pub fn clear_mcp_status(&self, server_id: &str) {
        lock(&self.mcp_status).remove(server_id);
        self.emit_approval(ToolEvent::McpServerRemoved {
            server_id: server_id.to_owned(),
        });
    }

    /// Re-reviews a server's tools whenever it sends `tools/list_changed` (#178). The
    /// executor has already marked the server stale (its tools left out and refused) when the
    /// notice arrives. Holds only a weak reference, so it ends with the app state.
    pub(crate) fn watch_tool_changes(self: &Arc<Self>, executor: Arc<dn_tools::Executor>) {
        let mut changes = executor.tool_changes();
        let state = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let ids: Vec<String> = match changes.recv().await {
                    Ok(id) => vec![id],
                    // Notices were dropped: every server marked stale is reviewed again.
                    Err(RecvError::Lagged(_)) => executor.stale_servers(),
                    Err(RecvError::Closed) => return,
                };
                let Some(state) = state.upgrade() else {
                    return;
                };
                for id in ids {
                    state.tools_changed(&executor, &id).await;
                }
            }
        });
    }

    /// One server changed its tools: list them again, flag new and changed ones (they
    /// always ask until reviewed, as on connect), and only then offer them again. A failed
    /// re-list leaves the server stale, with its tools refused, and says so in its status.
    pub async fn tools_changed(&self, executor: &dn_tools::Executor, id: &str) {
        if executor.client(id).is_none() {
            // Removed meanwhile ("Delete all", or the user removed it); removal cleared it.
            return;
        }
        let _settling = self.tools_settling.hold(id);
        // Before listing: a change that arrives during this review bumps it, and `settled`
        // then leaves the server stale for the next review.
        let generation = executor.tool_list_generation(id);
        let previous = lock(&self.mcp_status).get(id).cloned();
        let name = previous
            .as_ref()
            .map_or_else(|| id.to_owned(), |p| p.name.clone());
        let revision = previous.as_ref().map_or(0, |p| p.revision) + 1;
        let failed = |message: &str| McpServerStatus {
            server_id: id.to_owned(),
            name: name.clone(),
            state: "failed",
            message: Some(message.into()),
            tools: 0,
            review: 0,
            revision,
        };
        let caps = match executor.refresh(id).await {
            Ok(caps) => caps,
            Err(e) => {
                tracing::warn!(
                    "MCP server `{id}` changed its tools, and listing them failed: {e:?}"
                );
                self.set_mcp_status(failed(
                    "It changed its tools, and they couldn't be read again. Use Reconnect.",
                ));
                return;
            }
        };
        match self.apply_tool_policy(executor, Some(id)) {
            Ok(review) => {
                executor.settled(id, generation);
                self.set_mcp_status(McpServerStatus {
                    server_id: id.to_owned(),
                    name,
                    state: "connected",
                    message: None,
                    tools: caps.len(),
                    review,
                    revision,
                });
            }
            Err(e) => {
                tracing::warn!("could not apply tool settings for `{id}`: {}", e.message);
                self.set_mcp_status(failed(
                    "It changed its tools, and its tool settings couldn't be applied. Use Reconnect.",
                ));
            }
        }
    }

    /// Connects one server (replacing a running client of the same id) and reports its
    /// status. Returns false when "Delete all local data" ran since `epoch`.
    pub async fn connect_mcp_server(
        self: &Arc<Self>,
        executor: &dn_tools::Executor,
        cfg: dn_tools::McpServerConfig,
        epoch: u64,
    ) -> bool {
        let id = cfg.id.clone();
        let name = cfg.display_name.clone().unwrap_or_else(|| id.clone());
        let status = |state, message: Option<String>, tools| McpServerStatus {
            server_id: id.clone(),
            name: name.clone(),
            state,
            message,
            tools,
            review: 0,
            revision: 0,
        };
        // Connect only what is saved now: the server may have been removed or edited while
        // this was waiting (a save's background connect, a sign-in).
        match self.mcp_server(&id) {
            Ok(current) if current == cfg => {}
            _ => return true,
        }
        executor.remove_server(&id).await;
        // A sandboxed server's folders are checked again here against what is stored, and
        // used (and approved) as resolved paths.
        let mut cfg = cfg;
        if let dn_tools::McpTransport::Stdio {
            command,
            cwd,
            sandbox: dn_tools::StdioSandbox::Sandboxed(s),
            ..
        } = &mut cfg.transport
        {
            match self
                .sandbox_limits()
                .check(command, cwd.as_deref().map(std::path::Path::new), s)
            {
                Ok(checked) => *s = checked,
                Err(why) => {
                    self.set_mcp_status(status(
                        "failed",
                        Some(format!("{name} can't start. {why}")),
                        0,
                    ));
                    return true;
                }
            }
        }
        let stdio_sandbox = match &cfg.transport {
            dn_tools::McpTransport::Stdio { sandbox, .. } => Some(sandbox.clone()),
            dn_tools::McpTransport::StreamableHttp { .. } => None,
        };
        if stdio_sandbox.is_some() && !self.local_servers {
            self.set_mcp_status(status(
                "failed",
                Some(crate::mcp::LOCAL_SERVERS_UNAVAILABLE.into()),
                0,
            ));
            return true;
        }
        // How it runs (ADR-0021 Amendment A). With no choice, or no sandbox for a sandboxed
        // server, it doesn't start and says why. Nothing falls back to running it without.
        let sandbox_for_client = match &stdio_sandbox {
            Some(dn_tools::StdioSandbox::Missing) => {
                self.set_mcp_status(status(
                    "failed",
                    Some(format!(
                        "Choose how {name} runs before it can start: in the sandbox, or with your full access."
                    )),
                    0,
                ));
                return true;
            }
            Some(dn_tools::StdioSandbox::Sandboxed(_)) => {
                let setup = self.sandbox();
                match (&setup.sandbox, &setup.state_root) {
                    (Some(sb), Some(root)) => Some((Arc::clone(sb), root.clone())),
                    _ => {
                        let why = setup
                            .problem
                            .as_deref()
                            .unwrap_or("The sandbox isn't available.");
                        self.set_mcp_status(status(
                            "failed",
                            Some(format!(
                                "{name} can't start. {why} You can choose Run without sandbox in Edit, if you trust it."
                            )),
                            0,
                        ));
                        return true;
                    }
                }
            }
            Some(dn_tools::StdioSandbox::Unsandboxed) | None => None,
        };
        if let Some(req) = crate::mcp::LaunchRequest::of(&cfg)
            && !self.approve_launch(&id, req).await
        {
            self.set_mcp_status(status(
                "failed",
                Some(
                    "Not started: you didn't allow it to run. Use Reconnect to be asked again."
                        .into(),
                ),
                0,
            ));
            return true;
        }
        self.set_mcp_status(status("connecting", None, 0));
        let secrets = self.mcp_secret_store();
        let client = match dn_tools::McpClient::new(cfg, Arc::clone(&secrets)) {
            Ok(c) => {
                let c = c.with_auth(Arc::new(dn_tools::OAuthManager::new(secrets)));
                match sandbox_for_client {
                    Some((sandbox, root)) => c.with_sandbox(sandbox, root),
                    None => c,
                }
            }
            Err(e) => {
                tracing::warn!("MCP server `{id}` is misconfigured: {e}");
                self.set_mcp_status(status(
                    "failed",
                    Some("Its settings are invalid. Edit the server to fix them.".into()),
                    0,
                ));
                return true;
            }
        };
        // Hidden from the model until the review policy below is applied, so a tool that
        // changed since it was reviewed can't auto-run in between.
        let _settling = self.tools_settling.hold(&id);
        let Some(added) = self
            .add_mcp_server_if_current(executor, client, epoch)
            .await
        else {
            return false;
        };
        match added {
            Ok(caps) => match self.apply_tool_policy(executor, Some(&id)) {
                Ok(review) => self.set_mcp_status(McpServerStatus {
                    review,
                    revision: 0,
                    ..status("connected", None, caps.len())
                }),
                Err(e) => {
                    tracing::warn!("could not apply tool settings for `{id}`: {}", e.message);
                    executor.remove_server(&id).await;
                    self.set_mcp_status(status(
                        "failed",
                        Some("Couldn't load its tool settings. Use Reconnect to try again.".into()),
                        0,
                    ));
                }
            },
            Err(e) => {
                let needs_auth = executor
                    .client(&id)
                    .is_some_and(|c| c.status() == dn_tools::ConnectionStatus::NeedsAuth);
                let needs_permission = executor.client(&id).is_some_and(|c| {
                    c.status() == dn_tools::ConnectionStatus::NeedsSandboxPermission
                });
                if needs_auth {
                    // Its sign-in is gone or refused (expired, or access revoked at the
                    // service): what came from it goes if its data rule says so (ADR-0022).
                    let message = match self.purge_server_content(&id) {
                        Ok(0) => "Sign in to use this server's tools.".to_owned(),
                        Ok(_) => format!(
                            "{name}'s sign-in ended, so what came from it was removed. Sign \
                             in to use its tools again."
                        ),
                        Err(e) => {
                            tracing::warn!("could not remove content of `{id}`: {}", e.message);
                            "Sign in to use this server's tools. What came from it earlier \
                             couldn't be removed; that's tried again when the app starts."
                                .to_owned()
                        }
                    };
                    self.set_mcp_status(status("needs_auth", Some(message), 0));
                } else if needs_permission {
                    // ADR-0021 Amendment B: Settings › Tools › Sandbox on this computer.
                    self.set_mcp_status(status(
                        "needs_sandbox_permission",
                        Some(format!(
                            "{name} needs the internet. On this Ubuntu, the sandbox needs your \
                             permission to give it a private network first."
                        )),
                        0,
                    ));
                } else {
                    tracing::warn!("MCP server `{id}` could not be added: {e}");
                    let msg = crate::agent::model_error(e).message;
                    self.set_mcp_status(status("failed", Some(msg), 0));
                }
            }
        }
        true
    }

    /// Whether the user allowed this exact command line for this server, asking (native
    /// dialog, outside the webview) when they haven't yet. A "yes" is remembered.
    async fn approve_launch(&self, id: &str, req: crate::mcp::LaunchRequest) -> bool {
        let line = req.command_line();
        let known = self
            .db()
            .ok()
            .and_then(|db| settings::mcp_launch_approved(&db, id, &line).ok())
            .unwrap_or(false);
        if known {
            return true;
        }
        let Some(approver) = self.launch_approver.get() else {
            return false;
        };
        if !approver.ask(req).await {
            return false;
        }
        match self.db() {
            Ok(db) => {
                if let Err(e) = settings::record_mcp_launch(&db, id, &line) {
                    tracing::warn!("could not remember a launch approval: {e}");
                }
            }
            Err(_) => tracing::warn!("could not remember a launch approval"),
        }
        true
    }

    /// The current `mcp_epoch` (see [`Self::delete_all_local_data`]).
    pub fn mcp_epoch_now(&self) -> u64 {
        self.mcp_epoch.load(Ordering::SeqCst)
    }

    pub fn pending_approvals(&self) -> Vec<ApprovalPrompt> {
        self.prune_closed_approvals();
        let mut v: Vec<ApprovalPrompt> = lock(&self.approvals)
            .values()
            .map(|r| r.prompt.clone())
            .collect();
        v.sort_by_key(|p| p.request_id);
        v
    }

    /// Answers a request. "Allow for this chat" is downgraded to "allow once" for
    /// destructive and sensitive capabilities (design-system §4). A request whose call is
    /// already gone is `expired`, never reported as approved.
    pub fn respond_approval(&self, request_id: Id, decision: ApprovalDecision) -> IpcResult<()> {
        let expired = || IpcError::new("expired", "This request expired before you answered.");
        let req = lock(&self.approvals)
            .remove(&request_id)
            .ok_or_else(expired)?;
        if req.is_closed() {
            self.emit_approval(ToolEvent::Resolved {
                request_id,
                expired: true,
            });
            return Err(expired());
        }
        let decision = match decision {
            ApprovalDecision::ApproveForConversation
                if req.prompt.risk >= dn_core::capability::RiskTier::Destructive =>
            {
                ApprovalDecision::Approve
            }
            d => d,
        };
        // The call can still go away between the check above and here: only a delivered
        // answer counts.
        let delivered = req.respond(decision);
        self.emit_approval(ToolEvent::Resolved {
            request_id,
            expired: !delivered,
        });
        if delivered { Ok(()) } else { Err(expired()) }
    }

    // ---- provider keys with Undo

    pub fn remember_removed_key(
        &self,
        provider_id: &str,
        secret: Secret,
        slots: Vec<(String, String)>,
        choices: crate::commands::ModelChoices,
    ) {
        let mut m = lock(&self.removed_keys);
        m.retain(|_, k| k.at.elapsed() < KEY_UNDO_WINDOW);
        m.insert(
            provider_id.to_string(),
            RemovedKey {
                secret,
                slots,
                choices,
                at: Instant::now(),
            },
        );
    }

    pub fn remember_removed_server(
        &self,
        server: settings::RemoteServer,
        key: Option<Secret>,
        slots: Vec<(String, String)>,
    ) {
        let mut m = lock(&self.removed_servers);
        m.retain(|_, r| r.at.elapsed() < KEY_UNDO_WINDOW);
        m.insert(
            server.id.clone(),
            RemovedServer {
                server,
                key,
                slots,
                at: Instant::now(),
            },
        );
    }

    /// Remembers the tasks a removed local model was the model for, until Undo or the end
    /// of its undo window (#176).
    pub fn remember_local_removal(&self, model_id: &str, slots: Vec<(String, String)>) {
        lock(&self.local_removals).insert(model_id.to_string(), slots);
    }

    /// The tasks a removed local model was the model for (taken once).
    pub fn take_local_removal(&self, model_id: &str) -> Vec<(String, String)> {
        lock(&self.local_removals)
            .remove(model_id)
            .unwrap_or_default()
    }

    /// The removed server, if still within the undo window.
    pub fn take_removed_server(&self, server_id: &str) -> Option<RemovedServer> {
        let mut m = lock(&self.removed_servers);
        m.retain(|_, r| r.at.elapsed() < KEY_UNDO_WINDOW);
        m.remove(server_id)
    }

    /// The removed key and the slots it was cleared from, if still within the window.
    pub fn take_removed_key(&self, provider_id: &str) -> Option<RestoredKey> {
        let mut m = lock(&self.removed_keys);
        m.retain(|_, k| k.at.elapsed() < KEY_UNDO_WINDOW);
        m.remove(provider_id)
            .map(|k| (k.secret, k.slots, k.choices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::capability::{ApprovalPolicy, RiskTier};

    fn prompt(risk: RiskTier) -> ApprovalPrompt {
        ApprovalPrompt {
            request_id: Id::new(),
            scope: "conv:c1".into(),
            capability_id: "mcp.fs.write_file".into(),
            title: "Write a file".into(),
            description: "Writes notes/todo.md".into(),
            risk,
            policy: ApprovalPolicy::AskOncePerConversation,
            arguments: serde_json::json!({ "path": "notes/todo.md" }),
            requester: Default::default(),
            approval_required: false,
            read: Vec::new(),
            paused: None,
            secret: None,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn approvals_wait_for_the_user_and_reach_the_ui() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let seen = Arc::new(Mutex::new(Vec::<ToolEvent>::new()));
        let s2 = Arc::clone(&seen);
        assert!(
            st.watch_tools(Arc::new(move |e| s2.lock().unwrap().push(e)))
                .approvals
                .is_empty()
        );

        let (gate, rx) = dn_tools::ApprovalGate::new(4);
        let gate = Arc::new(gate);
        st.start_approval_bridge(rx);
        let p = prompt(RiskTier::LowWrite);
        let id = p.request_id;
        let g = Arc::clone(&gate);
        let waiting = tokio::spawn(async move { g.check(p).await });

        for _ in 0..100 {
            if !st.pending_approvals().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(st.pending_approvals().len(), 1, "never auto-allowed");
        assert!(!waiting.is_finished());
        st.respond_approval(id, ApprovalDecision::ApproveForConversation)
            .unwrap();
        assert!(waiting.await.unwrap().allowed());
        assert!(gate.is_satisfied(
            "conv:c1",
            "mcp.fs.write_file",
            ApprovalPolicy::AskOncePerConversation,
            RiskTier::LowWrite
        ));
        let evs = seen.lock().unwrap();
        assert!(matches!(evs[0], ToolEvent::Requested { .. }));
        assert!(
            matches!(evs[1], ToolEvent::Resolved { request_id, expired: false } if request_id == id)
        );
        assert!(
            st.respond_approval(id, ApprovalDecision::Approve).is_err(),
            "answered once"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn destructive_calls_are_never_granted_for_the_whole_chat() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let (gate, rx) = dn_tools::ApprovalGate::new(4);
        let gate = Arc::new(gate);
        st.start_approval_bridge(rx);
        let p = prompt(RiskTier::Destructive);
        let id = p.request_id;
        let g = Arc::clone(&gate);
        let waiting = tokio::spawn(async move { g.check(p).await });
        for _ in 0..100 {
            if !st.pending_approvals().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        st.respond_approval(id, ApprovalDecision::ApproveForConversation)
            .unwrap();
        assert!(waiting.await.unwrap().allowed());
        assert!(!gate.is_satisfied(
            "conv:c1",
            "mcp.fs.write_file",
            ApprovalPolicy::AskOncePerConversation,
            RiskTier::Destructive
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closed_requests_expire_and_are_never_approved() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let seen = Arc::new(Mutex::new(Vec::<ToolEvent>::new()));
        let s2 = Arc::clone(&seen);
        st.watch_tools(Arc::new(move |e| s2.lock().unwrap().push(e)));
        let (gate, rx) = dn_tools::ApprovalGate::new(4);
        let gate = Arc::new(gate.with_timeout(Duration::from_millis(100)));
        st.start_approval_bridge(rx);
        let p = prompt(RiskTier::LowWrite);
        let id = p.request_id;
        let g = Arc::clone(&gate);
        let waiting = tokio::spawn(async move { g.check(p).await });
        assert!(!waiting.await.unwrap().allowed(), "timeout denies");
        // The request is still listed until the next sweep; answering it now must fail.
        let err = st
            .respond_approval(id, ApprovalDecision::Approve)
            .unwrap_err();
        assert_eq!(err.code, "expired");
        for _ in 0..40 {
            if seen
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, ToolEvent::Resolved { request_id, expired: true } if *request_id == id))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(seen.lock().unwrap().iter().any(
            |e| matches!(e, ToolEvent::Resolved { request_id, expired: true } if *request_id == id)
        ));
        assert!(st.pending_approvals().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_ending_run_does_not_touch_another_runs_approval() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let (gate, rx) = dn_tools::ApprovalGate::new(4);
        let gate = Arc::new(gate);
        st.start_approval_bridge(rx);
        // Run A's call is cancelled (its future dropped); run B's call keeps waiting.
        let (ga, gb) = (Arc::clone(&gate), Arc::clone(&gate));
        let a = tokio::spawn(async move { ga.check(prompt(RiskTier::LowWrite)).await });
        let pb = prompt(RiskTier::LowWrite);
        let b_id = pb.request_id;
        let b = tokio::spawn(async move { gb.check(pb).await });
        for _ in 0..100 {
            if st.pending_approvals().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        a.abort();
        let _ = a.await;
        st.prune_closed_approvals();
        let pending = st.pending_approvals();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request_id, b_id);
        st.respond_approval(b_id, ApprovalDecision::Approve)
            .unwrap();
        assert!(b.await.unwrap().allowed());
    }

    #[test]
    fn open_wires_the_ledger_and_marks_interrupted_calls() {
        let dir = std::env::temp_dir().join(format!("dn-app-open-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        {
            let c = dn_store::open(&path, &migration_sets()).unwrap();
            assert!(dn_store::migrate::applied_version(&c, "tool_ledger").unwrap() > 0);
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            assert!(st.executor.is_some());
            assert!(
                st.executor
                    .as_ref()
                    .unwrap()
                    .unknown_outcomes()
                    .unwrap()
                    .is_empty()
            );
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chat_purged_while_the_app_runs_loses_the_apps_data_for_it_too() {
        let dir = std::env::temp_dir().join(format!("dn-app-forget-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            let (gone, kept) = {
                let c = st.db().unwrap();
                let gone = store::create_conversation(&c, "gone").unwrap();
                let kept = store::create_conversation(&c, "kept").unwrap();
                let arts = dn_artifacts::ArtifactStore::new(&c);
                let ctx = dn_artifacts::OpContext::model(None);
                for conv in [gone.id, kept.id] {
                    arts.create(
                        conv,
                        &dn_core::artifact::ArtifactType::Html,
                        "Page",
                        "<p>x</p>",
                        &[],
                        &[],
                        &ctx,
                    )
                    .unwrap();
                    crate::skills::set_chat_skill(&c, conv, Some("summarize")).unwrap();
                    crate::chat_thinking::set_chat_thinking(
                        &c,
                        conv,
                        Some(dn_core::chat::ThinkingLevel::High),
                    )
                    .unwrap();
                }
                (gone.id, kept.id)
            };
            {
                // Sync purged it: dn-store's rows are gone, a tombstone stays.
                let c = st.db().unwrap();
                store::delete_conversation(&c, gone).unwrap();
                store::purge_deleted(&c, i64::MAX).unwrap();
            }
            assert!(st.forget_purged_chat(gone).is_empty());
            let c = st.db().unwrap();
            let arts = dn_artifacts::ArtifactStore::new(&c);
            assert!(arts.list(gone).unwrap().is_empty());
            assert_eq!(arts.list(kept).unwrap().len(), 1);
            assert_eq!(crate::skills::chat_skill(&c, gone).unwrap(), None);
            assert!(crate::skills::chat_skill(&c, kept).unwrap().is_some());
            assert_eq!(crate::chat_thinking::chat_thinking(&c, gone).unwrap(), None);
            assert!(
                crate::chat_thinking::chat_thinking(&c, kept)
                    .unwrap()
                    .is_some()
            );
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn open_purges_incognito_chats_with_their_artifacts_memories_and_index_entry() {
        let dir = std::env::temp_dir().join(format!("dn-app-incognito-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let (secret, kept) = {
            let c = dn_store::open(&path, &migration_sets()).unwrap();
            let secret = store::create_conversation_with(&c, "Surprise party", None, true).unwrap();
            let kept = store::create_conversation(&c, "kept").unwrap();
            for conv in [secret.id, kept.id] {
                store::add_message(&c, conv, store::NewMessage::user_text("party at Lisbon"))
                    .unwrap();
                dn_memory::chats::index_chat(&c, conv, None, &|_| false).unwrap();
            }
            let arts = dn_artifacts::ArtifactStore::new(&c);
            let ctx = dn_artifacts::OpContext::model(None);
            let html = dn_core::artifact::ArtifactType::Html;
            for conv in [secret.id, kept.id] {
                arts.create(conv, &html, "Invite", "<p>party</p>", &[], &[], &ctx)
                    .unwrap();
            }
            (secret, kept)
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            let db = st.db().unwrap();
            assert!(matches!(
                store::get_conversation(&db, secret.id),
                Err(dn_store::StoreError::NotFound(_))
            ));
            let left: i64 = db
                .query_row(
                    "SELECT COUNT(*) FROM store_conversations WHERE incognito = 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(left, 0, "no incognito chat survives a restart");
            let arts = dn_artifacts::ArtifactStore::new(&db);
            assert!(arts.list(secret.id).unwrap().is_empty(), "its artifacts go");
            assert_eq!(arts.list(kept.id).unwrap().len(), 1);
            let src = dn_memory::chats::source_id(secret.id);
            assert!(
                dn_knowledge::Index::new(&db)
                    .search(&[src.as_str()], "party", 5, None)
                    .unwrap()
                    .is_empty(),
                "and its chat-search entry"
            );
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stopped_run_still_storing_holds_the_deletion_and_no_answer_starts_meanwhile() {
        let dir = std::env::temp_dir().join(format!("dn-app-discard-run-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            let chat = st.create_conversation_with(None, true).unwrap();
            let (token, _cancel) = st.reserve(chat.id).unwrap().into_parts();
            // The Stop button frees the slot at once; the run is still storing its text.
            assert!(st.stop(chat.id));
            assert!(!st.is_generating(chat.id));
            let (st2, id) = (Arc::clone(&st), chat.id);
            let deleting = tokio::spawn(async move { st2.discard_incognito(id).await });
            // Wait until the deletion has marked the chat (from then no answer can start): the
            // spawned task may not have run yet when the clock says it has had time to.
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !lock(&st.discarding).contains_key(&chat.id) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the deletion never began"
                );
                tokio::task::yield_now().await;
            }
            // It must not finish while the run holds the chat; waiting longer only gives a
            // wrong deletion more time to show itself, it can't fail a right one.
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(
                !deleting.is_finished(),
                "the deletion must wait for the run"
            );
            assert_eq!(st.reserve(chat.id).err().unwrap().code, "busy");
            assert!(store::get_conversation(&st.db().unwrap(), chat.id).is_ok());
            // The run ends: now the chat goes.
            st.release(chat.id, token);
            deleting.await.unwrap().unwrap();
            assert!(store::get_conversation(&st.db().unwrap(), chat.id).is_err());
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An incognito chat with a message and an artifact in it.
    fn secret_chat_with_an_artifact(st: &AppState) -> Id {
        let chat = st.create_conversation_with(None, true).unwrap();
        let db = st.db().unwrap();
        store::add_message(
            &db,
            chat.id,
            store::NewMessage::user_text("party at Lisbon"),
        )
        .unwrap();
        dn_artifacts::ArtifactStore::new(&db)
            .create(
                chat.id,
                &dn_core::artifact::ArtifactType::Html,
                "Invite",
                "<p>party</p>",
                &[],
                &[],
                &dn_artifacts::OpContext::model(None),
            )
            .unwrap();
        chat.id
    }

    fn artifacts_of(st: &AppState, chat: Id) -> usize {
        dn_artifacts::ArtifactStore::new(&st.db().unwrap())
            .list(chat)
            .unwrap()
            .len()
    }

    #[test]
    fn quit_does_not_wait_for_a_busy_database_and_the_chat_stays_for_the_next_start() {
        let dir = std::env::temp_dir().join(format!("dn-app-quit-busy-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let chat = secret_chat_with_an_artifact(&st);
            let held = st.db().unwrap();
            let started = Instant::now();
            st.discard_incognito_within(Duration::from_millis(150));
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "quit must not hang"
            );
            drop(held);
            assert!(store::get_conversation(&st.db().unwrap(), chat).is_ok());
            assert_eq!(artifacts_of(&st, chat), 1);
            // Not busy: it goes.
            st.discard_incognito_within(Duration::from_secs(3));
            assert!(store::get_conversation(&st.db().unwrap(), chat).is_err());
            assert_eq!(artifacts_of(&st, chat), 0);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn quit_waits_for_a_streaming_answer_to_end_and_keeps_the_chat_if_it_does_not() {
        let dir = std::env::temp_dir().join(format!("dn-app-quit-run-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let chat = secret_chat_with_an_artifact(&st);
            let (token, _cancel) = st.reserve(chat).unwrap().into_parts();
            // The answer doesn't end in time: nothing of the chat is deleted under it.
            st.discard_incognito_within(Duration::from_millis(150));
            assert!(store::get_conversation(&st.db().unwrap(), chat).is_ok());
            assert_eq!(artifacts_of(&st, chat), 1);
            // It ends while quit waits: then the chat goes, with its artifact.
            let (st2, ended) = (Arc::clone(&st), chat);
            let run = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                st2.release(ended, token);
            });
            st.discard_incognito_within(Duration::from_secs(5));
            run.join().unwrap();
            assert!(store::get_conversation(&st.db().unwrap(), chat).is_err());
            assert_eq!(artifacts_of(&st, chat), 0);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_deleted_incognito_chat_still_waiting_for_its_purge_is_discarded_too() {
        let dir = std::env::temp_dir().join(format!("dn-app-discard-soft-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let chat = secret_chat_with_an_artifact(&st);
            store::delete_conversation(&st.db().unwrap(), chat).unwrap();
            st.discard_incognito(chat).await.unwrap();
            assert!(
                store::incognito_chat_ids(&st.db().unwrap())
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(artifacts_of(&st, chat), 0);
            // A chat with no row at all is not found (the page counts that as deleted).
            let err = st.discard_incognito(chat).await.unwrap_err();
            assert_eq!(err.code, "not_found");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn two_deletions_of_one_chat_do_not_clear_each_others_mark() {
        let dir = std::env::temp_dir().join(format!("dn-app-discard-marks-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let chat = st.create_conversation_with(None, true).unwrap().id;
            st.mark_discarding(&[chat]);
            st.mark_discarding(&[chat]);
            st.unmark_discarding(&[chat]);
            assert_eq!(st.reserve(chat).err().unwrap().code, "busy");
            st.unmark_discarding(&[chat]);
            assert!(st.reserve(chat).is_ok());
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_part_that_cannot_be_removed_keeps_the_chat_and_says_which() {
        let dir = std::env::temp_dir().join(format!("dn-app-discard-fail-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let chat = secret_chat_with_an_artifact(&st);
            st.db()
                .unwrap()
                .execute_batch("DROP TABLE app_chat_files")
                .unwrap();
            let err = st.discard_incognito(chat).await.unwrap_err();
            assert_eq!(err.code, "failed");
            assert!(err.message.contains("attached files"), "{}", err.message);
            // The chat and its messages stay (the next start deletes it again).
            let db = st.db().unwrap();
            assert!(store::get_conversation(&db, chat).is_ok());
            assert_eq!(store::list_messages(&db, chat).unwrap().len(), 1);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stopped_run_that_never_ends_leaves_the_chat_and_reports_busy() {
        let dir = std::env::temp_dir().join(format!("dn-app-discard-busy-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let chat = secret_chat_with_an_artifact(&st);
            let (token, _cancel) = st.reserve(chat).unwrap().into_parts();
            let err = st
                .discard_incognito_waiting(chat, Duration::from_millis(100))
                .await
                .unwrap_err();
            assert_eq!(err.code, "busy");
            assert!(store::get_conversation(&st.db().unwrap(), chat).is_ok());
            // The deletion lets go of the chat: once the run has ended, it can be tried again.
            st.release(chat, token);
            st.discard_incognito(chat).await.unwrap();
            assert!(store::get_conversation(&st.db().unwrap(), chat).is_err());
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn start_up_removes_artifacts_of_chats_that_no_longer_exist_and_only_those() {
        let dir = std::env::temp_dir().join(format!("dn-app-orphans-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let (gone, kept) = {
            let c = dn_store::open(&path, &migration_sets()).unwrap();
            let gone = store::create_conversation(&c, "gone").unwrap().id;
            let kept = store::create_conversation(&c, "kept").unwrap().id;
            let arts = dn_artifacts::ArtifactStore::new(&c);
            for chat in [gone, kept] {
                arts.create(
                    chat,
                    &dn_core::artifact::ArtifactType::Html,
                    "Doc",
                    "<p>x</p>",
                    &[],
                    &[],
                    &dn_artifacts::OpContext::model(None),
                )
                .unwrap();
            }
            // The chat's row is gone, its artifact is not (a deletion that stopped half-way).
            c.execute(
                "DELETE FROM store_conversations WHERE id = ?1",
                [gone.to_string()],
            )
            .unwrap();
            (gone, kept)
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            assert_eq!(artifacts_of(&st, gone), 0);
            assert_eq!(artifacts_of(&st, kept), 1);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_sweep_removes_attached_files_and_stray_folders_of_chats_that_no_longer_exist() {
        let dir = std::env::temp_dir().join(format!("dn-app-orphan-files-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let root = st.chat_files_root().unwrap().to_path_buf();
            let (gone, kept) = (
                st.create_conversation().unwrap().id,
                st.create_conversation().unwrap().id,
            );
            let csv = dir.join("t.csv");
            std::fs::write(&csv, b"a\n1\n").unwrap();
            for chat in [gone, kept] {
                crate::chat_files::add(&st, chat, std::slice::from_ref(&csv)).unwrap();
            }
            // A folder whose rows were deleted but whose copies were not.
            let stray = Id::new();
            std::fs::create_dir_all(root.join(stray.to_string())).unwrap();
            std::fs::write(root.join(stray.to_string()).join("copy"), b"x").unwrap();
            st.db()
                .unwrap()
                .execute(
                    "DELETE FROM store_conversations WHERE id = ?1",
                    [gone.to_string()],
                )
                .unwrap();
            forget_orphaned_chats(&st.db().unwrap(), None, Some(&root));
            let db = st.db().unwrap();
            assert!(crate::chat_files::list(&db, gone).unwrap().is_empty());
            assert!(!root.join(gone.to_string()).exists());
            assert!(!root.join(stray.to_string()).exists());
            assert_eq!(crate::chat_files::list(&db, kept).unwrap().len(), 1);
            assert!(root.join(kept.to_string()).exists());
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_sweep_keeps_what_belongs_to_a_chat_in_the_trash_or_in_a_project() {
        let dir = std::env::temp_dir().join(format!("dn-app-orphan-keep-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let root = st.chat_files_root().unwrap().to_path_buf();
            let trashed = secret_chat_with_an_artifact(&st);
            let project = dn_store::project::create_project(&st.db().unwrap(), "P")
                .unwrap()
                .id;
            let in_project = st.create_conversation_in(Some(project)).unwrap().id;
            // Files can't be attached in an incognito chat, so the trashed chat with files is
            // an ordinary one.
            let trashed_with_files = st.create_conversation().unwrap().id;
            let csv = dir.join("t.csv");
            std::fs::write(&csv, b"a\n1\n").unwrap();
            for chat in [trashed_with_files, in_project] {
                crate::chat_files::add(&st, chat, std::slice::from_ref(&csv)).unwrap();
            }
            for chat in [trashed, trashed_with_files] {
                store::delete_conversation(&st.db().unwrap(), chat).unwrap();
            }
            forget_orphaned_chats(&st.db().unwrap(), None, Some(&root));
            // Deleted chats wait in the trash with everything they have; nothing is touched.
            assert_eq!(artifacts_of(&st, trashed), 1);
            let db = st.db().unwrap();
            assert_eq!(
                crate::chat_files::list(&db, trashed_with_files)
                    .unwrap()
                    .len(),
                1
            );
            assert_eq!(crate::chat_files::list(&db, in_project).unwrap().len(), 1);
            assert!(root.join(trashed_with_files.to_string()).exists());
            assert!(root.join(in_project.to_string()).exists());
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn leaving_deletes_an_incognito_chat_with_what_it_kept_and_never_another_chat() {
        let dir = std::env::temp_dir().join(format!("dn-app-discard-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            let secret = st.create_conversation_with(None, true).unwrap();
            let other_secret = st.create_conversation_with(None, true).unwrap();
            let kept = st.create_conversation_with(None, false).unwrap();
            {
                let db = st.db().unwrap();
                let arts = dn_artifacts::ArtifactStore::new(&db);
                let ctx = dn_artifacts::OpContext::model(None);
                let html = dn_core::artifact::ArtifactType::Html;
                for conv in [secret.id, other_secret.id, kept.id] {
                    store::add_message(&db, conv, store::NewMessage::user_text("party at Lisbon"))
                        .unwrap();
                    arts.create(conv, &html, "Invite", "<p>party</p>", &[], &[], &ctx)
                        .unwrap();
                }
            }
            // Any other chat is refused and stays whole.
            let err = st.discard_incognito(kept.id).await.unwrap_err();
            assert_eq!(err.code, "invalid_input");
            {
                let db = st.db().unwrap();
                assert!(store::get_conversation(&db, kept.id).is_ok());
                assert_eq!(store::list_messages(&db, kept.id).unwrap().len(), 1);
            }
            // An incognito chat goes with its messages and artifacts; the other one stays.
            st.discard_incognito(secret.id).await.unwrap();
            {
                let db = st.db().unwrap();
                assert!(store::get_conversation(&db, secret.id).is_err());
                let arts = dn_artifacts::ArtifactStore::new(&db);
                assert!(arts.list(secret.id).unwrap().is_empty());
                assert_eq!(arts.list(other_secret.id).unwrap().len(), 1);
                assert_eq!(arts.list(kept.id).unwrap().len(), 1);
            }
            // A chat that is gone can't be discarded again.
            assert!(st.discard_incognito(secret.id).await.is_err());
            // At quit every incognito chat left goes, and no other.
            st.discard_incognito_at_exit();
            let db = st.db().unwrap();
            assert!(store::get_conversation(&db, other_secret.id).is_err());
            assert!(store::get_conversation(&db, kept.id).is_ok());
            assert!(
                dn_artifacts::ArtifactStore::new(&db)
                    .list(other_secret.id)
                    .unwrap()
                    .is_empty()
            );
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn open_purges_deleted_chats_and_their_finished_tool_calls() {
        let dir = std::env::temp_dir().join(format!("dn-app-purge-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let (gone, kept) = {
            let c = dn_store::open(&path, &migration_sets()).unwrap();
            let gone = store::create_conversation(&c, "private title").unwrap();
            let kept = store::create_conversation(&c, "kept").unwrap();
            store::delete_conversation(&c, gone.id).unwrap();
            let arts = dn_artifacts::ArtifactStore::new(&c);
            let ctx = dn_artifacts::OpContext::model(None);
            let html = dn_core::artifact::ArtifactType::Html;
            for conv in [gone.id, kept.id] {
                arts.create(conv, &html, "Page", "<p>x</p>", &[], &[], &ctx)
                    .unwrap();
            }
            let l = dn_store::open_connection(&path).unwrap();
            let args = serde_json::json!({});
            for (key, conv) in [("done", gone.id), ("unk", gone.id), ("live", kept.id)] {
                dn_tools::ledger::claim(&l, "test-key", key, "cap", &format!("conv:{conv}"), &args)
                    .unwrap();
            }
            dn_tools::ledger::succeed(&l, "done", &serde_json::json!("ok")).unwrap();
            dn_tools::ledger::mark_unknown(&l, "unk", "cancelled").unwrap();
            dn_tools::ledger::succeed(&l, "live", &serde_json::json!("ok")).unwrap();
            // Purged by an older build: tombstone present, ledger rows left behind.
            let old = Id::new();
            c.execute(
                "INSERT INTO store_tombstones (id, deleted_at) VALUES (?1, 1)",
                [old.to_string()],
            )
            .unwrap();
            dn_tools::ledger::claim(&l, "test-key", "old", "cap", &format!("conv:{old}"), &args)
                .unwrap();
            dn_tools::ledger::succeed(&l, "old", &serde_json::json!("ok")).unwrap();
            (gone, kept)
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            let exec = st.executor.as_ref().unwrap();
            assert!(exec.ledger_entry("done").unwrap().is_none());
            assert!(
                exec.ledger_entry("old").unwrap().is_none(),
                "older purge cleaned up"
            );
            assert!(exec.ledger_entry("live").unwrap().is_some());
            // The unknown write waits for the user, then goes once resolved.
            assert!(exec.ledger_entry("unk").unwrap().is_some());
            {
                let db = st.db().unwrap();
                assert!(store::is_purged(&db, &gone.id.to_string()).unwrap());
                assert!(store::get_conversation(&db, kept.id).is_ok());
                let arts = dn_artifacts::ArtifactStore::new(&db);
                assert!(
                    arts.list(gone.id).unwrap().is_empty(),
                    "a purged chat's artifacts go"
                );
                assert_eq!(arts.list(kept.id).unwrap().len(), 1);
                let titles: i64 = db
                    .query_row(
                        "SELECT COUNT(*) FROM store_conversations WHERE title = 'private title'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(titles, 0);
            }
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn open_purges_deleted_projects_with_their_chats_and_file_copies() {
        use dn_store::project;
        let dir = std::env::temp_dir().join(format!("dn-app-projects-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let root = dir.join(crate::projects::FILES_DIR);
        let src = dir.join("notes.md");
        let (gone, kept, gone_chat, gone_file, kept_file) = {
            let c = dn_store::open(&path, &migration_sets()).unwrap();
            std::fs::write(&src, b"secret notes").unwrap();
            let gone = project::create_project(&c, "private project").unwrap();
            let kept = project::create_project(&c, "kept").unwrap();
            let chat = store::create_conversation_in(&c, "in project", Some(gone.id)).unwrap();
            let gf = crate::projects::import(&c, &root, gone.id, &src).unwrap();
            let kf = crate::projects::import(&c, &root, kept.id, &src).unwrap();
            project::delete_project(&c, gone.id).unwrap();
            (gone, kept, chat, gf, kf)
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            assert_eq!(st.project_files_root(), Some(root.as_path()));
            let db = st.db().unwrap();
            assert!(store::is_purged(&db, &gone_chat.id.to_string()).unwrap());
            assert_eq!(project::project_tombstones(&db).unwrap()[0].0, gone.id);
            assert_eq!(project::file_tombstones(&db).unwrap()[0].0, gone_file.id);
            assert_eq!(project::list_projects(&db).unwrap()[0].project.id, kept.id);
            assert!(!project::file_path(&root, &gone_file).exists());
            assert!(project::file_path(&root, &kept_file).exists());
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keychain_list_says_when_the_keychain_failed_instead_of_none_saved() {
        use crate::secrets::{SecretError, tests::failing};
        for (err, word) in [
            (
                (|| SecretError::Unavailable("no secret service".into())) as fn() -> SecretError,
                "keychain",
            ),
            (|| SecretError::Denied("locked".into()), "wasn't allowed"),
        ] {
            let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
            let st = AppState::new(conn, ModelRegistry::default(), failing(err));
            let e = st.keychain_entries();
            assert!(e.entries.is_empty());
            assert!(e.problem.expect("says why").contains(word));
        }
        let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
        let st = AppState::new(conn, ModelRegistry::default(), Keys::memory());
        assert_eq!(st.keychain_entries(), KeychainEntries::default());
    }

    #[test]
    fn removed_servers_wait_for_undo_and_delete_all_drops_them_and_their_keys() {
        let keys = Keys::memory();
        let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
        let st = AppState::new(conn, ModelRegistry::default(), keys.clone());
        let server = settings::RemoteServer {
            id: "box".into(),
            name: "Box".into(),
            base_url: "http://localhost:11434/v1".into(),
            family: Default::default(),
            models: vec![],
            forwards: None,
            preset: None,
        };
        st.remember_removed_server(
            server.clone(),
            Some(Secret::new("k")),
            vec![("chat".into(), "remote:box:m".into())],
        );
        let r = st.take_removed_server("box").expect("within the window");
        assert_eq!(r.server, server);
        assert_eq!(r.key.unwrap().expose(), "k");
        assert!(st.take_removed_server("box").is_none(), "taken once");
        // A saved server's key is deleted by Delete all local data, and so is a pending undo.
        keys.set(&server.key_id(), &Secret::new("saved")).unwrap();
        st.save_settings(&Settings {
            remote_servers: vec![server.clone()],
            ..Default::default()
        })
        .unwrap();
        st.remember_removed_server(server.clone(), None, vec![]);
        assert_eq!(st.keychain_entries().entries, ["Box server key"]);
        assert!(st.wipe_local_data().is_empty());
        assert!(!keys.has(&server.key_id()).unwrap());
        assert!(st.take_removed_server("box").is_none());
        assert!(st.settings().unwrap().remote_servers.is_empty());
    }

    /// #448: a test's app state never points at the person's data. A test ran "Delete all
    /// local data" on `open_for_tests` and removed the real models folder.
    #[test]
    fn open_for_tests_keeps_models_and_data_in_the_test_folder() {
        let dir = std::env::temp_dir().join(format!("dn-app-real-paths-{}", Id::new()));
        let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
        let local = st.models.local.clone().expect("a local models instance");
        assert!(local.dir().starts_with(&dir), "{}", local.dir().display());
        assert_ne!(local.dir(), dn_models::download::default_models_dir());
        if std::env::var_os("ALMEND_DATA_DIR").is_none() {
            assert_eq!(crate::data_dir(), None, "no default data folder in tests");
        }
        drop(st);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// "Delete all local data" removes the Node role too: its folder, keys and licence. Before
    /// that the keychain list names it, so the confirmation says what will go.
    #[cfg(all(unix, feature = "commercial"))]
    #[test]
    fn wipe_local_data_removes_the_node_role_and_the_list_names_it() {
        use dn_node::config::SecretsConfig;
        let dir = std::env::temp_dir().join(format!("dn-app-wipe-node-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
        let mut st = AppState::new(conn, ModelRegistry::default(), Keys::memory());
        st.data_dir = Some(dir.clone());
        assert!(
            !st.keychain_entries()
                .entries
                .iter()
                .any(|e| e.contains("Node"))
        );
        let node = dir.join("node");
        // What activation and a first start leave (a licence can't be made here: the test key
        // is dn-node's own): node.json, and keys in the Node's own store.
        dn_node::config::NodeConfig::new(
            "Desk".into(),
            dn_node::config::DEFAULT_LISTEN.parse().unwrap(),
            SecretsConfig::InsecurePlaintext,
            "UTC".into(),
        )
        .unwrap()
        .create(&node)
        .unwrap();
        dn_secrets::server::open(
            &SecretsConfig::InsecurePlaintext.choice(),
            &node,
            &|_: &str| None,
        )
        .unwrap()
        .set(
            &dn_sync::identity::secret_id(),
            &dn_secrets::Secret::new("the Node's keys".to_owned()),
        )
        .unwrap();
        assert!(node.join("node.json").exists());
        assert!(
            st.keychain_entries()
                .entries
                .contains(&"this computer's Node keys and licence".to_owned())
        );
        assert!(st.wipe_local_data().is_empty());
        assert!(!node.exists(), "the Node's folder is gone");
        assert!(
            !st.keychain_entries()
                .entries
                .iter()
                .any(|e| e.contains("Node"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wipe_local_data_removes_projects_and_their_files() {
        use dn_store::project;
        let dir = std::env::temp_dir().join(format!("dn-app-wipe-projects-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.txt");
        std::fs::write(&src, b"a").unwrap();
        let root = dir.join(crate::projects::FILES_DIR);
        let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
        let mut st = AppState::new(conn, ModelRegistry::default(), Keys::memory());
        st.project_files = Some(root.clone());
        {
            let db = st.db().unwrap();
            let p = project::create_project(&db, "p").unwrap();
            crate::projects::import(&db, &root, p.id, &src).unwrap();
        }
        assert!(st.wipe_local_data().is_empty());
        assert!(!root.exists());
        assert!(
            project::list_projects(&st.db().unwrap())
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wipe_local_data_clears_chats_settings_ledger_and_keys() {
        let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
        let keys = Keys::memory();
        let mut st = AppState::new(conn, ModelRegistry::default(), keys.clone());
        // Tests run local (stdio) servers, also in a `--features flatpak` build.
        st.local_servers = true;
        let ledger = dn_store::open_in_memory(&migration_sets()).unwrap();
        let (gate, _approvals) = dn_tools::ApprovalGate::new(1);
        let exec = Arc::new(dn_tools::Executor::new(
            Arc::new(gate),
            Arc::new(Mutex::new(ledger)),
        ));
        st.executor = Some(Arc::clone(&exec));

        let c = st.create_conversation().unwrap();
        dn_artifacts::ArtifactStore::new(&st.db().unwrap())
            .create(
                c.id,
                &dn_core::artifact::ArtifactType::Html,
                "Page",
                "<p>x</p>",
                &[],
                &[],
                &dn_artifacts::OpContext::model(None),
            )
            .unwrap();
        let mut settings = st.settings().unwrap();
        settings
            .slots
            .insert("chat".into(), "byok:openai:gpt-5".into());
        settings.mcp_servers = vec![
            serde_json::from_value(serde_json::json!({
                "id": "gh",
                "transport": {
                    "type": "streamable_http",
                    "url": "https://example.test/mcp",
                    "headers": {},
                    "oauth": { "credential_secret_id": "mcp.gh.oauth" }
                }
            }))
            .unwrap(),
        ];
        st.save_settings(&settings).unwrap();
        keys.set("openai", &Secret::new("test-key")).unwrap();
        keys.set(HF_TOKEN_PROVIDER_ID, &Secret::new("test-hf"))
            .unwrap();
        keys.store
            .set(
                &dn_secrets::SecretId::mcp("mcp.gh.oauth"),
                &Secret::new("{}"),
            )
            .unwrap();

        assert_eq!(
            st.keychain_entries().entries,
            [
                "OpenAI key",
                "Hugging Face token",
                "1 tool-server secret or sign-in"
            ]
        );
        {
            let db = st.db().unwrap();
            dn_knowledge::Index::new(&db)
                .sync_source(
                    "project",
                    &[dn_knowledge::SourceFile {
                        file_id: "f".into(),
                        display_path: "notes.md".into(),
                        content: b"private project notes".to_vec(),
                    }],
                    None,
                )
                .unwrap();
            dn_knowledge::record_sources(
                &db,
                "m",
                &c.id.to_string(),
                &dn_knowledge::Sources {
                    mode: dn_knowledge::SearchMode::Keyword,
                    citations: vec![],
                },
            )
            .unwrap();
        }
        assert!(st.wipe_local_data().is_empty());
        {
            let db = st.db().unwrap();
            assert_eq!(
                dn_knowledge::Index::new(&db).counts().unwrap(),
                dn_knowledge::Counts::default(),
                "the knowledge index is deleted too"
            );
            assert!(dn_knowledge::sources_for(&db, "m").unwrap().is_none());
        }
        assert!(st.keychain_entries().entries.is_empty());
        assert!(
            store::list_conversations(&st.db().unwrap())
                .unwrap()
                .is_empty()
        );
        assert!(store::get_conversation(&st.db().unwrap(), c.id).is_err());
        assert_eq!(
            dn_artifacts::ArtifactStore::new(&st.db().unwrap())
                .counts()
                .unwrap(),
            (0, 0),
            "artifacts are deleted too"
        );
        assert_eq!(st.settings().unwrap(), Settings::default());
        assert!(!keys.has("openai").unwrap());
        assert!(!keys.has(HF_TOKEN_PROVIDER_ID).unwrap());
        assert!(
            keys.store
                .get(&dn_secrets::SecretId::mcp("mcp.gh.oauth"))
                .unwrap()
                .is_none()
        );
    }

    fn seed_activity(c: &Connection, conversation: Id, at_ms: i64) {
        let e = dn_tools::activity::NewEntry {
            capability_id: "mcp.notes.save".into(),
            title: "Save note".into(),
            server_id: "notes".into(),
            risk: Some(dn_core::capability::RiskTier::LowWrite),
            who: dn_tools::activity::Who::Chat {
                id: Some(conversation.to_string()),
            },
            approval: Some(dn_tools::activity::Approval::ThisCall),
            outcome: dn_tools::activity::Outcome::Done,
            reason: None,
            arguments: serde_json::json!({"text": "hello"}),
            origins: Default::default(),
            via_device: None,
            ledger_key: None,
            output: None,
        };
        dn_tools::activity::record(c, &e, at_ms, None).unwrap();
    }

    fn activity_count(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM tool_activity", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_purged_chat_takes_its_activity_rows_while_the_app_runs() {
        let dir = std::env::temp_dir().join(format!("dn-app-activity-purge-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let (gone, kept) = {
                let c = st.db().unwrap();
                (
                    store::create_conversation(&c, "gone").unwrap().id,
                    store::create_conversation(&c, "kept").unwrap().id,
                )
            };
            let exec = st.executor.clone().unwrap();
            exec.with_activity_connection(|c| {
                seed_activity(c, gone, dn_store::now_ms());
                seed_activity(c, kept, dn_store::now_ms());
            });
            {
                let c = st.db().unwrap();
                store::delete_conversation(&c, gone).unwrap();
                store::purge_deleted(&c, i64::MAX).unwrap();
            }
            assert!(st.forget_purged_chat(gone).is_empty());
            exec.with_activity_connection(|c| assert_eq!(activity_count(c), 1));
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn start_up_removes_activity_of_incognito_chats_and_of_chats_purged_earlier() {
        let dir = std::env::temp_dir().join(format!("dn-app-activity-start-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let (secret, purged, kept) = {
            let c = dn_store::open(&path, &migration_sets()).unwrap();
            let secret = store::create_conversation_with(&c, "Secret", None, true)
                .unwrap()
                .id;
            let purged = store::create_conversation(&c, "purged").unwrap().id;
            let kept = store::create_conversation(&c, "kept").unwrap().id;
            store::delete_conversation(&c, purged).unwrap();
            store::purge_deleted(&c, i64::MAX).unwrap();
            for id in [secret, purged, kept] {
                seed_activity(&c, id, dn_store::now_ms());
            }
            assert_eq!(activity_count(&c), 3);
            (secret, purged, kept)
        };
        let _ = (secret, purged);
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&path).unwrap();
            let c = st.db().unwrap();
            let left: Vec<String> = c
                .prepare("SELECT who_id FROM tool_activity")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            assert_eq!(left, [kept.to_string()]);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_hourly_sweep_ages_activity_out_with_no_new_call() {
        let dir = std::env::temp_dir().join(format!("dn-app-activity-sweep-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let exec = st.executor.clone().unwrap();
            let old = dn_store::now_ms() - 91 * 24 * 60 * 60 * 1000;
            exec.with_activity_connection(|c| {
                // The newer row first: recording a row also sweeps.
                seed_activity(c, Id::new(), dn_store::now_ms());
                seed_activity(c, Id::new(), old);
                assert_eq!(activity_count(c), 2);
            });
            st.sweep_expired().unwrap();
            exec.with_activity_connection(|c| assert_eq!(activity_count(c), 1));
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    fn new_activity_entry(conversation: Id) -> dn_tools::activity::NewEntry {
        dn_tools::activity::NewEntry {
            capability_id: "mcp.notes.save".into(),
            title: "Save note".into(),
            server_id: "notes".into(),
            risk: Some(dn_core::capability::RiskTier::LowWrite),
            who: dn_tools::activity::Who::Chat {
                id: Some(conversation.to_string()),
            },
            approval: Some(dn_tools::activity::Approval::ThisCall),
            outcome: dn_tools::activity::Outcome::Done,
            reason: None,
            arguments: serde_json::json!({"text": "hello"}),
            origins: Default::default(),
            via_device: None,
            ledger_key: None,
            output: None,
        }
    }

    /// Told by the activity writer's busy handler that it failed to get the lock.
    static WRITER_BUSY: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> =
        std::sync::Mutex::new(None);

    fn tell_busy(_: i32) -> bool {
        if let Some(tx) = WRITER_BUSY.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
        false
    }

    /// Each main transaction (read, then write, as the chat and memory code do) is open
    /// while one activity write waits behind it: the test moves on only once the writer has
    /// failed to get in, so every round overlaps and none depends on who is faster.
    #[test]
    fn activity_written_beside_main_transactions_is_written_or_counted_and_fails_none() {
        const CALLS: usize = 40;
        let dir = std::env::temp_dir().join(format!("dn-app-activity-race-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let exec = st.executor.clone().unwrap();
            st.db()
                .unwrap()
                .execute_batch("CREATE TABLE race_probe (n INTEGER)")
                .unwrap();
            let (tx_busy, busy) = std::sync::mpsc::channel();
            *WRITER_BUSY.lock().unwrap() = Some(tx_busy);
            exec.set_activity_busy_handler_for_test(tell_busy);
            // The row's retry budget (5 s from when it is queued) is not what this test
            // measures: a loaded runner can starve the writer thread past it, and the row is
            // then counted unrecorded, as it should be (#1410).
            exec.set_activity_budget_for_test(std::time::Duration::from_secs(600));
            for i in 0..CALLS {
                let mut c = st.db().unwrap();
                let tx = c.transaction().unwrap();
                let _: i64 = tx
                    .query_row("SELECT COUNT(*) FROM race_probe", [], |r| r.get(0))
                    .unwrap();
                exec.write_activity_for_test(new_activity_entry(Id::new()));
                // The writer has tried the held lock and been refused.
                busy.recv_timeout(std::time::Duration::from_secs(30))
                    .expect("the writer never met the main transaction");
                tx.execute("INSERT INTO race_probe (n) VALUES (?1)", [i as i64])
                    .unwrap();
                tx.commit().unwrap();
                drop(c);
                // The write lands after the transaction (its retry); one at a time.
                assert!(exec.flush_activity(std::time::Duration::from_secs(10)));
            }
            *WRITER_BUSY.lock().unwrap() = None;
            let written = exec.with_activity_connection(activity_count);
            // The lock was let go within each row's budget: all written, none counted.
            // Written or counted, never lost; then, with the long budget, all written.
            let unrecorded = exec.activity_unrecorded() as i64;
            assert_eq!(
                written + unrecorded,
                CALLS as i64,
                "written {written}, unrecorded {unrecorded}"
            );
            assert_eq!(written, CALLS as i64);
            assert_eq!(unrecorded, 0);
            let probes: i64 = st
                .db()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM race_probe", [], |r| r.get(0))
                .unwrap();
            assert_eq!(probes, CALLS as i64, "no main transaction failed");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The script of [`count_busy`]: after `at` failed attempts on the activity connection,
    /// tell the main thread (which holds the write lock) to let go, and wait until it has.
    struct Burst {
        at: u32,
        /// Failed attempts in all, and whether the main transaction's end was seen in time:
        /// what the test says when it fails.
        calls: u32,
        ended_in_time: Option<bool>,
        release: std::sync::mpsc::Sender<()>,
        released: std::sync::mpsc::Receiver<()>,
    }

    static BURST: std::sync::Mutex<Option<Burst>> = std::sync::Mutex::new(None);

    fn count_busy(_: i32) -> bool {
        let mut b = BURST.lock().unwrap();
        let b = b.as_mut().expect("a script");
        b.calls += 1;
        if b.calls == b.at {
            b.release.send(()).unwrap();
            // Bounded: a regression that never gets here fails the test, it doesn't hang CI.
            let ok = b
                .released
                .recv_timeout(std::time::Duration::from_secs(10))
                .is_ok();
            b.ended_in_time = Some(ok);
            assert!(ok, "the main transaction ended");
        }
        false
    }

    #[test]
    fn a_burst_of_activity_writes_queued_behind_a_main_transaction_is_written_or_counted_and_fails_none()
     {
        const CALLS: usize = 40;
        const AFTER: usize = 100;
        let dir = std::env::temp_dir().join(format!("dn-app-activity-burst-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let exec = st.executor.clone().unwrap();
            st.db()
                .unwrap()
                .execute_batch("CREATE TABLE race_probe (n INTEGER)")
                .unwrap();
            let (release, release_rx) = std::sync::mpsc::channel();
            let (released_tx, released) = std::sync::mpsc::channel();
            *BURST.lock().unwrap() = Some(Burst {
                // More failed attempts than a claim's tries: only the elapsed retry gets in.
                at: 6,
                calls: 0,
                ended_in_time: None,
                release,
                released,
            });
            exec.set_activity_busy_handler_for_test(count_busy);
            // A row's retry time is far longer than the test can take on any runner: how fast
            // the writes get in between the main transactions is not what is checked, only
            // that they all do (the budget's own end is tested in the executor).
            exec.set_activity_budget_for_test(std::time::Duration::from_secs(600));
            // The main connection holds the write lock while the burst is queued.
            let mut c = st.db().unwrap();
            c.execute_batch("BEGIN IMMEDIATE").unwrap();
            for _ in 0..CALLS {
                exec.write_activity_for_test(new_activity_entry(Id::new()));
            }
            // The writer has failed to get in a few times (the handler counts them): now the
            // main transaction ends, and the writes retry beside the main transactions that
            // follow.
            release_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the writer failed on the held lock");
            c.execute_batch("COMMIT").unwrap();
            released_tx.send(()).unwrap();
            let started = std::time::Instant::now();
            for i in 0..AFTER {
                let tx = c.transaction().unwrap();
                tx.execute("INSERT INTO race_probe (n) VALUES (?1)", [i as i64])
                    .unwrap();
                tx.commit().unwrap();
            }
            let main_took = started.elapsed();
            drop(c);
            let flushed = exec.flush_activity(std::time::Duration::from_secs(120));
            let all_took = started.elapsed();
            let written = exec.with_activity_connection(activity_count);
            // The retry gets every one in: none is only counted.
            let report = {
                let b = BURST.lock().unwrap();
                let b = b.as_ref().unwrap();
                format!(
                    "main's {AFTER} transactions took {main_took:?}, the writes were all done {all_took:?} after the release (flushed: {flushed}); {} failed attempts; the end of the main transaction was seen in time: {:?}",
                    b.calls, b.ended_in_time
                )
            };
            assert!(flushed, "{report}");
            assert_eq!(exec.activity_unrecorded(), 0, "{report}");
            assert_eq!(written, CALLS as i64, "{report}");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn delete_all_local_data_removes_the_activity_rows_settings_and_key() {
        let dir = std::env::temp_dir().join(format!("dn-app-activity-wipe-{}", Id::new()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
            let exec = st.executor.clone().unwrap();
            let keys = dn_tools::DnSecrets(Arc::clone(&st.keys.store));
            dn_tools::SecretStore::set(&keys, "activity.fingerprint_key", "k").unwrap();
            dn_tools::SecretStore::set(&keys, "ledger.arguments_key", "k").unwrap();
            exec.with_activity_connection(|c| {
                seed_activity(c, Id::new(), dn_store::now_ms());
                dn_tools::activity::set_keep_full_text(c, true).unwrap();
            });
            assert!(st.wipe_local_data().is_empty());
            exec.with_activity_connection(|c| {
                assert_eq!(activity_count(c), 0);
                assert!(!dn_tools::activity::keep_full_text(c).unwrap());
            });
            assert!(
                dn_tools::SecretStore::get(&keys, "activity.fingerprint_key")
                    .unwrap()
                    .is_none()
            );
            assert!(
                dn_tools::SecretStore::get(&keys, "ledger.arguments_key")
                    .unwrap()
                    .is_none()
            );
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_secret_ids_cover_env_headers_and_oauth() {
        let servers: Vec<dn_tools::McpServerConfig> = serde_json::from_value(serde_json::json!([
            {
                "id": "a",
                "transport": {
                    "type": "stdio",
                    "command": "x",
                    "env": {
                        "API_TOKEN": { "kind": "secret", "secret_id": "mcp.a.token" },
                        "LOG": { "kind": "plain", "value": "debug" }
                    }
                }
            },
            {
                "id": "b",
                "transport": {
                    "type": "streamable_http",
                    "url": "https://example.test/mcp",
                    "headers": { "Authorization": { "kind": "secret", "secret_id": "mcp.b.auth" } },
                    "oauth": { "credential_secret_id": "mcp.b.oauth" }
                }
            }
        ]))
        .unwrap();
        assert_eq!(
            mcp_secret_ids(&servers),
            ["mcp.a.token", "mcp.b.auth", "mcp.b.oauth"]
        );
    }

    fn state_with_executor() -> (Arc<AppState>, Arc<dn_tools::Executor>, Keys) {
        let conn = dn_store::open_in_memory(&migration_sets()).unwrap();
        let keys = Keys::memory();
        let mut st = AppState::new(conn, ModelRegistry::default(), keys.clone());
        // Tests run local (stdio) servers, also in a `--features flatpak` build.
        st.local_servers = true;
        let ledger = dn_store::open_in_memory(&migration_sets()).unwrap();
        let (gate, _approvals) = dn_tools::ApprovalGate::new(1);
        let exec = Arc::new(dn_tools::Executor::new(
            Arc::new(gate),
            Arc::new(Mutex::new(ledger)),
        ));
        st.executor = Some(Arc::clone(&exec));
        (Arc::new(st), exec, keys)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_removes_mcp_servers_before_wiping_keys() {
        let (st, exec, _keys) = state_with_executor();
        // Unreachable server: add_server fails to connect but registers the client.
        let cfg = dn_tools::McpServerConfig::http("gh", "http://127.0.0.1:9/mcp");
        let client = dn_tools::McpClient::new(cfg, st.mcp_secret_store()).unwrap();
        let _ = exec.add_server(client).await;
        assert!(exec.client("gh").is_some());
        st.set_mcp_status(McpServerStatus {
            server_id: "gh".into(),
            name: "gh".into(),
            state: "failed",
            message: None,
            tools: 0,
            review: 0,
            revision: 0,
        });

        assert!(st.delete_all_local_data().await.is_empty());
        assert!(exec.client("gh").is_none(), "server removed and stopped");
        assert!(lock(&st.mcp_status).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_waits_for_running_replies() {
        let (st, _exec, _keys) = state_with_executor();
        let c = st.create_conversation().unwrap();
        let r = st.reserve(c.id).unwrap();
        let (token, cancel) = r.into_parts();
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st2, ended2) = (Arc::clone(&st), Arc::clone(&ended));
        tokio::spawn(async move {
            // A reply that takes a moment to notice the cancel and store its text.
            while !cancel.is_cancelled() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
            ended2.store(true, Ordering::SeqCst);
            st2.release(c.id, token);
        });
        assert!(st.delete_all_local_data().await.is_empty());
        assert!(
            ended.load(Ordering::SeqCst),
            "wiped only after the reply ended"
        );
    }

    #[test]
    fn removed_and_orphaned_mcp_secrets_are_deleted() {
        let (st, _exec, keys) = state_with_executor();
        let store = st.mcp_secret_store();
        let server = |id: &str| -> dn_tools::McpServerConfig {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "transport": {
                    "type": "streamable_http",
                    "url": "https://example.test/mcp",
                    "oauth": { "credential_secret_id": format!("mcp.{id}.oauth") }
                }
            }))
            .unwrap()
        };
        st.set_mcp_servers(vec![server("a"), server("b")]).unwrap();
        // dn-tools writes sign-ins through the tracked store.
        store.set("mcp.a.oauth", "{}").unwrap();
        store.set("mcp.b.oauth", "{}").unwrap();
        // An id no saved server names any more (e.g. from an older build's server list).
        store.set("mcp.old.token", "x").unwrap();
        let has = |id: &str| {
            keys.store
                .get(&dn_secrets::SecretId::mcp(id))
                .unwrap()
                .is_some()
        };

        // Removing server b deletes its sign-in only.
        st.set_mcp_servers(vec![server("a")]).unwrap();
        assert!(has("mcp.a.oauth"));
        assert!(!has("mcp.b.oauth"));

        assert_eq!(
            st.keychain_entries().entries,
            ["2 tool-server secrets or sign-ins"]
        );
        assert!(st.wipe_local_data().is_empty());
        assert!(!has("mcp.a.oauth"));
        assert!(
            !has("mcp.old.token"),
            "orphaned secret found via the registry"
        );
    }

    #[test]
    fn an_unreadable_settings_row_is_reported() {
        let (st, _exec, _keys) = state_with_executor();
        st.db()
            .unwrap()
            .execute(
                "INSERT INTO app_settings (key, value, updated_at) VALUES ('settings', 'not json', 0)",
                [],
            )
            .unwrap();
        let failed = st.wipe_local_data();
        assert!(
            failed.iter().any(|f| f.contains("settings unreadable")),
            "{failed:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn after_a_wipe_old_mcp_connects_and_token_writes_are_refused() {
        let (st, exec, keys) = state_with_executor();
        let epoch = st.mcp_epoch.load(Ordering::SeqCst);
        let store = st.mcp_secret_store();
        assert!(st.delete_all_local_data().await.is_empty());

        // A token refresh from a server that was still shutting down.
        assert!(store.set("mcp.gh.oauth", "{}").is_err());
        assert!(
            keys.store
                .get(&dn_secrets::SecretId::mcp("mcp.gh.oauth"))
                .unwrap()
                .is_none()
        );
        // A store made after the wipe works again.
        st.mcp_secret_store().set("mcp.new.token", "x").unwrap();

        // A connect that started before the wipe doesn't add its server.
        let cfg = dn_tools::McpServerConfig::http("gh", "http://127.0.0.1:9/mcp");
        let client = dn_tools::McpClient::new(cfg, st.mcp_secret_store()).unwrap();
        assert!(
            st.add_mcp_server_if_current(&exec, client, epoch)
                .await
                .is_none()
        );
        assert!(exec.client("gh").is_none());
        // With the current epoch it is added (connect fails, the server is registered).
        let cfg = dn_tools::McpServerConfig::http("gh", "http://127.0.0.1:9/mcp");
        let client = dn_tools::McpClient::new(cfg, st.mcp_secret_store()).unwrap();
        let now = st.mcp_epoch.load(Ordering::SeqCst);
        assert!(
            st.add_mcp_server_if_current(&exec, client, now)
                .await
                .is_some()
        );
        assert!(exec.client("gh").is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_reply_that_does_not_stop_is_reported() {
        let (st, _exec, _keys) = state_with_executor();
        let c = st.create_conversation().unwrap();
        // Reserved and never released: the reply ignores the cancel.
        let (_token, _cancel) = st.reserve(c.id).unwrap().into_parts();
        let failed = st.delete_all_local_data().await;
        assert!(
            failed.iter().any(|f| f.contains("still being written")),
            "{failed:?}"
        );
    }
}
