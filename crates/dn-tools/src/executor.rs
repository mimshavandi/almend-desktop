//! Tool executor: registry of MCP servers + capabilities, preflight, approval, ledger, retry.
//!
//! This is dn-tools' own API. The `dn_agent::ToolExecutor` adapter is a thin shim over
//! [`Executor::tool_specs`] and [`Executor::execute_with_cancel`].

use crate::activity;
use crate::approval::{
    ApprovalGate, ApprovalPrompt, GateOutcome, PausedChoice, ReadKind, ReadSource, SecretIn,
};
use crate::capability::{CapabilityOverride, McpCapability, preflight, with_hash_suffix};
use crate::client::{McpCallOutput, McpClient};
use crate::error::{ToolError, ToolErrorKind};
use crate::in_process::{
    InProcessTool, PluginTool, is_plugin_server, plugin_server_id, valid_plugin_id, valid_tool_name,
};
use crate::ledger::{self, Claim};
use crate::token::{ApprovalToken, Binding, Refused, TokenBook};
use dn_core::CoreError;
use dn_core::Id;
use dn_core::capability::{
    ApprovalPolicy, ApprovalRequester, CapabilitySource, CapabilitySpec, Preflight, RiskTier,
};
use dn_core::chat::{ToolCall, ToolSpec};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Per-call context from the agent loop, or built by the host for an add-on's own call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallContext {
    /// The chat this run belongs to. `None` = a one-off run with no persistent chat.
    pub conversation_id: Option<String>,
    /// Fresh id per agent run (UUIDv7). Model tool-call ids repeat across runs (`call_0`, ""),
    /// so ledger keys use `(run_id, call.id)`.
    pub run_id: Id,
    /// Who is calling: a chat's model, or an add-on (ADR-0013 §4).
    pub origin: CallOrigin,
    /// Allowlists of capability-id patterns the call must match, one per narrowing layer
    /// (a chat skill's `allowed-tools`, inherited by an add-on handler). Empty = no
    /// narrowing. Layers are only added, never removed.
    pub allowed_tools: Vec<Vec<String>>,
    /// A one-time approval for this exact call (ADR-0013 §9.4), from a held call a person
    /// answered ([`Executor::approval_for_held`]). Only tools that always need a fresh
    /// approval use it; it replaces the approval card for that one call.
    pub approval: Option<ApprovalToken>,
    /// What the calling run has read from connected services (ADR-0022 Amendment A): an
    /// add-on tool called from it starts with that, so it can't drop the tag.
    pub origins: dn_core::origin::Origins,
    /// For a held call a device answered: that device's name when it answered (#940).
    pub via_device: Option<String>,
    /// The chat is incognito: the call's result is never put in the activity list.
    pub incognito: bool,
}

/// Who a call comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CallOrigin {
    /// The model in a chat (or one-off) run.
    #[default]
    Chat,
    /// An add-on calling a tool through the host. Only the host builds this.
    Plugin(PluginCall),
}

/// An add-on's call, as the host built it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCall {
    /// The add-on's id.
    pub plugin_id: String,
    /// Its name, for the approval prompt.
    pub name: String,
    /// The highest tier it may call: the tier of the handler making the call.
    pub max_tier: RiskTier,
    /// Set when the call comes from a background job.
    pub job: Option<JobCall>,
}

/// The background job an add-on's call comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobCall {
    /// The job's id.
    pub id: String,
    /// Its name, for prompts and the held-approvals queue.
    pub name: String,
    /// Capability ids the user set to run without asking for this add-on. Only these run
    /// at once from a job; the `read`-tier default doesn't count (ADR-0013 §2).
    pub auto_tools: Vec<String>,
}

/// Keychain id of the activity list's fingerprint key.
const ACTIVITY_KEY_ID: &str = "activity.fingerprint_key";
/// The keychain entry of the key that hashes a write's arguments for the ledger (#968). Not
/// the activity key: "Delete activity" replaces that one, and the ledger's hashes must keep
/// matching until the ledger itself is deleted.
const LEDGER_KEY_ID: &str = "ledger.arguments_key";

/// What a call learned about itself on the way, for the activity list.
#[derive(Default)]
struct Trace {
    cap: Option<TraceCap>,
    approval: Option<activity::Approval>,
    /// The call's ledger row, once it has one: how its activity row finds the person's answer
    /// when the outcome turns out unknown.
    ledger_key: Option<String>,
}

struct TraceCap {
    id: String,
    title: String,
    server_id: String,
    risk: RiskTier,
}

/// How a failed call shows in the activity list: refused (nothing ran) or failed, and a fixed
/// line. Never the server's words: they can quote content or a secret.
fn activity_reason(kind: ToolErrorKind) -> (activity::Outcome, &'static str) {
    use activity::Outcome::{Failed, Refused};
    match kind {
        ToolErrorKind::Denied => (Refused, "Not approved"),
        ToolErrorKind::Blocked => (Refused, "The tool is turned off"),
        ToolErrorKind::PermissionChanged => (Refused, "Its permission changed while it waited"),
        ToolErrorKind::Held => (Refused, "Held for your answer"),
        ToolErrorKind::Changing => (Refused, "The server changed its tools"),
        ToolErrorKind::Unavailable => (Refused, "Tools were turned off after an internal error"),
        ToolErrorKind::NeedsSandboxChoice | ToolErrorKind::NeedsSandboxPermission => {
            (Refused, "The sandbox isn't set up")
        }
        ToolErrorKind::OutcomeUnknown => (Refused, "An earlier call may not have finished"),
        ToolErrorKind::InFlight => (Refused, "The same call is already running"),
        ToolErrorKind::InvalidInput => (Failed, "The call had missing or wrong input"),
        ToolErrorKind::AuthRequired => (Failed, "The account needs to sign in again"),
        ToolErrorKind::Timeout => (Failed, "The service took too long"),
        ToolErrorKind::Connection => (Failed, "The service didn't answer"),
        ToolErrorKind::Cancelled => (Failed, "Stopped"),
        ToolErrorKind::NotFound => (Failed, "The tool isn't available"),
        ToolErrorKind::Config => (Failed, "The tool isn't set up correctly"),
        ToolErrorKind::Ledger => (Failed, "The result couldn't be recorded"),
        ToolErrorKind::ToolFailed => (Failed, "The tool reported an error"),
    }
}

impl CallContext {
    pub fn new(conversation_id: Option<String>, run_id: Id) -> Self {
        Self {
            conversation_id,
            run_id,
            origin: CallOrigin::Chat,
            allowed_tools: Vec::new(),
            approval: None,
            origins: Default::default(),
            via_device: None,
            incognito: false,
        }
    }

    /// The context for an add-on's own tool call: no chat, its own run, and the
    /// allowlists it inherited from the run that called it.
    pub fn for_plugin(run_id: Id, call: PluginCall, inherited: Vec<Vec<String>>) -> Self {
        Self {
            conversation_id: None,
            run_id,
            origin: CallOrigin::Plugin(call),
            allowed_tools: inherited,
            approval: None,
            origins: Default::default(),
            via_device: None,
            incognito: false,
        }
    }

    /// The device that answered the held call this runs, by its name then.
    pub fn with_via_device(mut self, name: String) -> Self {
        self.via_device = Some(name);
        self
    }

    /// The calling run's origins (ADR-0022 Amendment A).
    pub fn with_origins(mut self, origins: dn_core::origin::Origins) -> Self {
        self.origins = origins;
        self
    }

    /// Runs the call with a one-time approval from [`Executor::approval_for_held`].
    pub fn with_approval(mut self, token: ApprovalToken) -> Self {
        self.approval = Some(token);
        self
    }

    /// Adds a narrowing layer.
    pub fn with_allowed_tools(mut self, patterns: Vec<String>) -> Self {
        self.allowed_tools.push(patterns);
        self
    }

    /// Scope for "allow for this chat" grants and field-based idempotency keys: the
    /// conversation, or the run when there is none (so grants never leak across chats). An
    /// add-on's call has its own scope, `plugin:<id>:<run>`, which never equals a chat's.
    pub fn scope(&self) -> String {
        match (&self.origin, &self.conversation_id) {
            (CallOrigin::Plugin(p), _) => format!("plugin:{}:{}", p.plugin_id, self.run_id),
            (CallOrigin::Chat, Some(c)) => format!("conv:{c}"),
            (CallOrigin::Chat, None) => format!("run:{}", self.run_id),
        }
    }

    /// Who the approval prompt names.
    pub fn requester(&self) -> ApprovalRequester {
        match &self.origin {
            CallOrigin::Chat => ApprovalRequester::Model,
            CallOrigin::Plugin(p) => ApprovalRequester::Plugin {
                plugin_id: p.plugin_id.clone(),
                name: p.name.clone(),
                job: p.job.as_ref().map(|j| j.name.clone()),
            },
        }
    }

    /// Whether every narrowing layer allows `capability_id`.
    pub fn narrowing_allows(&self, capability_id: &str) -> bool {
        self.allowed_tools.iter().all(|l| {
            l.iter().any(|p| match p.strip_suffix('*') {
                Some(prefix) => capability_id.starts_with(prefix),
                None => p == capability_id,
            })
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolOutcome {
    pub capability_id: String,
    pub output: McpCallOutput,
    /// True when the output came from the ledger (a succeeded run with the same key).
    pub replayed: bool,
    pub attempts: u32,
}

/// Retry policy for retry-safe capabilities (reads and idempotent writes).
#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub backoff: std::time::Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            backoff: std::time::Duration::from_millis(200),
        }
    }
}

pub struct Executor {
    clients: RwLock<HashMap<String, Arc<McpClient>>>,
    /// Reads that are kept in memory (the chat stays marked) but whose save to the ledger
    /// failed; saved again on the next read and at the start of the next turn.
    unsaved_reads: Mutex<Vec<(String, ReadSource)>>,
    /// What each chat read, as hashes of runs of words (#514).
    read_text: crate::outbound::ReadText,
    /// How long one call of an add-on's in-process tool may run before it is stopped.
    in_process_timeout: Mutex<std::time::Duration>,
    capabilities: RwLock<HashMap<String, McpCapability>>,
    /// LLM-safe name → capability id.
    llm_names: RwLock<HashMap<String, String>>,
    overrides: RwLock<HashMap<String, CapabilityOverride>>,
    /// Add-on tools by add-on id, as registered; capabilities are rebuilt from these with
    /// the user's overrides.
    plugins: RwLock<HashMap<String, Vec<PluginTool>>>,
    gate: Arc<ApprovalGate>,
    /// One-time approvals for tools that always need a fresh approval (ADR-0013 §9.4).
    tokens: TokenBook,
    ledger: Arc<Mutex<rusqlite::Connection>>,
    /// Where the activity list's fingerprint key lives (the OS keychain in the app).
    activity_keys: Mutex<Option<Arc<dyn crate::secrets::SecretStore>>>,
    /// Held while the fingerprint key is read, made or removed: one key at a time.
    activity_key_lock: Mutex<()>,
    /// Calls whose activity row couldn't be written, since the list was last deleted.
    activity_unrecorded: Arc<std::sync::atomic::AtomicU64>,
    /// Writes the activity rows, off the call path, on a connection of its own.
    activity: Arc<crate::activity_writer::Shared>,
    /// Whether rows from before arguments were hashed have been protected ([`Self::protect_ledger`]).
    ledger_protected: AtomicBool,
    /// The ledger's arguments key, once read from the keychain.
    ledger_key_cache: Mutex<Option<zeroize::Zeroizing<String>>>,
    /// The activity fingerprint key once read or made; dropped when the key is deleted.
    activity_key_cache: Mutex<Option<zeroize::Zeroizing<String>>>,
    retry: RetryPolicy,
    diagnostics: Arc<Mutex<std::collections::VecDeque<ToolDiagnostic>>>,
    /// Set for good when a lock is found poisoned (#145): the maps behind it, and with them
    /// the user's per-tool choices, can't be trusted, so every tool is refused until
    /// restart. Never read as "no overrides" or "no tools" and carry on.
    unavailable: AtomicBool,
    /// Per server, how many times it sent `tools/list_changed`, and whether the latest
    /// change isn't reviewed yet (#178). A stale server's tools are left out of the model's
    /// list and refused until the app calls [`Executor::settled`] for that change. Simple
    /// values only, so a poisoned lock keeps valid data and is read, never treated as empty.
    changes: Arc<Mutex<HashMap<String, ToolListState>>>,
    /// Source of generations, shared by all servers and only ever increasing, so a
    /// server's generation never comes back to an earlier value (not after removal either).
    generations: Arc<std::sync::atomic::AtomicU64>,
    /// Server ids, sent when a server's tool list changes.
    tool_changes: tokio::sync::broadcast::Sender<String>,
    /// Servers whose results carry an origin (ADR-0022): server id → its origin. Set by the
    /// app from the data rules of their Connect entries.
    tagged: RwLock<HashMap<String, dn_core::origin::OriginId>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ToolListState {
    /// Bumped on every `tools/list_changed`.
    generation: u64,
    stale: bool,
}

/// How many unread change notices the app may fall behind by before it re-reads every
/// server (a lagged receiver means "something changed").
const TOOL_CHANGES_BUFFER: usize = 64;

/// Developer detail of a failed call, kept locally (not sent to the model).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolDiagnostic {
    pub capability_id: String,
    pub kind: String,
    /// Capped at [`DIAGNOSTIC_CHARS`]; stdio stderr is already scrubbed of resolved secrets.
    pub developer_message: String,
}

const DIAGNOSTICS_KEPT: usize = 100;
pub const DIAGNOSTIC_CHARS: usize = 2000;

impl std::fmt::Debug for Executor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Executor").finish_non_exhaustive()
    }
}

/// Marks a claimed ledger row `unknown` if the execute future is dropped (or panics) between
/// claim and record, so the key doesn't stay `running` (→ in flight) until restart.
struct ClaimGuard {
    ledger: Arc<Mutex<rusqlite::Connection>>,
    key: String,
    armed: bool,
}

impl ClaimGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ClaimGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (ledger, key) = (self.ledger.clone(), self.key.clone());
        let write = move || {
            let conn = match ledger.lock() {
                Ok(c) => c,
                Err(poisoned) => poisoned.into_inner(),
            };
            let _ = ledger::mark_unknown(&conn, &key, "dropped before the result was recorded");
        };
        // On a runtime, the write goes to the blocking pool (it can wait on SQLite); with
        // none, it runs here.
        match tokio::runtime::Handle::try_current() {
            Ok(h) => {
                h.spawn_blocking(write);
            }
            Err(_) => write(),
        }
    }
}

/// What is written to a claimed row when the call is over.
enum ResultWrite {
    Succeeded(serde_json::Value, dn_core::origin::Origins),
    Failed(String),
    Unknown(String),
    /// The output couldn't be turned into JSON: the row is marked unknown.
    Unrecordable(String),
}

/// What runs a capability's calls.
enum Target {
    Mcp(Arc<McpClient>),
    InProcess(Arc<dyn InProcessTool>),
}

/// The `server_id` of the app's own tools in the activity list.
pub const BUILTIN_SERVER: &str = "built-in";

/// A call of one of the app's own tools, to list ([`Executor::record_builtin_activity`]).
pub struct BuiltinCall {
    pub conversation_id: Option<String>,
    /// The tool's name, as the model calls it.
    pub tool: String,
    /// What the list shows.
    pub title: String,
    pub sensitive: bool,
    pub arguments: serde_json::Value,
    pub failed: bool,
    pub origins: dn_core::origin::Origins,
    pub epoch: u64,
}

/// How many times a retryable ledger write is tried when SQLite says busy.
const LEDGER_BUSY_TRIES: u32 = 4;

/// The write of one activity row, for the retry: a service with a data rule tags the row
/// like the ledger's.
fn activity_write(
    entry: activity::NewEntry,
    tag: Option<dn_core::origin::OriginId>,
    key: Option<String>,
) -> crate::activity_writer::Write {
    // Once, not on each try.
    let redacted = crate::redact::redact(entry.arguments.clone());
    // The same removal of anything shaped like a key or token, for a result.
    let mut entry = entry;
    entry.output = entry.output.take().and_then(crate::redact::redact);
    Box::new(move |c, keep| {
        let mut entry = entry.clone();
        if let Some(o) = &tag {
            let stamp = dn_store::retention::stamp(c, o)
                .map_err(|e| ledger::LedgerError::Origin(e.to_string()))?;
            entry.origins = entry
                .origins
                .union(&dn_core::origin::Origins::one(o.clone(), stamp));
        }
        activity::record_if(
            c,
            &entry,
            redacted.as_ref(),
            dn_store::now_ms(),
            key.as_deref(),
            keep,
        )
        .map_err(|e| match e {
            activity::ActivityError::Sql(e) => ledger::LedgerError::Sqlite(e),
            other => ledger::LedgerError::Corrupt(other.to_string()),
        })
    })
}

fn run_ledger<T>(
    ledger: &Mutex<rusqlite::Connection>,
    cap_id: &str,
    f: impl FnOnce(&rusqlite::Connection) -> Result<T, ledger::LedgerError>,
) -> Result<T, ToolError> {
    let conn = ledger
        .lock()
        .map_err(|_| ToolError::new(cap_id, ToolErrorKind::Ledger, "ledger lock poisoned"))?;
    f(&conn).map_err(|e| ledger_tool_error(cap_id, e))
}

/// For a write that is safe to try again (it changes nothing when it fails): a busy failure
/// is retried a few times with a growing pause, and the lock is let go between tries.
/// SQLite's own busy wait only polls, so a connection that writes back to back can starve
/// this one past it; the pause gives it a gap. Any other failure, or one that stays busy, is
/// returned as it is.
fn run_ledger_retry<T>(
    ledger: &Mutex<rusqlite::Connection>,
    cap_id: &str,
    mut f: impl FnMut(&rusqlite::Connection) -> Result<T, ledger::LedgerError>,
) -> Result<T, ToolError> {
    let mut pause = std::time::Duration::from_millis(25);
    for tries in 1.. {
        let r = {
            let conn = ledger.lock().map_err(|_| {
                ToolError::new(cap_id, ToolErrorKind::Ledger, "ledger lock poisoned")
            })?;
            f(&conn)
        };
        match r {
            Err(e) if ledger_is_busy(&e) && tries < LEDGER_BUSY_TRIES => {
                std::thread::sleep(pause);
                pause *= 4;
            }
            Err(e) => return Err(ledger_tool_error(cap_id, e)),
            Ok(v) => return Ok(v),
        }
    }
    unreachable!("the loop returns")
}

pub(crate) fn push_diagnostic(
    diagnostics: &Mutex<std::collections::VecDeque<ToolDiagnostic>>,
    e: &ToolError,
) {
    if let Ok(mut d) = diagnostics.lock() {
        if d.len() == DIAGNOSTICS_KEPT {
            d.pop_front();
        }
        d.push_back(ToolDiagnostic {
            capability_id: e.capability_id.clone(),
            kind: format!("{:?}", e.kind),
            developer_message: e.developer_message.chars().take(DIAGNOSTIC_CHARS).collect(),
        });
    }
}

fn join_ledger<T>(
    cap_id: &str,
    r: Result<Result<T, ToolError>, tokio::task::JoinError>,
) -> Result<T, ToolError> {
    r.map_err(|e| {
        ToolError::new(
            cap_id,
            ToolErrorKind::Ledger,
            format!("ledger task failed: {e}"),
        )
    })?
}

pub(crate) fn ledger_is_busy(e: &ledger::LedgerError) -> bool {
    matches!(
        e,
        ledger::LedgerError::Sqlite(rusqlite::Error::SqliteFailure(f, _))
            if f.code == rusqlite::ErrorCode::DatabaseBusy
    )
}

fn ledger_tool_error(cap_id: &str, e: ledger::LedgerError) -> ToolError {
    let kind = if matches!(e, ledger::LedgerError::ArgumentsMismatch(_)) {
        ToolErrorKind::InvalidInput
    } else {
        ToolErrorKind::Ledger
    };
    ToolError::new(cap_id, kind, e.to_string())
}

/// [`crate::redact::holds_secret`] (token shapes) off the async workers: a large value takes a
/// while to scan. A scan that fails to run counts as a hit.
async fn holds_secret_blocking(v: serde_json::Value) -> bool {
    tokio::task::spawn_blocking(move || crate::redact::holds_secret(&v, false))
        .await
        .unwrap_or(true)
}

/// The same for a call's arguments: a clearly secret key counts too.
async fn arguments_hold_secret(v: serde_json::Value) -> bool {
    tokio::task::spawn_blocking(move || crate::redact::holds_secret_in_arguments(&v))
        .await
        .unwrap_or(true)
}

/// How long one call of an add-on's in-process tool may run (2 minutes, like a server's).
pub const IN_PROCESS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// What makes a call ask, worked out once by the caller: what the chat read from outside, and
/// whether the arguments hold a secret.
struct WhyAsked {
    read: Vec<ReadSource>,
    secret: Option<SecretIn>,
}

impl Executor {
    /// Changes how long an in-process call may run (for tests).
    pub fn set_in_process_timeout(&self, limit: std::time::Duration) {
        *self
            .in_process_timeout
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = limit;
    }

    /// The connection the executor keeps (the ledger's), for the kept full results of
    /// `agent.rs` (#510).
    pub(crate) fn db(&self) -> &Arc<Mutex<rusqlite::Connection>> {
        &self.ledger
    }

    fn target(&self, cap: &McpCapability) -> Result<Target, ToolError> {
        let id = &cap.spec.id;
        if is_plugin_server(&cap.server_id) {
            self.handler(cap)
                .map(Target::InProcess)
                .ok_or_else(|| ToolError::new(id, ToolErrorKind::NotFound, "add-on removed"))
        } else {
            self.client(&cap.server_id)
                .map(Target::Mcp)
                .ok_or_else(|| ToolError::new(id, ToolErrorKind::NotFound, "server removed"))
        }
    }

    fn status_of(&self, cap: &McpCapability) -> crate::client::ConnectionStatus {
        use crate::client::ConnectionStatus;
        match self.target(cap) {
            Ok(Target::Mcp(c)) => c.status(),
            Ok(Target::InProcess(_)) => ConnectionStatus::Connected,
            Err(_) => ConnectionStatus::Disconnected,
        }
    }

    /// The checks a host-built context adds (ADR-0013 §4), before anything else happens:
    /// every narrowing layer must allow the tool, an add-on can't call above its tier, and
    /// a job's call runs only for a tool the user set to run without asking for that add-on
    /// (anything else is held for the user). Returns true for such a job call.
    fn check_origin(
        ctx: &CallContext,
        cap: &McpCapability,
        limit_tier: RiskTier,
    ) -> Result<bool, ToolError> {
        let id = &cap.spec.id;
        if !ctx.narrowing_allows(id) {
            let msg = "This tool isn't available with the skill chosen for this chat.";
            return Err(
                ToolError::new(id, ToolErrorKind::Blocked, "not in the allowlist")
                    .with_model_message(msg),
            );
        }
        let CallOrigin::Plugin(p) = &ctx.origin else {
            return Ok(false);
        };
        if limit_tier > p.max_tier {
            return Err(ToolError::new(
                id,
                ToolErrorKind::Blocked,
                format!(
                    "{} may call tools up to {:?} here; this one is {:?}",
                    p.name, p.max_tier, limit_tier
                ),
            )
            .with_model_message(format!(
                "{} can't use this tool from here: it changes more than the tool that called it \
                 may.",
                p.name
            )));
        }
        match &p.job {
            // A tool that always needs a fresh approval: a job's call is held unless it
            // carries the one-time approval a person gave for it. "Run without asking"
            // for the add-on doesn't count, whatever is stored (ADR-0013 §9.4).
            Some(j) if cap.spec.approval_required => match ctx.approval {
                Some(_) => Ok(false),
                None => Err(ToolError::new(
                    id,
                    ToolErrorKind::Held,
                    format!(
                        "job `{}` of {} needs the user's answer: this tool always needs a \
                         fresh approval",
                        j.id, p.name
                    ),
                )),
            },
            Some(j) if j.auto_tools.iter().any(|t| t == id) => Ok(true),
            Some(j) => Err(ToolError::new(
                id,
                ToolErrorKind::Held,
                format!("job `{}` of {} needs the user's answer", j.id, p.name),
            )),
            None => Ok(false),
        }
    }

    /// `ledger` is a dedicated connection to the app database (WAL mode) with
    /// [`ledger::migrations`] applied. Don't share the chat connection.
    pub fn new(gate: Arc<ApprovalGate>, ledger: Arc<Mutex<rusqlite::Connection>>) -> Self {
        let activity_unrecorded = Arc::<std::sync::atomic::AtomicU64>::default();
        let diagnostics = Arc::<Mutex<std::collections::VecDeque<ToolDiagnostic>>>::default();
        Self {
            clients: RwLock::default(),
            unsaved_reads: Mutex::default(),
            read_text: Default::default(),
            in_process_timeout: Mutex::new(IN_PROCESS_TIMEOUT),
            capabilities: RwLock::default(),
            llm_names: RwLock::default(),
            tagged: RwLock::default(),
            overrides: RwLock::default(),
            plugins: RwLock::default(),
            gate,
            tokens: TokenBook::default(),
            ledger,
            activity_keys: Mutex::new(None),
            activity_key_lock: Mutex::new(()),
            activity_unrecorded: activity_unrecorded.clone(),
            activity: crate::activity_writer::Shared::new(activity_unrecorded, diagnostics.clone()),
            ledger_protected: AtomicBool::new(false),
            ledger_key_cache: Mutex::new(None),
            activity_key_cache: Mutex::new(None),
            retry: RetryPolicy::default(),
            diagnostics,
            unavailable: AtomicBool::new(false),
            changes: Arc::default(),
            generations: Arc::default(),
            tool_changes: tokio::sync::broadcast::channel(TOOL_CHANGES_BUFFER).0,
        }
    }

    /// Server ids, one per `tools/list_changed` (#178). Its tools are already stale (left
    /// out and refused) when the id arrives. The receiver re-lists, re-reviews and then calls
    /// [`Self::settled`]. A `Lagged` error means notices were dropped: re-read every server.
    pub fn tool_changes(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.tool_changes.subscribe()
    }

    fn list_state(&self, server_id: &str) -> ToolListState {
        self.changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(server_id)
            .copied()
            .unwrap_or_default()
    }

    /// Whether `server_id` changed its tools and they aren't reviewed again yet.
    pub fn is_stale(&self, server_id: &str) -> bool {
        self.list_state(server_id).stale
    }

    /// Servers whose tools changed and aren't reviewed again yet.
    pub fn stale_servers(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, st)| st.stale)
            .map(|(id, _)| id.clone())
            .collect();
        v.sort();
        v
    }

    fn generations_snapshot(&self) -> HashMap<String, u64> {
        self.changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(id, st)| (id.clone(), st.generation))
            .collect()
    }

    /// The server's change generation (increasing, shared counter). Read it **before** listing them
    /// again, and pass it to [`Self::settled`].
    pub fn tool_list_generation(&self, server_id: &str) -> u64 {
        self.list_state(server_id).generation
    }

    /// The server's changed tools were listed and reviewed again, as of `generation` (read
    /// before the re-list): offer them again. If the server changed them again since, it
    /// stays stale until that change is reviewed too.
    pub fn settled(&self, server_id: &str, generation: u64) {
        let mut all = self.changes.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(st) = all.get_mut(server_id)
            && st.generation == generation
        {
            st.stale = false;
        }
    }

    /// Refuses a call when the server changed its tools since `seen` (the generation when
    /// the call resolved the tool), or the change isn't reviewed yet.
    fn check_fresh(&self, server_id: &str, id: &str, seen: u64) -> Result<(), ToolError> {
        let now = self.list_state(server_id);
        if now.stale || now.generation != seen {
            Err(ToolError::new(
                id,
                ToolErrorKind::Changing,
                "server sent tools/list_changed; the tool may not be what was resolved or approved",
            ))
        } else {
            Ok(())
        }
    }

    /// Whether tools are refused after an internal error (a poisoned lock).
    pub fn is_unavailable(&self) -> bool {
        self.unavailable.load(Ordering::SeqCst)
    }

    fn unavailable_error(&self, id: &str) -> ToolError {
        ToolError::new(id, ToolErrorKind::Unavailable, "executor lock poisoned")
    }

    /// Latches [`Self::is_unavailable`] and logs once.
    fn mark_unavailable(&self) {
        if !self.unavailable.swap(true, Ordering::SeqCst) {
            eprintln!("dn-tools: a lock was poisoned; every tool is refused until restart");
        }
    }

    /// Fails closed once unavailable.
    fn check_available(&self, id: &str) -> Result<(), ToolError> {
        if self.is_unavailable() {
            Err(self.unavailable_error(id))
        } else {
            Ok(())
        }
    }

    fn rd<'a, T>(&self, lock: &'a RwLock<T>) -> Option<RwLockReadGuard<'a, T>> {
        match lock.read() {
            Ok(g) => Some(g),
            Err(_) => {
                self.mark_unavailable();
                None
            }
        }
    }

    fn wr<'a, T>(&self, lock: &'a RwLock<T>) -> Option<RwLockWriteGuard<'a, T>> {
        match lock.write() {
            Ok(g) => Some(g),
            Err(_) => {
                self.mark_unavailable();
                None
            }
        }
    }

    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    pub fn gate(&self) -> &ApprovalGate {
        &self.gate
    }

    pub fn client(&self, server_id: &str) -> Option<Arc<McpClient>> {
        self.rd(&self.clients)?.get(server_id).cloned()
    }

    fn trusts(&self, server_id: &str) -> bool {
        self.client(server_id)
            .is_some_and(|c| c.config().trusts_annotations())
    }

    /// Set user overrides (risk, approval, idempotency field, disabled), keyed by capability id.
    /// Re-applied to known capabilities now and on every [`Self::refresh`].
    pub fn set_overrides(&self, overrides: HashMap<String, CapabilityOverride>) {
        // On a poisoned lock nothing is rebuilt: capabilities are never re-derived without
        // the user's overrides. The executor refuses every tool instead.
        let Some(mut o) = self.wr(&self.overrides) else {
            return;
        };
        *o = overrides;
        let ov = o.clone();
        drop(o);
        let Some(trust) = self.rd(&self.clients).map(|c| {
            c.iter()
                .map(|(id, c)| (id.clone(), c.config().trusts_annotations()))
                .collect::<HashMap<String, bool>>()
        }) else {
            return;
        };
        // Read the add-on tools first: locks are always taken in the order `plugins`, then
        // `capabilities` (as `add_plugin` does), never the other way round.
        let Some(plugins) = self.rd(&self.plugins).map(|p| p.clone()) else {
            return;
        };
        let mut changed = Vec::new();
        if let Some(mut caps) = self.wr(&self.capabilities) {
            for cap in caps.values_mut() {
                let before = Self::permission_of(cap);
                if is_plugin_server(&cap.server_id) {
                    if let Some(c) = Self::rebuilt_plugin_capability(cap, &plugins, &ov) {
                        *cap = c;
                    }
                } else if let Some(trusted) = trust.get(&cap.server_id) {
                    let tool = crate::client::McpTool {
                        name: cap.tool_name.clone(),
                        title: cap.title.clone(),
                        description: cap.spec.description.clone(),
                        input_schema: cap.spec.input_schema.clone(),
                        output_schema: cap.spec.output_schema.clone(),
                        hints: cap.hints,
                    };
                    *cap = McpCapability::from_tool(
                        &cap.server_id,
                        &tool,
                        ov.get(&cap.spec.id),
                        *trusted,
                    );
                }
                if before != Self::permission_of(cap) {
                    changed.push(cap.spec.id.clone());
                }
            }
        }
        // A chat grant was given for the permission the person saw. When that changes (even
        // to change back later), it is gone and the tool asks again.
        for id in &changed {
            self.gate.forget_capability(id);
            self.blank_activity_if_sensitive(id);
        }
        self.reindex_names();
    }

    /// What a chat grant depends on: the tool's risk, its approval policy, whether it always
    /// needs a fresh approval, and whether it is turned off.
    fn permission_of(cap: &McpCapability) -> (RiskTier, ApprovalPolicy, bool, bool) {
        (
            cap.spec.risk,
            cap.approval,
            cap.spec.approval_required,
            cap.disabled,
        )
    }

    /// The capability for add-on tool `t`, with the user's override `ov`. The tier is the
    /// declared one or the user's choice, never below the add-on's floor.
    fn plugin_capability(
        plugin_id: &str,
        t: &PluginTool,
        ov: Option<&CapabilityOverride>,
    ) -> McpCapability {
        // The add-on's mark can't be removed; the user can only add one.
        let approval_required = t.approval_required || ov.is_some_and(|o| o.approval_required);
        let risk = crate::capability::floored_risk(
            approval_required,
            ov.and_then(|o| o.risk).unwrap_or(t.risk).max(t.floor),
        );
        let (approval, approval_ignored) =
            crate::capability::effective_approval(approval_required, risk, ov);
        McpCapability {
            spec: CapabilitySpec {
                id: format!("plugin.{plugin_id}.{}", t.name),
                source: CapabilitySource::Plugin {
                    plugin_id: plugin_id.to_owned(),
                },
                description: t.description.clone(),
                input_schema: t.input_schema.clone(),
                output_schema: t.output_schema.clone(),
                risk,
                idempotency_key_field: ov
                    .and_then(|o| o.idempotency_key_field.clone())
                    .or_else(|| t.idempotency_key_field.clone()),
                approval_required,
            },
            server_id: plugin_server_id(plugin_id),
            tool_name: t.name.clone(),
            title: Some(t.title.clone()),
            hints: Default::default(),
            approval,
            approval_ignored,
            disabled: ov.is_some_and(|o| o.disabled),
            llm_name: String::new(),
        }
    }

    fn rebuilt_plugin_capability(
        cap: &McpCapability,
        plugins: &HashMap<String, Vec<PluginTool>>,
        ov: &HashMap<String, CapabilityOverride>,
    ) -> Option<McpCapability> {
        let plugin_id = cap.server_id.strip_prefix("plugin:")?;
        let t = plugins
            .get(plugin_id)?
            .iter()
            .find(|t| t.name == cap.tool_name)?;
        let mut c = Self::plugin_capability(plugin_id, t, ov.get(&cap.spec.id));
        c.llm_name = cap.llm_name.clone();
        Some(c)
    }

    /// The tier an add-on's call to `cap` is checked against (ADR-0013 §9.1): the tool's
    /// tier, and for an add-on tool also the tier it declared, whichever is higher. Its
    /// handler's `Host` follows the declared tier, so a user who lowers the tool's tier
    /// doesn't let a lower-tier handler reach that access through it.
    pub(crate) fn limit_tier(&self, cap: &McpCapability) -> RiskTier {
        let declared = cap
            .server_id
            .strip_prefix("plugin:")
            .and_then(|plugin_id| {
                self.rd(&self.plugins)?
                    .get(plugin_id)?
                    .iter()
                    .find(|t| t.name == cap.tool_name)
                    .map(|t| t.risk)
            })
            .unwrap_or(RiskTier::Read);
        cap.spec.risk.max(declared)
    }

    /// The tier an add-on's call to the tool `name` is checked against: see
    /// [`Self::limit_tier`]. The host checks it before it holds a job's call, so a job can't
    /// queue a call above its own tier. `None` for an unknown tool.
    pub fn call_tier(&self, name: &str) -> Option<RiskTier> {
        self.resolve(name).map(|c| self.limit_tier(&c))
    }

    fn handler(&self, cap: &McpCapability) -> Option<Arc<dyn InProcessTool>> {
        let plugin_id = cap.server_id.strip_prefix("plugin:")?;
        self.rd(&self.plugins)?
            .get(plugin_id)?
            .iter()
            .find(|t| t.name == cap.tool_name)
            .map(|t| Arc::clone(&t.handler))
    }

    /// Registers an add-on's tools (ADR-0013 §2). They run through the same path as MCP
    /// tools, with ids `plugin.<plugin_id>.<name>`. Refuses a bad id or name, a repeated
    /// name, an add-on already registered, and a tool declared below its floor.
    pub fn add_plugin(
        &self,
        plugin_id: &str,
        tools: Vec<PluginTool>,
    ) -> Result<Vec<McpCapability>, CoreError> {
        let what = format!("plugin.{plugin_id}");
        self.check_available(&what)?;
        let invalid = |m: String| CoreError::from(ToolError::new(&what, ToolErrorKind::Config, m));
        if !valid_plugin_id(plugin_id) {
            return Err(invalid(format!("`{plugin_id}` isn't an add-on id")));
        }
        for (i, t) in tools.iter().enumerate() {
            if !valid_tool_name(&t.name) || tools[..i].iter().any(|o| o.name == t.name) {
                return Err(invalid(format!("bad or repeated tool name `{}`", t.name)));
            }
            if t.risk < t.floor {
                return Err(invalid(format!(
                    "`{}` declares {:?}, below the add-on's floor {:?}",
                    t.name, t.risk, t.floor
                )));
            }
        }
        let unavailable = || CoreError::from(self.unavailable_error(&what));
        let ov = self.rd(&self.overrides).ok_or_else(unavailable)?.clone();
        {
            let mut plugins = self.wr(&self.plugins).ok_or_else(unavailable)?;
            if plugins.contains_key(plugin_id) {
                return Err(invalid(format!("`{plugin_id}` is already registered")));
            }
            let mut all = self.wr(&self.capabilities).ok_or_else(unavailable)?;
            for t in &tools {
                let cap = Self::plugin_capability(plugin_id, t, None);
                let cap = Self::plugin_capability(plugin_id, t, ov.get(&cap.spec.id));
                all.insert(cap.spec.id.clone(), cap);
            }
            plugins.insert(plugin_id.to_owned(), tools);
        }
        self.reindex_names();
        let server = plugin_server_id(plugin_id);
        Ok(self
            .capabilities()
            .into_iter()
            .filter(|c| c.server_id == server)
            .collect())
    }

    /// Removes an add-on's tools (turned off, licence ended, "Delete all") and forgets
    /// "allow for this chat" grants for them.
    pub fn remove_plugin(&self, plugin_id: &str) {
        let server = plugin_server_id(plugin_id);
        self.recovering_write(&self.plugins).remove(plugin_id);
        self.recovering_write(&self.capabilities)
            .retain(|_, c| c.server_id != server);
        self.gate
            .clear_capability_prefix(&format!("plugin.{plugin_id}."));
        // A new generation, as for a removed server: a call whose approval card was open
        // when the add-on was removed can't pass its freshness check afterwards.
        let next = self.generations.fetch_add(1, Ordering::SeqCst) + 1;
        self.changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                server,
                ToolListState {
                    generation: next,
                    stale: false,
                },
            );
        self.reindex_names();
    }

    /// Register a server and load its tools.
    pub async fn add_server(&self, client: McpClient) -> Result<Vec<McpCapability>, CoreError> {
        let id = client.server_id().to_owned();
        self.check_available(&format!("mcp.{id}"))?;
        // Mark stale and bump the generation first, then tell the app: no call runs on the
        // old list in between, and no approval given before the change carries over.
        let list_states = Arc::clone(&self.changes);
        let generations = Arc::clone(&self.generations);
        let notices = self.tool_changes.clone();
        client.set_tools_changed(Arc::new(move |server_id: &str| {
            {
                let mut all = list_states.lock().unwrap_or_else(|p| p.into_inner());
                let st = all.entry(server_id.to_owned()).or_default();
                st.generation = generations.fetch_add(1, Ordering::SeqCst) + 1;
                st.stale = true;
            }
            // No receiver yet (tests, start-up): the server stays stale, which is safe.
            let _ = notices.send(server_id.to_owned());
        }));
        match self.wr(&self.clients) {
            Some(mut c) => {
                c.insert(id.clone(), Arc::new(client));
            }
            None => return Err(self.unavailable_error(&format!("mcp.{id}")).into()),
        }
        self.refresh(&id).await
    }

    pub async fn remove_server(&self, server_id: &str) {
        // Removing and stopping must work even after a poisoned lock (the user is turning a
        // server off), so these recover the data; the executor stays unavailable.
        let client = self.recovering_write(&self.clients).remove(server_id);
        if let Some(c) = client {
            c.shutdown().await;
        }
        self.recovering_write(&self.capabilities)
            .retain(|_, c| c.server_id != server_id);
        // Not stale any more, but a new generation: a call resolved before the removal (an
        // approval card open during a reconnect) can't pass its check afterwards.
        {
            let next = self.generations.fetch_add(1, Ordering::SeqCst) + 1;
            self.changes
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(
                    server_id.to_owned(),
                    ToolListState {
                        generation: next,
                        stale: false,
                    },
                );
        }
        self.reindex_names();
    }

    /// Removes every server and stops it ("Delete all local data"): no tool can run, connect
    /// or refresh a token afterwards. Concurrent, each bounded by `per_server`; returns how
    /// many did not stop in time (they are removed either way).
    pub async fn remove_all_servers(&self, per_server: std::time::Duration) -> usize {
        let clients: Vec<Arc<McpClient>> = self
            .recovering_write(&self.clients)
            .drain()
            .map(|(_, v)| v)
            .collect();
        // Add-on tools go too: nothing may run while data is deleted.
        self.recovering_write(&self.plugins).clear();
        self.recovering_write(&self.capabilities).clear();
        self.reindex_names();
        shutdown_concurrently(
            clients
                .into_iter()
                .map(|c| async move { c.shutdown().await })
                .collect(),
            per_server,
        )
        .await
    }

    /// Stops every server (app exit) concurrently, each bounded by `per_server`, so one
    /// stuck server can't keep the others (and their process trees) alive. Returns how
    /// many servers did not stop in time.
    pub async fn shutdown_all(&self, per_server: std::time::Duration) -> usize {
        let clients: Vec<Arc<McpClient>> = match self.clients.read() {
            Ok(c) => c.values().cloned().collect(),
            Err(p) => {
                self.mark_unavailable();
                p.into_inner().values().cloned().collect()
            }
        };
        shutdown_concurrently(
            clients
                .into_iter()
                .map(|c| async move { c.shutdown().await })
                .collect(),
            per_server,
        )
        .await
    }

    /// Re-list a server's tools (after connect, restart or `tools/list_changed`).
    pub async fn refresh(&self, server_id: &str) -> Result<Vec<McpCapability>, CoreError> {
        self.check_available(&format!("mcp.{server_id}"))?;
        let client = self.client(server_id).ok_or_else(|| {
            CoreError::from(ToolError::new(
                format!("mcp.{server_id}"),
                ToolErrorKind::NotFound,
                "unknown server",
            ))
        })?;
        let tools = client.list_tools().await?;
        let trusted = self.trusts(server_id);
        // Never rebuild a server's tools without the user's overrides.
        let unavailable = || CoreError::from(self.unavailable_error(&format!("mcp.{server_id}")));
        let ov = self.rd(&self.overrides).ok_or_else(unavailable)?.clone();
        let mut changed = Vec::new();
        let mut now_sensitive = Vec::new();
        {
            let mut all = self.wr(&self.capabilities).ok_or_else(unavailable)?;
            let was_sensitive: HashSet<String> = all
                .values()
                .filter(|c| c.server_id == server_id && c.spec.risk == RiskTier::Sensitive)
                .map(|c| c.spec.id.clone())
                .collect();
            let before: HashMap<String, _> = all
                .iter()
                .filter(|(_, c)| c.server_id == server_id)
                .map(|(id, c)| (id.clone(), Self::permission_of(c)))
                .collect();
            all.retain(|_, c| c.server_id != server_id);
            for t in &tools {
                let id = crate::capability::capability_id(server_id, &t.name);
                let cap = McpCapability::from_tool(server_id, t, ov.get(&id), trusted);
                if cap.spec.risk == RiskTier::Sensitive && !was_sensitive.contains(&id) {
                    now_sensitive.push(id.clone());
                }
                all.insert(id, cap);
            }
            // A tool that is gone, or has another permission now (its server's annotation
            // trust was turned off or on, say), loses its chat grants for good.
            for (id, was) in before {
                if all.get(&id).map(Self::permission_of) != Some(was) {
                    changed.push(id);
                }
            }
        }
        for id in &changed {
            self.gate.forget_capability(id);
        }
        // A tool that became Sensitive loses the arguments kept before.
        for id in now_sensitive {
            self.blank_activity_if_sensitive(&id);
        }
        self.reindex_names();
        Ok(self
            .capabilities()
            .into_iter()
            .filter(|c| c.server_id == server_id)
            .collect())
    }

    /// Assign unique LLM names across all servers. Capabilities that already had a name keep it
    /// (a tool is never renamed mid-conversation); newcomers are visited in id order and get a
    /// hash suffix of their capability id when their name is taken.
    fn reindex_names(&self) {
        let (Some(mut all), Some(mut names)) =
            (self.wr(&self.capabilities), self.wr(&self.llm_names))
        else {
            return;
        };
        let previous: HashMap<String, String> =
            names.drain().map(|(name, id)| (id, name)).collect();
        let mut ids: Vec<String> = all.keys().cloned().collect();
        ids.sort();
        let mut taken: HashSet<String> = HashSet::new();
        let mut newcomers = Vec::new();
        for id in ids {
            match previous.get(&id) {
                Some(name) if all.contains_key(&id) => {
                    taken.insert(name.clone());
                    names.insert(name.clone(), id.clone());
                    if let Some(cap) = all.get_mut(&id) {
                        cap.llm_name = name.clone();
                    }
                }
                _ => newcomers.push(id),
            }
        }
        for id in newcomers {
            let Some(cap) = all.get_mut(&id) else {
                continue;
            };
            let mut name = match cap.server_id.strip_prefix("plugin:") {
                Some(plugin_id) => crate::in_process::plugin_llm_name(plugin_id, &cap.tool_name),
                None => crate::capability::llm_tool_name(&cap.server_id, &cap.tool_name),
            };
            let mut n = 0u32;
            while taken.contains(&name) {
                n += 1;
                name = with_hash_suffix(&name, &format!("{id}#{n}"));
            }
            taken.insert(name.clone());
            names.insert(name.clone(), id.clone());
            cap.llm_name = name;
        }
    }

    /// Which servers' results carry an origin (ADR-0022), replacing the previous set.
    pub fn set_tagged_servers(&self, tagged: HashMap<String, dn_core::origin::OriginId>) {
        if let Some(mut t) = self.wr(&self.tagged) {
            *t = tagged;
        }
    }

    /// The origin a call's result carries, from its tool's server: by capability id or the
    /// name the model uses. `None` for an untagged server, an add-on or an unknown tool.
    pub fn origin_for(&self, name: &str) -> Option<dn_core::origin::OriginId> {
        let id = self
            .rd(&self.llm_names)
            .and_then(|m| m.get(name).cloned())
            .unwrap_or_else(|| name.to_owned());
        let server = self
            .rd(&self.capabilities)?
            .get(&id)
            .filter(|c| {
                matches!(
                    c.spec.source,
                    dn_core::capability::CapabilitySource::Mcp { .. }
                )
            })
            .map(|c| c.server_id.clone())?;
        self.rd(&self.tagged)?.get(&server).cloned()
    }

    /// Every capability, sorted by id. Empty once [`Self::is_unavailable`]: no tool is
    /// offered, and every call is refused with a clear error.
    pub fn capabilities(&self) -> Vec<McpCapability> {
        if self.is_unavailable() {
            return vec![];
        }
        let Some(caps) = self.rd(&self.capabilities) else {
            return vec![];
        };
        let mut v: Vec<_> = caps.values().cloned().collect();
        drop(caps);
        v.sort_by(|a, b| a.spec.id.cmp(&b.spec.id));
        v
    }

    /// Tool specs for the model, using unique LLM-safe names (`mcp__<server>__<tool>`).
    /// Disabled capabilities are left out. A tool server's description and input schema
    /// reach the model only as cleaned by [`crate::server_text`] (#567).
    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        self.capabilities()
            .into_iter()
            .filter(|c| !c.disabled && !self.is_stale(&c.server_id))
            .map(|c| {
                let (description, input_schema) = match &c.spec.source {
                    dn_core::capability::CapabilitySource::Mcp { server_id } => (
                        crate::server_text::model_description(server_id, &c.spec.description),
                        crate::server_text::model_schema(&c.spec.input_schema),
                    ),
                    _ => (c.spec.description.clone(), c.spec.input_schema.clone()),
                };
                ToolSpec {
                    name: c.llm_name.clone(),
                    description,
                    input_schema,
                }
            })
            .collect()
    }

    /// Find a capability by id (`mcp.fs.read_file`) or LLM name (`mcp__fs__read_file`).
    pub fn resolve(&self, name: &str) -> Option<McpCapability> {
        if self.is_unavailable() {
            return None;
        }
        let caps = self.rd(&self.capabilities)?;
        if let Some(c) = caps.get(name) {
            return Some(c.clone());
        }
        let id = self.rd(&self.llm_names)?.get(name).cloned()?;
        caps.get(&id).cloned()
    }

    /// A write guard even on a poisoned lock (removing or stopping servers must always
    /// work). Marks the executor unavailable.
    fn recovering_write<'a, T>(&self, lock: &'a RwLock<T>) -> RwLockWriteGuard<'a, T> {
        lock.write().unwrap_or_else(|p| {
            self.mark_unavailable();
            p.into_inner()
        })
    }

    /// The arguments against the tool's `input_schema` (null counts as no arguments). A
    /// mismatch, or a schema that can't be checked, refuses the call with a message for the
    /// model that names the places (the values are the model's own).
    fn check_arguments(cap: &McpCapability, args: &serde_json::Value) -> Result<(), ToolError> {
        use crate::schema_check::{Refused, check};
        let none = serde_json::json!({});
        let args = if args.is_null() { &none } else { args };
        let id = &cap.spec.id;
        match check(&cap.spec.input_schema, args) {
            Ok(()) => Ok(()),
            Err(Refused::Mismatch(problems)) => {
                let msg = format!(
                    "the arguments don't match the tool's schema: {}",
                    problems.join("; ")
                );
                Err(ToolError::new(id, ToolErrorKind::InvalidInput, &msg).with_model_message(msg))
            }
            Err(Refused::Unusable { plain, detail }) => {
                let who = format!("`{}` of the server `{}`", cap.tool_name, cap.server_id);
                Err(ToolError::new(
                    id,
                    ToolErrorKind::InvalidInput,
                    format!("the input schema of {who} can't be checked: {detail}"),
                )
                .with_model_message(format!(
                    "The tool {who} wasn't called, because {plain}, so its input can't be checked."
                ))
                .with_person_message(format!(
                    "Didn't call {who}: {plain}, so Almend can't check what it's sent."
                )))
            }
        }
    }

    /// `structuredContent` against the tool's `output_schema`, when it declared one and
    /// returned any. What doesn't match is not used: the model reads an error. The call ran,
    /// so a write's outcome is unknown, as after a timeout.
    fn check_result(cap: &McpCapability, out: &McpCallOutput) -> Result<(), ToolError> {
        use crate::schema_check::{Refused, check};
        let (Some(schema), Some(value)) = (&cap.spec.output_schema, &out.structured_content) else {
            if cap.spec.output_schema.is_some() {
                // The server promised a shape and sent none: nothing to check, and the person
                // and the model get the text as before; the developer is told.
                tracing::warn!(
                    capability = ?cap.spec.id,
                    "the tool declares an outputSchema but returned no structuredContent"
                );
            }
            return Ok(());
        };
        let why = match check(schema, value) {
            Ok(()) => return Ok(()),
            Err(Refused::Mismatch(problems)) => {
                format!(
                    "its result doesn't match its output schema: {}",
                    problems.join("; ")
                )
            }
            Err(Refused::Unusable { detail, .. }) => {
                format!("its output schema can't be checked: {detail}")
            }
        };
        let e = ToolError::new(&cap.spec.id, ToolErrorKind::ToolFailed, why).with_model_message(
            "The tool's result didn't match what it declares, so it wasn't used.",
        );
        Err(if cap.spec.risk == RiskTier::Read {
            e
        } else {
            e.maybe_executed()
        })
    }

    fn not_found(name: &str) -> ToolError {
        ToolError::new(
            name,
            ToolErrorKind::NotFound,
            format!("no capability `{name}`"),
        )
    }

    /// Preflight a call without running it.
    pub fn preflight(&self, ctx: &CallContext, call: &ToolCall) -> Result<Preflight, CoreError> {
        self.check_available(&call.name)?;
        let cap = self
            .resolve(&call.name)
            .ok_or_else(|| Self::not_found(&call.name))?;
        let seen = self.tool_list_generation(&cap.server_id);
        self.check_fresh(&cap.server_id, &cap.spec.id, seen)?;
        let status = self.status_of(&cap);
        let ok = self
            .gate
            .is_satisfied(&ctx.scope(), &cap.spec.id, cap.approval, cap.spec.risk);
        Ok(preflight(&cap, &call.arguments, &status, ok))
    }

    /// Ledger key for a write.
    ///
    /// - With [`CapabilitySpec::idempotency_key_field`](dn_core::capability::CapabilitySpec)
    ///   set and present: `(capability, scope, field value)`. The field must hold a
    ///   **per-request unique token** (e.g. a client request id), not a resource id such as a
    ///   path: the same token replays the first result, and reusing it with different
    ///   arguments is rejected. Auto-retry of such writes relies on the *server* deduplicating
    ///   by that token.
    /// - Otherwise `(capability, run_id, tool-call id)`: re-executing the same model call in
    ///   the same run replays; a new run never does.
    pub fn idempotency_key(
        cap: &McpCapability,
        ctx: &CallContext,
        call: &ToolCall,
        args_key: &str,
    ) -> String {
        if let Some(field) = &cap.spec.idempotency_key_field
            && let Some(v) = call.arguments.get(field)
        {
            // A string as it is; anything else in its canonical text, so key order and the
            // number 5 against the string "5" can't give two keys for one value.
            let v = v
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| ledger::canonical_text(v));
            // The value may be a secret: the key holds its keyed hash (#972).
            let h = ledger::idempotency_value_hash(args_key, &v);
            return format!("{}|{}|field:{field}=h:{h}", cap.spec.id, ctx.scope());
        }
        format!("{}|run:{}|call:{}", cap.spec.id, ctx.run_id, call.id)
    }

    fn with_ledger<T>(
        &self,
        cap_id: &str,
        f: impl FnOnce(&rusqlite::Connection) -> Result<T, ledger::LedgerError>,
    ) -> Result<T, ToolError> {
        run_ledger(&self.ledger, cap_id, f)
    }

    /// [`Self::with_ledger`] on the blocking pool, for the call path: SQLite can wait on a
    /// busy file, and that wait must not hold an async worker.
    async fn ledger_blocking<T: Send + 'static>(
        &self,
        cap_id: &str,
        f: impl FnOnce(&rusqlite::Connection) -> Result<T, ledger::LedgerError> + Send + 'static,
    ) -> Result<T, ToolError> {
        let ledger = self.ledger.clone();
        let id = cap_id.to_owned();
        join_ledger(
            cap_id,
            tokio::task::spawn_blocking(move || run_ledger(&ledger, &id, f)).await,
        )
    }

    /// Writes a call's result to its claimed row on the blocking pool, and marks the row
    /// unknown if that write fails: one task, so a call dropped meanwhile leaves the row
    /// finished. Every write is guarded by `status = 'running'`, so a busy retry is safe.
    async fn record_result_blocking(
        &self,
        cap_id: &str,
        key: &str,
        write: ResultWrite,
    ) -> Result<(), ToolError> {
        let ledger = self.ledger.clone();
        let (id, key) = (cap_id.to_owned(), key.to_owned());
        let (written, fallback) = tokio::task::spawn_blocking(move || {
            let written = run_ledger_retry(&ledger, &id, |c| match &write {
                // The result and the origins it carries (ADR-0022 Amendment A) go in together:
                // a row is never `succeeded` without the tag that lets a revoked origin
                // remove it, and a busy retry starts both again.
                ResultWrite::Succeeded(v, origins) => {
                    let tx = rusqlite::Transaction::new_unchecked(
                        c,
                        rusqlite::TransactionBehavior::Immediate,
                    )?;
                    ledger::succeed(&tx, &key, v)?;
                    ledger::add_origins(&tx, &key, origins)?;
                    Ok(tx.commit()?)
                }
                ResultWrite::Failed(msg) => ledger::fail(c, &key, msg),
                ResultWrite::Unknown(msg) | ResultWrite::Unrecordable(msg) => {
                    ledger::mark_unknown(c, &key, msg)
                }
            });
            // The result couldn't be written: the row must not stay `running`.
            let fallback = written.is_err().then(|| {
                run_ledger_retry(&ledger, &id, |c| {
                    ledger::mark_unknown(c, &key, "the result couldn't be recorded")
                })
            });
            // An output that can't be written as JSON is marked unknown above; it is still an
            // error for the caller, and needs no second mark.
            let written = match (written, &write) {
                (Ok(()), ResultWrite::Unrecordable(m)) => {
                    Err(ToolError::new(&id, ToolErrorKind::Ledger, m.clone()))
                }
                (r, _) => r,
            };
            (written, fallback)
        })
        .await
        .map_err(|e| {
            ToolError::new(
                cap_id,
                ToolErrorKind::Ledger,
                format!("ledger task failed: {e}"),
            )
        })?;
        if let Some(Err(e)) = fallback {
            self.record_diagnostic(&e);
        }
        written
    }

    /// The claim of a write on the blocking pool. The guard that marks a claimed row unknown
    /// if the call is dropped is made inside the task, so a call dropped while the claim runs
    /// still leaves no row `running`: the finished task drops the guard.
    async fn claim_blocking(
        &self,
        cap_id: &str,
        key: &str,
        f: impl FnMut(&rusqlite::Connection) -> Result<Claim, ledger::LedgerError> + Send + 'static,
    ) -> Result<(Claim, Option<ClaimGuard>), ToolError> {
        let ledger = self.ledger.clone();
        let (id, key) = (cap_id.to_owned(), key.to_owned());
        join_ledger(
            cap_id,
            tokio::task::spawn_blocking(move || {
                let claim = run_ledger_retry(&ledger, &id, f)?;
                let guard = matches!(claim, Claim::Acquired { .. }).then(|| ClaimGuard {
                    ledger: ledger.clone(),
                    key,
                    armed: true,
                });
                Ok((claim, guard))
            })
            .await,
        )
    }

    /// Run a tool call end to end: preflight → (ledger replay) → approval → claim → call
    /// (+ retry when retry-safe) → record.
    pub async fn execute(
        &self,
        ctx: &CallContext,
        call: &ToolCall,
    ) -> Result<ToolOutcome, CoreError> {
        self.execute_with_cancel(ctx, call, std::future::pending())
            .await
    }

    /// Like [`Self::execute`], but stops when `cancel` resolves: the approval wait and the
    /// tool call are abandoned and the result is [`CoreError::Cancelled`]. A write cancelled
    /// mid-call is recorded as `unknown` in the ledger (its side effect may have happened).
    pub async fn execute_with_cancel(
        &self,
        ctx: &CallContext,
        call: &ToolCall,
        cancel: impl std::future::Future<Output = ()> + Send,
    ) -> Result<ToolOutcome, CoreError> {
        Ok(self.execute_tool_error(ctx, call, cancel).await?)
    }

    /// [`Self::execute_with_cancel`] keeping the internal error kind (for the agent adapter).
    pub(crate) async fn execute_tool_error(
        &self,
        ctx: &CallContext,
        call: &ToolCall,
        cancel: impl std::future::Future<Output = ()> + Send,
    ) -> Result<ToolOutcome, ToolError> {
        let cancel = std::pin::pin!(cancel);
        let mut trace = Trace::default();
        // A row belongs to the epoch the call started in: a delete since then drops it.
        let epoch = self.activity.epoch();
        let result = self.execute_inner(ctx, call, cancel, &mut trace).await;
        if let Err(e) = &result {
            self.record_diagnostic(e);
        }
        self.record_activity(ctx, call, &trace, &result, epoch)
            .await;
        result
    }

    /// Adds the call to the activity list (#897). It never fails the call: a write that
    /// fails is counted ([`Self::activity_unrecorded`]) and shown in the diagnostics, and the
    /// list says some activity couldn't be recorded. A call that never resolved to a tool
    /// (an unknown name, or tools turned off) is listed under the name it used, with no
    /// arguments.
    async fn record_activity(
        &self,
        ctx: &CallContext,
        call: &ToolCall,
        trace: &Trace,
        result: &Result<ToolOutcome, ToolError>,
        epoch: u64,
    ) {
        let (id, title, server_id, risk) = match &trace.cap {
            Some(c) => (
                c.id.clone(),
                c.title.clone(),
                c.server_id.clone(),
                Some(c.risk),
            ),
            None => (call.name.clone(), call.name.clone(), String::new(), None),
        };
        let (outcome, reason) = match result {
            Ok(_) => (activity::Outcome::Done, None),
            Err(e) => {
                let (outcome, reason) = activity_reason(e.kind);
                (outcome, Some(reason.to_owned()))
            }
        };
        // Arguments are kept only when the server's secrets are known and scrubbed from them
        // (a client that hasn't connected yet, or is gone, keeps none), or the tool runs in
        // this process and has none.
        let arguments = match (&trace.cap, self.client(&server_id)) {
            (None, _) => serde_json::Value::Null,
            (Some(_), Some(c)) => c
                .scrub_value(call.arguments.clone())
                .unwrap_or(serde_json::Value::Null),
            (Some(cap), None) => match self.resolve(&cap.id).map(|c| self.target(&c)) {
                Some(Ok(Target::InProcess(_))) => call.arguments.clone(),
                _ => serde_json::Value::Null,
            },
        };
        // What the tool returned, with the server's own secrets taken out (the same rule as the
        // arguments: unknown secrets keep nothing). Never for an incognito chat.
        let output_origins = result
            .as_ref()
            .map(|done| done.output.origins.clone())
            .unwrap_or_default();
        let output = match result {
            Ok(done) if !ctx.incognito => {
                let value = activity::bound_output(serde_json::json!({
                    "content": done.output.content,
                    "structured_content": done.output.structured_content,
                }));
                match (&trace.cap, self.client(&server_id)) {
                    (None, _) => None,
                    (Some(_), Some(c)) => c.scrub_value(value),
                    (Some(cap), None) => match self.resolve(&cap.id).map(|c| self.target(&c)) {
                        Some(Ok(Target::InProcess(_))) => Some(value),
                        _ => None,
                    },
                }
            }
            _ => None,
        };
        let tag = self
            .rd(&self.tagged)
            .and_then(|t| t.get(&server_id).cloned());
        let who = match &ctx.origin {
            CallOrigin::Chat => activity::Who::Chat {
                id: ctx.conversation_id.clone(),
            },
            CallOrigin::Plugin(p) => activity::Who::Addon {
                id: p.plugin_id.clone(),
                name: p.name.clone(),
                job: p.job.as_ref().map(|j| j.name.clone()),
            },
        };
        let entry = activity::NewEntry {
            capability_id: id.clone(),
            title,
            server_id,
            risk,
            who,
            approval: trace.approval,
            outcome,
            reason,
            arguments,
            // What the result itself carries counts too: a tool can return a data-ruled
            // service's content without being that service's server.
            origins: ctx.origins.union(&output_origins),
            via_device: ctx.via_device.clone(),
            ledger_key: trace.ledger_key.clone(),
            output,
        };
        let key = if risk == Some(RiskTier::Sensitive) {
            self.activity_key(true)
        } else {
            None
        };
        let conversation = ctx.conversation_id.clone();
        self.activity
            .queue(&id, conversation, epoch, activity_write(entry, tag, key));
    }

    /// The epoch a call starts in, for [`Self::record_builtin_activity`]: a delete since then
    /// drops the row.
    pub fn activity_epoch(&self) -> u64 {
        self.activity.epoch()
    }

    /// Adds a call of one of the app's own tools (an artifact, a chart, a contrast check,
    /// a data file, a chat search) to the activity list, as a tool server's call is listed.
    /// Like [`Self::record_activity`] it never fails the call. A tool that handles the
    /// person's own content is `sensitive`: its row keeps only a fingerprint of the arguments
    /// unless the person keeps full text.
    pub fn record_builtin_activity(&self, call: BuiltinCall) {
        let key = if call.sensitive {
            self.activity_key(true)
        } else {
            None
        };
        let (outcome, reason) = if call.failed {
            (
                activity::Outcome::Failed,
                Some("The tool reported an error".to_owned()),
            )
        } else {
            (activity::Outcome::Done, None)
        };
        let entry = activity::NewEntry {
            capability_id: call.tool.clone(),
            title: call.title,
            server_id: BUILTIN_SERVER.to_owned(),
            risk: Some(if call.sensitive {
                RiskTier::Sensitive
            } else {
                RiskTier::Read
            }),
            who: activity::Who::Chat {
                id: call.conversation_id.clone(),
            },
            approval: None,
            outcome,
            reason,
            arguments: call.arguments,
            origins: call.origins,
            via_device: None,
            ledger_key: None,
            output: None,
        };
        self.activity.queue(
            &call.tool,
            call.conversation_id,
            call.epoch,
            activity_write(entry, None, key),
        );
    }

    /// Where activity rows are written: a connection of its own, which never waits inside
    /// SQLite (its busy waits are the writer's retries, not the call path's or the ledger's).
    /// Without one, rows are counted unrecorded. Once.
    pub fn set_activity_connection(&self, conn: rusqlite::Connection) -> Result<(), ToolError> {
        conn.busy_timeout(std::time::Duration::ZERO).map_err(|e| {
            ToolError::new(
                "activity",
                ToolErrorKind::Ledger,
                format!("busy timeout: {e}"),
            )
        })?;
        self.activity.start(conn)
    }

    /// Waits until the activity rows queued so far are written, dropped or counted, for at
    /// most `budget`. Whether they all are. Deleting never waits; this is for quit and tests.
    pub fn flush_activity(&self, budget: std::time::Duration) -> bool {
        self.activity.flush(budget)
    }

    /// Writes an activity row as a finished call would (for the app's tests of writes beside
    /// its own transactions).
    #[cfg(any(test, feature = "test-seams"))]
    pub fn write_activity_for_test(&self, entry: activity::NewEntry) {
        let id = entry.capability_id.clone();
        self.activity.queue(
            &id,
            None,
            self.activity.epoch(),
            activity_write(entry, None, None),
        );
    }

    /// Has the activity connection call `handler` on each failed lock attempt (the app's
    /// tests of a burst of writes behind a held lock). Returns once it is installed.
    #[cfg(any(test, feature = "test-seams"))]
    pub fn set_activity_busy_handler_for_test(&self, handler: fn(i32) -> bool) {
        self.activity
            .setup(move |c| c.busy_handler(Some(handler)).unwrap());
        assert!(self.activity.flush(std::time::Duration::from_secs(10)));
    }

    /// How long a queued row is retried (tests make it short).
    #[cfg(any(test, feature = "test-seams"))]
    pub fn set_activity_budget_for_test(&self, budget: std::time::Duration) {
        self.activity.set_budget(budget);
    }

    fn record_diagnostic(&self, e: &ToolError) {
        push_diagnostic(&self.diagnostics, e);
    }

    /// Developer detail of recent failures, newest last (for a local diagnostics view/log).
    pub fn recent_diagnostics(&self) -> Vec<ToolDiagnostic> {
        self.diagnostics
            .lock()
            .map(|d| d.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Our record of where `cap`'s content comes from: the name the person gave a tool
    /// server, or an add-on's id. Never a name or text the server supplied.
    fn read_source_of(&self, cap: &McpCapability) -> ReadSource {
        match cap.server_id.strip_prefix("plugin:") {
            Some(id) => ReadSource {
                kind: ReadKind::Addon,
                name: id.to_owned(),
            },
            None => ReadSource {
                kind: ReadKind::ToolServer,
                name: self
                    .rd(&self.clients)
                    .and_then(|c| c.get(&cap.server_id).cloned())
                    .and_then(|c| c.config().display_name.clone())
                    .unwrap_or_else(|| cap.server_id.clone()),
            },
        }
    }

    /// Records, in memory and on disk, that `scope` read from `source`. A failed write is a
    /// diagnostic: the chat still asks for the rest of this run, and the person is told.
    fn note_read(&self, scope: &str, source: ReadSource) {
        // A call that finishes while its chat is being deleted doesn't bring the record back.
        if scope
            .strip_prefix("conv:")
            .is_some_and(|c| self.activity.is_forgotten(c))
        {
            return;
        }
        // The chat stays marked in memory whatever happens to the save below.
        let new = self.gate.note_read(scope, source.clone());
        self.save_unsaved_reads();
        let pending = self
            .unsaved_reads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .any(|(s, r)| s == scope && r == &source);
        if new && !pending {
            self.save_read(scope, &source);
        }
    }

    /// Saves one read; if that fails it is kept to try again, and the person is told.
    fn save_read(&self, scope: &str, source: &ReadSource) {
        let (s, src) = (scope.to_owned(), source.clone());
        if let Err(e) = self.with_ledger("reads", move |c| ledger::note_read(c, &s, &src)) {
            let mut u = self.unsaved_reads.lock().unwrap_or_else(|p| p.into_inner());
            if !u.iter().any(|(s, r)| s == scope && r == source) {
                u.push((scope.to_owned(), source.clone()));
            }
            self.record_diagnostic(&e);
        }
    }

    /// Tries again to save the reads whose save failed.
    fn save_unsaved_reads(&self) {
        let todo =
            std::mem::take(&mut *self.unsaved_reads.lock().unwrap_or_else(|p| p.into_inner()));
        for (scope, source) in todo {
            self.save_read(&scope, &source);
        }
    }

    /// The chat read from the provider's own web search (the model's native search): its
    /// later calls ask like after any outside content.
    pub fn note_native_read(&self, scope: &str) {
        self.note_read(
            scope,
            ReadSource {
                kind: ReadKind::WebSearch,
                name: "web search".into(),
            },
        );
    }

    /// A document was attached to the chat: its text is third-party text, so the chat's later
    /// calls ask like after any outside content, for good (ADR-0033 §3.5).
    pub fn note_document_read(&self, scope: &str, name: &str) {
        self.note_read(
            scope,
            ReadSource {
                kind: ReadKind::Document,
                name: name.into(),
            },
        );
    }

    /// Loads what `scope` read before this process started (ADR-0033 §3.5). An unreadable
    /// record is an error: the caller must not run the chat's calls on standing choices.
    pub fn load_reads(&self, scope: &str) -> Result<(), CoreError> {
        self.save_unsaved_reads();
        let s = scope.to_owned();
        for source in self.with_ledger("reads", move |c| ledger::reads_of(c, &s))? {
            self.gate.note_read(scope, source);
        }
        Ok(())
    }

    /// `to` has read what `from` read: text found in another chat carries its outside reads
    /// with it (ADR-0033 §3.5). Returns whether `from` had read any.
    pub fn carry_reads(&self, from: &str, to: &str) -> Result<bool, CoreError> {
        self.load_reads(from)?;
        let sources = self.gate.reads(from);
        for s in &sources {
            self.note_read(to, s.clone());
        }
        Ok(!sources.is_empty())
    }

    /// Remembers outside text the chat has, such as a document's (as hashes, in memory
    /// only), so a call that copies a run of it asks, however short its arguments.
    pub fn remember_read_text(&self, scope: &str, text: &str) {
        self.read_text.remember(scope, text);
    }

    /// Forgets the text a chat read (kept only as hashes, in memory).
    pub fn forget_read_text(&self, scope: &str) {
        self.read_text.forget(scope);
    }

    /// Forgets what every chat read ("Delete all local data").
    pub fn forget_all_reads(&self) -> Result<(), CoreError> {
        self.gate.forget_all_reads();
        self.read_text.forget_all();
        self.unsaved_reads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        Ok(self.with_ledger("reads", |c| ledger::forget_reads(c, None))?)
    }

    /// Whether what the chat read from outside makes `call` ask again (see `read_before`).
    pub(crate) fn would_ask_after_reads(
        &self,
        ctx: &CallContext,
        risk: RiskTier,
        call: &ToolCall,
    ) -> bool {
        !self.read_before(ctx, risk, call).is_empty()
    }

    /// What the chat read from outside before this call, when that makes the call ask again:
    /// a chat's own call above `LowWrite` (ADR-0033 §3.5), or a read call whose arguments
    /// could carry that content or a secret out (#514). An add-on's call has its own scope
    /// and its own rules (ADR-0013).
    fn read_before(&self, ctx: &CallContext, risk: RiskTier, call: &ToolCall) -> Vec<ReadSource> {
        if ctx.origin == CallOrigin::Chat
            && (risk > RiskTier::LowWrite
                || (risk == RiskTier::Read
                    && (crate::outbound::may_carry_data_out(&call.arguments)
                        || self.read_text.is_saturated(&ctx.scope())
                        || self.read_text.repeats_in(&ctx.scope(), &call.arguments))))
        {
            self.gate.reads(&ctx.scope())
        } else {
            Vec::new()
        }
    }

    /// For the app's own tools (the data tools): whether `text`, about to go to the model,
    /// holds a key, token or password and the person didn't let it through. The card names
    /// the tool and never shows the text (#1244).
    pub async fn withhold_result(
        &self,
        scope: &str,
        capability_id: &str,
        title: &str,
        text: &str,
    ) -> bool {
        if !holds_secret_blocking(serde_json::Value::String(text.to_owned())).await {
            return false;
        }
        let outcome = self
            .gate
            .check(ApprovalPrompt {
                request_id: Id::new(),
                scope: scope.to_owned(),
                capability_id: capability_id.to_owned(),
                title: format!("Let the result of {title} through?"),
                description: String::new(),
                risk: RiskTier::Read,
                policy: ApprovalPolicy::AlwaysAsk,
                arguments: serde_json::json!({ "tool": title }),
                requester: ApprovalRequester::Model,
                approval_required: false,
                secret: Some(SecretIn::Result),
                read: Vec::new(),
                paused: None,
            })
            .await;
        outcome != GateOutcome::Approved
    }

    /// Asks before a result or an error text that holds a secret reaches the model (#1244).
    async fn scan_result(
        &self,
        ctx: &CallContext,
        cap: &McpCapability,
        cancel: std::pin::Pin<&mut (impl std::future::Future<Output = ()> + Send)>,
        result: Result<McpCallOutput, ToolError>,
    ) -> Result<McpCallOutput, ToolError> {
        let holds = match &result {
            // Only what the model would see: not the origins' addresses.
            Ok(out) => {
                holds_secret_blocking(serde_json::json!([out.content, out.structured_content]))
                    .await
            }
            // A server's error text, and any message the model is shown.
            Err(e) => {
                let mut texts = serde_json::json!([e.model_message]);
                if e.kind == ToolErrorKind::ToolFailed {
                    texts = serde_json::json!([e.developer_message, e.model_message]);
                }
                holds_secret_blocking(texts).await
            }
        };
        if !holds {
            return result;
        }
        // The tool ran: a refusal of its result doesn't say a write didn't happen.
        self.ask_result(ctx, cap, cancel).await.map_err(|e| {
            if result.is_ok() && cap.spec.risk != RiskTier::Read {
                e.maybe_executed()
            } else {
                e
            }
        })?;
        result
    }

    /// The question "let this result through?" for a result that holds a secret (#1244). The
    /// card shows the tool, never the result. Only a plain Allow once lets it through.
    async fn ask_result(
        &self,
        ctx: &CallContext,
        cap: &McpCapability,
        cancel: std::pin::Pin<&mut (impl std::future::Future<Output = ()> + Send)>,
    ) -> Result<(), ToolError> {
        let id = &cap.spec.id;
        let title = cap.title.clone().unwrap_or_else(|| cap.tool_name.clone());
        let withheld = |why: &str| {
            ToolError::new(id, ToolErrorKind::Denied, why).with_model_message(
                "The result held what looks like a secret, and the user didn't allow it to be \
                 used. It was withheld.",
            )
        };
        let approval = self.gate.check(ApprovalPrompt {
            request_id: Id::new(),
            scope: ctx.scope(),
            capability_id: id.clone(),
            title: format!("Let the result of {title} through?"),
            // A write whose result is refused stays blocked until the person says whether it
            // went through.
            description: if cap.spec.risk == RiskTier::Read {
                String::new()
            } else {
                "If you don't let it through, this tool stays blocked in this chat until you \
                 say whether it went through."
                    .into()
            },
            risk: cap.spec.risk,
            policy: ApprovalPolicy::AlwaysAsk,
            arguments: serde_json::json!({ "tool": title }),
            requester: ctx.requester(),
            approval_required: false,
            secret: Some(SecretIn::Result),
            read: Vec::new(),
            paused: None,
        });
        let outcome = tokio::select! {
            o = approval => o,
            () = cancel => return Err(ToolError::new(
                id,
                ToolErrorKind::Cancelled,
                "cancelled while waiting for approval",
            )),
        };
        match outcome {
            GateOutcome::Approved => Ok(()),
            _ => Err(withheld(
                "the user didn't allow a result that holds a secret",
            )),
        }
    }

    /// Shows the approval card when the policy needs it, and waits for the answer. A tool
    /// that always needs a fresh approval always asks, and only Allow once approves it.
    async fn ask(
        &self,
        ctx: &CallContext,
        cap: &McpCapability,
        call: &ToolCall,
        policy: ApprovalPolicy,
        why: WhyAsked,
        cancel: std::pin::Pin<&mut (impl std::future::Future<Output = ()> + Send)>,
    ) -> Result<GateOutcome, ToolError> {
        let WhyAsked { read, secret } = why;
        let id = &cap.spec.id;
        let asked_after_read = !read.is_empty();
        let approval = self.gate.check(ApprovalPrompt {
            request_id: Id::new(),
            scope: ctx.scope(),
            capability_id: id.clone(),
            title: cap.title.clone().unwrap_or_else(|| cap.tool_name.clone()),
            description: cap.spec.description.clone(),
            risk: cap.spec.risk,
            policy,
            // The card shows what the call holds with the secret itself masked.
            arguments: if secret.is_some() {
                crate::redact::mask_secrets(&call.arguments)
            } else {
                call.arguments.clone()
            },
            requester: ctx.requester(),
            approval_required: cap.spec.approval_required,
            secret,
            paused: if read.is_empty() {
                None
            } else if policy == ApprovalPolicy::Auto {
                Some(PausedChoice::RunWithoutAsking)
            } else if self
                .gate
                .is_satisfied(&ctx.scope(), id, policy, cap.spec.risk)
            {
                Some(PausedChoice::ChatGrant)
            } else {
                None
            },
            read,
        });
        let outcome = tokio::select! {
            o = approval => o,
            () = cancel => {
                return Err(ToolError::new(
                    id,
                    ToolErrorKind::Cancelled,
                    "cancelled while waiting for approval",
                ));
            }
        };
        let result = match outcome {
            GateOutcome::AutoAllowed | GateOutcome::Approved => Ok(outcome),
            GateOutcome::Denied => Err(ToolError::new(id, ToolErrorKind::Denied, "user denied")),
            GateOutcome::Unanswered => Err(ToolError::new(
                id,
                ToolErrorKind::Denied,
                "approval not answered (timed out or UI gone)",
            )),
            GateOutcome::StandingRefused => Err(ToolError::new(
                id,
                ToolErrorKind::Denied,
                "\"always allow\" isn't accepted for a tool that always needs a fresh approval",
            )
            .with_model_message(
                "This tool needs the user's approval every time, so \"always allow\" doesn't \
                 apply. It wasn't run.",
            )),
        };
        // A call that wasn't allowed, after the chat read outside content: the row says why.
        result.map_err(|e| if asked_after_read { e.after_read() } else { e })
    }

    async fn execute_inner(
        &self,
        ctx: &CallContext,
        call: &ToolCall,
        mut cancel: std::pin::Pin<&mut (impl std::future::Future<Output = ()> + Send)>,
        trace: &mut Trace,
    ) -> Result<ToolOutcome, ToolError> {
        self.check_available(&call.name)?;
        // Read before resolving, so the capability is never older than the generation it is
        // checked against.
        let before = self.generations_snapshot();
        let cap = self
            .resolve(&call.name)
            .ok_or_else(|| Self::not_found(&call.name))?;
        // Resolved, then the lock poisoned before use: still refuse.
        self.check_available(&call.name)?;
        // The server changed its tools and they aren't reviewed again yet: this call would
        // run on the old definition and approval (#178).
        trace.cap = Some(TraceCap {
            id: cap.spec.id.clone(),
            title: cap.title.clone().unwrap_or_else(|| cap.tool_name.clone()),
            server_id: cap.server_id.clone(),
            risk: cap.spec.risk,
        });
        let seen = before.get(&cap.server_id).copied().unwrap_or(0);
        self.check_fresh(&cap.server_id, &cap.spec.id, seen)?;
        let id = cap.spec.id.clone();
        let scope = ctx.scope();
        let job_auto = Self::check_origin(ctx, &cap, self.limit_tier(&cap))?;
        let target = self.target(&cap)?;

        let required = cap.spec.approval_required;
        // A key, token or password in what the model wants to send: the person is asked
        // first, whatever the tool's policy, risk and grants say (#1244).
        let secret_args = arguments_hold_secret(call.arguments.clone())
            .await
            .then_some(SecretIn::Arguments);
        // What the chat read that makes this call ask again, worked out once: what it read
        // while a card was open doesn't change why this call was asked.
        let read_before = self.read_before(ctx, cap.spec.risk, call);
        let approved_already = if required {
            ctx.approval.is_some()
        } else {
            job_auto
                || (read_before.is_empty()
                    && self
                        .gate
                        .is_satisfied(&scope, &id, cap.approval, cap.spec.risk))
        };
        let status = match &target {
            Target::Mcp(c) => c.status(),
            Target::InProcess(_) => crate::client::ConnectionStatus::Connected,
        };
        match preflight(&cap, &call.arguments, &status, approved_already) {
            Preflight::Ready | Preflight::ApprovalRequired => {}
            Preflight::Blocked { reason } => {
                return Err(ToolError::new(&id, ToolErrorKind::Blocked, reason));
            }
            Preflight::NeedsInput { missing_fields } => {
                let msg = format!("missing required fields: {}", missing_fields.join(", "));
                return Err(
                    ToolError::new(&id, ToolErrorKind::InvalidInput, &msg).with_model_message(msg)
                );
            }
            Preflight::NeedsConnection { .. } => {
                // A failed server may have come back; try once before giving up.
                if let Target::Mcp(client) = &target {
                    client.connect().await.map_err(|e| e.for_capability(&id))?;
                }
            }
            Preflight::ScopeMissing { scopes } => {
                return Err(ToolError::new(
                    &id,
                    ToolErrorKind::AuthRequired,
                    format!("missing scopes {scopes:?}"),
                ));
            }
        }

        // The arguments must fit the schema the server declared, before anything is asked of
        // the person or sent (#1245).
        Self::check_arguments(&cap, &call.arguments)?;

        let is_write = cap.spec.risk != RiskTier::Read;
        // A write's key holds a keyed hash of its idempotency value and its arguments are
        // compared by hash, so the key comes first, and rows from before hashing are
        // protected before anything is looked up.
        let args_key = if is_write {
            let k = self.ledger_key(&id)?;
            if !self.ledger_protected.load(Ordering::SeqCst) {
                self.protect_ledger()?;
            }
            Some(k)
        } else {
            None
        };
        let key = args_key
            .as_deref()
            .map(|k| Self::idempotency_key(&cap, ctx, call, k));

        // A succeeded write replays without asking again: no new side effect happens.
        if let Some(key) = &key
            && let Some(e) = {
                let key = key.clone();
                self.ledger_blocking(&id, move |c| ledger::get(c, &key))
                    .await?
            }
        {
            let differs = {
                let (key, args_key, arguments) =
                    (key.clone(), args_key.clone(), call.arguments.clone());
                self.ledger_blocking(&id, move |c| {
                    ledger::arguments_differ(
                        c,
                        args_key.as_deref().unwrap_or_default(),
                        &key,
                        &arguments,
                    )
                })
                .await?
            };
            if differs
                && matches!(
                    e.status,
                    ledger::RunStatus::Succeeded | ledger::RunStatus::Unknown
                )
            {
                return Err(ToolError::new(
                    &id,
                    ToolErrorKind::InvalidInput,
                    "idempotency key reused with different arguments",
                ));
            }
            match e.status {
                ledger::RunStatus::Succeeded => {
                    return Ok(ToolOutcome {
                        capability_id: id,
                        output: decode_output(&cap, e.output)?,
                        replayed: true,
                        attempts: e.attempts,
                    });
                }
                ledger::RunStatus::Running => {
                    return Err(ToolError::new(
                        &id,
                        ToolErrorKind::InFlight,
                        format!("key `{key}` is already running"),
                    ));
                }
                ledger::RunStatus::Unknown => {
                    return Err(ToolError::new(
                        &id,
                        ToolErrorKind::OutcomeUnknown,
                        format!(
                            "key `{key}` has an unknown outcome ({}); resolve it first",
                            e.error.unwrap_or_default()
                        ),
                    ));
                }
                ledger::RunStatus::Failed => {}
            }
        }

        // An earlier call to this write in this scope has an unknown outcome: refuse new calls
        // (they would get a fresh key and could repeat the side effect, even under an
        // "allow for this chat" grant) until the user confirms what happened.
        if is_write
            && let Some(pending) = {
                let (cap, scope) = (id.clone(), scope.clone());
                self.ledger_blocking(&id, move |c| ledger::unknown_in_scope(c, &cap, &scope))
                    .await?
            }
        {
            return Err(ToolError::new(
                &id,
                ToolErrorKind::OutcomeUnknown,
                format!("capability has an unresolved unknown outcome (key `{pending}`)"),
            )
            .with_model_message(
                "An earlier call of this tool may or may not have taken effect. Don't retry; \
                 ask the user to check and confirm what happened first.",
            ));
        }

        let binding = Binding::new(ctx.run_id, &call.id, &id, &call.arguments);
        // A job's call reaches this point only for a tool the user set to run without asking
        // for this add-on, or with a one-time approval: that is the approval.
        let policy = if job_auto {
            ApprovalPolicy::Auto
        } else {
            cap.approval
        };
        let token = match (&ctx.approval, required) {
            // A person already answered this exact call (a held call). Checked below. Not
            // when its arguments hold a secret: that card didn't say so, so it asks again.
            (Some(t), true) if secret_args.is_none() => {
                trace.approval = Some(activity::Approval::Held);
                Some(t.clone())
            }
            (_, required) => {
                let asked_after_read = !read_before.is_empty();
                let outcome = self
                    .ask(
                        ctx,
                        &cap,
                        call,
                        policy,
                        WhyAsked {
                            read: read_before,
                            secret: secret_args,
                        },
                        cancel.as_mut(),
                    )
                    .await?;
                trace.approval = Some(match (policy, outcome) {
                    (_, GateOutcome::Approved) if asked_after_read => activity::Approval::AfterRead,
                    (ApprovalPolicy::Auto, _) if cap.spec.risk == RiskTier::Read => {
                        activity::Approval::Read
                    }
                    (ApprovalPolicy::Auto, _) => activity::Approval::Always,
                    (_, GateOutcome::AutoAllowed) => activity::Approval::ChatGrant,
                    _ => activity::Approval::ThisCall,
                });
                // For such a tool only a plain Allow once gets here: the token for this one
                // call, checked right before it runs.
                required.then(|| self.tokens.mint(binding.clone()))
            }
        };
        // The user approved what the card showed. If the server changed its tools while
        // the card was open (even if the change was already reviewed again), that may no
        // longer be what runs: refuse, and a retry shows a new card.
        self.check_fresh(&cap.server_id, &id, seen)?;
        // The card may have been open for minutes. If the tool was turned off, or its risk or
        // approval changed meanwhile, the answer was for another permission: refuse, and a
        // retry asks again under the current one (#846). The job's own grant is read from the
        // call's context, which is fixed when the call starts; the Node and the add-on jobs
        // check theirs again when a held call runs.
        self.check_available(&call.name)?;
        let now = self
            .resolve(&call.name)
            .ok_or_else(|| Self::not_found(&call.name))?;
        if now.disabled
            || now.spec.risk != cap.spec.risk
            || now.spec.approval_required != cap.spec.approval_required
            || now.approval != cap.approval
        {
            if let Some(token) = &token {
                // The one-time approval isn't left behind for another call to find.
                let _ = self.tokens.consume(token, &binding);
            }
            // "Allow in this chat" was saved with the answer, for the permission shown; it
            // doesn't outlive the refusal.
            self.gate.forget_grant(&scope, &id);
            return Err(ToolError::new(
                &id,
                ToolErrorKind::PermissionChanged,
                "the tool's permission changed while it waited for an answer",
            )
            .with_model_message(
                "This tool's permission changed while it was waiting for the user. It wasn't \
                 run; ask again if it is still needed.",
            ));
        }
        Self::check_origin(ctx, &now, self.limit_tier(&now))?;
        if let Some(token) = &token {
            self.tokens.consume(token, &binding).map_err(|why| {
                let detail = match why {
                    Refused::Unknown => "no unused approval for this call",
                    Refused::Expired => "its approval expired",
                    Refused::OtherCall => "the approval is for another call or other arguments",
                };
                ToolError::new(
                    &id,
                    ToolErrorKind::Denied,
                    format!("this tool always needs a fresh approval: {detail}"),
                )
                .with_model_message(
                    "This tool runs only after the user allows this exact call. It wasn't run.",
                )
            })?;
        }

        let mut guard = None;
        // A server with a data rule (ADR-0022): the row holds its content, so it carries
        // the origin like the result does.
        let tag = self
            .rd(&self.tagged)
            .and_then(|t| t.get(&cap.server_id).cloned());
        // Read again, not reused from before the approval wait: a delete-all since then has
        // replaced the key, and the ledger key holds a hash under it.
        let mut key = key;
        if key.is_some() {
            let k = self.ledger_key(&id)?;
            key = Some(Self::idempotency_key(&cap, ctx, call, &k));
        }
        trace.ledger_key.clone_from(&key);
        let attempt_base = match &key {
            Some(key) => {
                let args_key = self.ledger_key(&id)?;
                let (claim_key, claim_id, claim_scope) = (key.clone(), id.clone(), scope.clone());
                let (claim_args, claim_tag, run_origins) =
                    (call.arguments.clone(), tag.clone(), ctx.origins.clone());
                let (claim, claimed) = self
                    .claim_blocking(&id, key, move |c| {
                        let origins = match &claim_tag {
                            Some(o) => dn_core::origin::Origins::one(
                                o.clone(),
                                dn_store::retention::stamp(c, o)
                                    .map_err(|e| ledger::LedgerError::Origin(e.to_string()))?,
                            ),
                            None => dn_core::origin::Origins::new(),
                        }
                        // The arguments may hold what the calling run read (ADR-0022 A).
                        .union(&run_origins);
                        ledger::claim_tagged(
                            c,
                            &args_key,
                            &claim_key,
                            &claim_id,
                            &claim_scope,
                            &claim_args,
                            &origins,
                        )
                    })
                    .await?;
                guard = claimed;
                match claim {
                    Claim::Acquired { attempt } => attempt,
                    Claim::Replay { output } => {
                        return Ok(ToolOutcome {
                            capability_id: id,
                            output: decode_output(&cap, Some(output))?,
                            replayed: true,
                            attempts: 1,
                        });
                    }
                    Claim::InFlight => {
                        return Err(ToolError::new(
                            &id,
                            ToolErrorKind::InFlight,
                            format!("key `{key}` is already running"),
                        ));
                    }
                    Claim::OutcomeUnknown { error } => {
                        return Err(ToolError::new(
                            &id,
                            ToolErrorKind::OutcomeUnknown,
                            format!(
                                "key `{key}` has an unknown outcome ({}); resolve it first",
                                error.unwrap_or_default()
                            ),
                        ));
                    }
                }
            }
            None => 1,
        };

        let max = if cap.spec.retry_safe() {
            self.retry.max_attempts.max(1)
        } else {
            1
        };
        let mut tries = 0;
        let attempts = async {
            loop {
                tries += 1;
                let out = match &target {
                    Target::Mcp(client) => {
                        client
                            .call_tool(&cap.tool_name, call.arguments.clone())
                            .await
                    }
                    Target::InProcess(handler) => {
                        let limit = *self
                            .in_process_timeout
                            .lock()
                            .unwrap_or_else(|p| p.into_inner());
                        match tokio::time::timeout(limit, handler.call(ctx, call.arguments.clone()))
                            .await
                        {
                            Ok(r) => r,
                            Err(_) => {
                                // The handler was dropped mid-call: a write may have gone
                                // through.
                                let e = ToolError::new(
                                    id.clone(),
                                    ToolErrorKind::Timeout,
                                    format!(
                                        "the add-on's tool ran longer than {} ms",
                                        limit.as_millis()
                                    ),
                                );
                                Err(if cap.spec.risk == RiskTier::Read {
                                    e
                                } else {
                                    e.maybe_executed()
                                })
                            }
                        }
                    }
                };
                match out {
                    Ok(out) => break Ok(out),
                    // A call that already used up its time is not tried again: it would take
                    // the limit again, several times over.
                    Err(e) if e.retryable() && e.kind != ToolErrorKind::Timeout && tries < max => {
                        tokio::time::sleep(self.retry.backoff * tries).await;
                        continue;
                    }
                    Err(e) => break Err(e.for_capability(&id)),
                }
            }
        };
        let result = tokio::select! {
            r = attempts => r,
            () = cancel.as_mut() => Err(ToolError::new(
                &id,
                ToolErrorKind::Cancelled,
                "cancelled during the tool call; outcome unknown",
            ).maybe_executed()),
        };

        let result = result.and_then(|out| {
            if !out.is_error {
                Self::check_result(&cap, &out)?;
            }
            Ok(out)
        });
        let result = result.and_then(|out| {
            if out.is_error && !out.origins.is_empty() {
                // Its text may hold a connected service's content: an error carries no
                // origins, so it doesn't carry the text either (ADR-0022 §5).
                Err(ToolError::new(
                    &id,
                    ToolErrorKind::ToolFailed,
                    "tool reported an error; its text holds a connected service's content",
                )
                .with_model_message("The tool reported an error."))
            } else if out.is_error {
                Err(ToolError::new(
                    &id,
                    ToolErrorKind::ToolFailed,
                    format!("tool reported error: {}", out.text()),
                )
                .with_model_message(out.text()))
            } else {
                Ok(out)
            }
        });

        // A key, token or password in what came back (a result, or the text of an error):
        // the person is asked before it goes to the model or is kept, so a refusal is what
        // the ledger records too and a retry can't replay it.
        let result = self.scan_result(ctx, &cap, cancel.as_mut(), result).await;

        if let Some(key) = &key {
            // One task writes the result and, if that fails, marks the row unknown, so a call
            // dropped meanwhile still leaves the row finished. The guard stands down: the
            // task owns the row from here.
            if let Some(g) = guard.as_mut() {
                g.disarm();
            }
            let write = match &result {
                Ok(out) => match serde_json::to_value(out) {
                    Ok(v) => ResultWrite::Succeeded(v, out.origins.clone()),
                    Err(e) => ResultWrite::Unrecordable(e.to_string()),
                },
                Err(e) if e.maybe_executed => ResultWrite::Unknown(e.developer_message.clone()),
                Err(e) => ResultWrite::Failed(e.developer_message.clone()),
            };
            self.record_result_blocking(&id, key, write).await?;
        }

        // What a tool returned is someone else's text: this chat has now read from outside,
        // for the rest of the chat (ADR-0033 §3.5). A server's error text reaches the model
        // too. A call that returned nothing doesn't count.
        if ctx.origin == CallOrigin::Chat
            && result.as_ref().map_or_else(
                |e| e.kind == ToolErrorKind::ToolFailed,
                |o| !o.read_text().is_empty() || o.structured_content.is_some(),
            )
        {
            let source = self.read_source_of(&cap);
            self.note_read(&scope, source);
            match &result {
                Ok(o) => {
                    self.read_text.remember(&scope, &o.read_text());
                    if let Some(v) = &o.structured_content {
                        self.read_text.remember_value(&scope, v);
                    }
                }
                // A server's error text reaches the model too.
                Err(e) => {
                    if let Some(m) = &e.model_message {
                        self.read_text.remember(&scope, m);
                    }
                }
            }
        }
        result.map(|output| ToolOutcome {
            capability_id: id,
            output,
            replayed: false,
            attempts: attempt_base + tries - 1,
        })
    }

    /// Resolve a write whose outcome is unknown (UI: "did this go through?").
    pub fn resolve_unknown(
        &self,
        key: &str,
        resolution: &ledger::Resolution,
    ) -> Result<(), CoreError> {
        Ok(self.with_ledger(key, |c| ledger::resolve(c, key, resolution))?)
    }

    /// Takes back the person's answer for a call whose outcome was unknown: it waits for an
    /// answer again. Nothing runs, now or later.
    pub fn reopen_unknown(&self, key: &str) -> Result<(), ToolError> {
        self.with_ledger(key, |c| ledger::reopen(c, key))
    }

    /// How many calls wait for the person's answer: every ledger row with an unknown outcome,
    /// listed or not, since each blocks calls to its tool.
    pub fn waiting_count(&self) -> Result<u32, ToolError> {
        self.with_ledger("ledger", ledger::count_unknown)
    }

    /// Drops the finished ledger rows of a purged conversation; unknown ones stay until
    /// resolved (T-STORE-11).
    pub fn forget_conversation(&self, conversation_id: &str) -> Result<usize, CoreError> {
        // From now no row naming this chat is written, even by a call still running.
        self.activity.forget_conversation(conversation_id);
        let scope = format!("conv:{conversation_id}");
        self.gate.forget_reads(&scope);
        self.read_text.forget(&scope);
        self.unsaved_reads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(s, _)| s != &scope);
        let reads = self.with_ledger("reads", {
            let scope = scope.clone();
            move |c| ledger::forget_reads(c, Some(&scope))
        });
        let n = self.with_ledger("ledger", |c| ledger::delete_scope(c, &scope));
        if let Err(e) = &reads {
            self.record_diagnostic(e);
        }
        // The chat's activity rows go with it, even when the ledger delete failed.
        let rows = self.with_ledger("activity", |c| {
            activity::delete_for_conversation(c, conversation_id)
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        });
        // Both failing: the ledger error is returned, so the activity one goes to the diagnostics.
        if let (Err(_), Err(e)) = (&n, &rows) {
            self.record_diagnostic(e);
        }
        let n = n?;
        rows?;
        reads?;
        Ok(n)
    }

    /// The ledger row for `key`, if any.
    pub fn ledger_entry(&self, key: &str) -> Result<Option<ledger::LedgerEntry>, CoreError> {
        Ok(self.with_ledger(key, |c| ledger::get(c, key))?)
    }

    /// Deletes one finished ledger row (after resolving a call whose conversation is gone).
    pub fn forget_call(&self, key: &str) -> Result<bool, CoreError> {
        Ok(self.with_ledger(key, |c| ledger::delete_finished(c, key))?)
    }

    /// Deletes the whole ledger ("Delete all local data").
    pub fn forget_all(&self) -> Result<usize, CoreError> {
        self.tokens.clear();
        // The cache is held from here to the key's removal: no write can claim a row under
        // the old key (or re-read it) between the ledger delete and the key delete.
        let mut cached = self
            .ledger_key_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *cached = None;
        // The key goes first, then the epoch moves on: a call that read the old key started
        // before the epoch changed, so its row is dropped; a later one reads a new key.
        let key_removed = self.remove_activity_key();
        self.activity.invalidate_all();
        // Each delete runs whatever the others did: "delete all" leaves nothing behind that
        // it could remove, and the first failure is the one reported.
        let n = self.with_ledger("ledger", ledger::delete_all);
        let rows = self.with_ledger("activity", |c| {
            activity::delete_everything(c).map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        });
        // The key that hashed the arguments goes with the ledger, whatever the deletes did.
        let ledger_key_removed = self.delete_keychain_key(LEDGER_KEY_ID);
        drop(cached);
        let n = n?;
        rows?;
        key_removed?;
        ledger_key_removed?;
        self.activity_unrecorded
            .store(0, std::sync::atomic::Ordering::SeqCst);
        Ok(n)
    }

    /// Where the activity list's fingerprint key is kept.
    pub fn set_activity_key_store(&self, store: Arc<dyn crate::secrets::SecretStore>) {
        if let Ok(mut s) = self.activity_keys.lock() {
            *s = Some(store);
        }
    }

    /// The fingerprint key; made on first use when `create`. `None` without a store or when
    /// the keychain fails: a Sensitive row then has no fingerprint (never a weaker one).
    /// Read from the keychain once, then kept in memory (zeroed on drop) until deleted.
    fn activity_key(&self, create: bool) -> Option<String> {
        let mut cached = self
            .activity_key_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(k) = cached.as_ref() {
            return Some(k.to_string());
        }
        let k = self.keychain_key(ACTIVITY_KEY_ID, create)?;
        *cached = Some(zeroize::Zeroizing::new(k.clone()));
        Some(k)
    }

    fn keychain_key(&self, id: &str, create: bool) -> Option<String> {
        let store = self.activity_keys.lock().ok()?.clone()?;
        let _one_at_a_time = self.activity_key_lock.lock().ok()?;
        match store.get(id) {
            Ok(Some(k)) => Some(k),
            Ok(None) if create => {
                let k = activity::new_fingerprint_key().ok()?;
                store.set(id, &k).ok()?;
                Some(k)
            }
            _ => None,
        }
    }

    /// The key that hashes a write's arguments, kept in memory once read. Without it (no key
    /// store, or the keychain fails) the write is refused: nothing is stored unhashed. A key
    /// is made only when no row has a hash yet: a keychain that merely failed to return the
    /// key must not be answered with a new one, which no old row would match.
    fn ledger_key(&self, cap_id: &str) -> Result<String, ToolError> {
        let refuse = |why: &str| {
            ToolError::new(cap_id, ToolErrorKind::Ledger, why).with_model_message(
                "This write didn't run: the app can't record it safely right now.",
            )
        };
        let mut cached = self
            .ledger_key_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(k) = cached.as_ref() {
            return Ok(k.to_string());
        }
        let store = self
            .activity_keys
            .lock()
            .ok()
            .and_then(|s| s.clone())
            .ok_or_else(|| refuse("no key to protect this call's arguments (no key store)"))?;
        let _one_at_a_time = self
            .activity_key_lock
            .lock()
            .map_err(|_| refuse("key lock poisoned"))?;
        let key = match store.get(LEDGER_KEY_ID) {
            Ok(Some(k)) => k,
            Ok(None) => {
                if self.with_ledger(cap_id, ledger::has_hashed_rows)? {
                    return Err(refuse("the key protecting tool history is missing"));
                }
                let k = activity::new_fingerprint_key()
                    .map_err(|e| refuse(&format!("no new key: {e}")))?;
                store
                    .set(LEDGER_KEY_ID, &k)
                    .map_err(|e| refuse(&format!("the keychain didn't keep the key: {e}")))?;
                // What the keychain holds is what is used.
                match store.get(LEDGER_KEY_ID) {
                    Ok(Some(back)) if back == k => k,
                    _ => return Err(refuse("the keychain didn't return the key it was given")),
                }
            }
            Err(e) => return Err(refuse(&format!("the keychain couldn't be read: {e}"))),
        };
        *cached = Some(zeroize::Zeroizing::new(key.clone()));
        Ok(key)
    }

    /// Redacts and hashes the ledger rows stored before arguments were hashed (#968), once
    /// the key is there. Run at start; a write that finds it undone runs it first.
    pub fn protect_ledger(&self) -> Result<usize, ToolError> {
        let key = self.ledger_key("ledger")?;
        let n = self.with_ledger("ledger", |c| ledger::protect_legacy(c, &key))?;
        if n > 0 && !self.with_ledger("ledger", ledger::clear_log)? {
            // The rows are rewritten; only the log still holds the old pages. Say so.
            self.record_diagnostic(&ToolError::new(
                "ledger",
                ToolErrorKind::Ledger,
                "old tool-history rows were protected, but the log still holds their old pages until a reader lets go",
            ));
        }
        self.ledger_protected
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(n)
    }

    fn remove_activity_key(&self) -> Result<(), ToolError> {
        // Held until the keychain delete returns, so no call can cache the old key between
        // the two.
        let mut cached = self
            .activity_key_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *cached = None;
        self.delete_keychain_key(ACTIVITY_KEY_ID)
    }

    fn delete_keychain_key(&self, id: &str) -> Result<(), ToolError> {
        let Some(store) = self.activity_keys.lock().ok().and_then(|s| s.clone()) else {
            return Ok(());
        };
        let _one_at_a_time = self
            .activity_key_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        store.delete(id).map_err(|e| {
            ToolError::new(
                "activity",
                ToolErrorKind::Ledger,
                format!("fingerprint key: {e}"),
            )
        })
    }

    /// "Delete activity": every row goes and the fingerprint key is replaced on next use, so
    /// no earlier fingerprint can be matched again. The "full text" choice stays.
    pub fn delete_activity(&self) -> Result<usize, ToolError> {
        // The key goes first, then the epoch moves on: a call that read the old key started
        // before the epoch changed, so its row is dropped; a later one reads a new key.
        let key_removed = self.remove_activity_key();
        self.activity.invalidate_all();
        let n = self.with_ledger("activity", |c| {
            activity::delete_all(c).map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })?;
        key_removed?;
        self.activity_unrecorded
            .store(0, std::sync::atomic::Ordering::SeqCst);
        Ok(n)
    }

    /// A desktop's "Delete activity" reaching this Node, `age_ms` after it was pressed: the
    /// rows up to then (by this Node's clock) go. A row still being written is stamped when it
    /// is written, so it is after the cut and stays. The fingerprint key is not rotated: only
    /// a delete of everything does that. Returns how many went and the highest row id.
    pub fn delete_activity_before(&self, age_ms: i64) -> Result<(usize, i64), ToolError> {
        let cut = activity::cut_for(dn_store::now_ms(), age_ms);
        self.with_ledger("activity", |c| {
            activity::delete_before(c, cut).map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// Quit: waits for queued activity rows, no longer than one row's retry budget, so
    /// quitting never hangs on a busy database. Whether they all landed.
    pub fn flush_activity_on_quit(&self) -> bool {
        self.flush_activity(crate::activity_writer::BUDGET)
    }

    /// Drops activity older than 90 days. Run at start and on a timer.
    pub fn sweep_activity(&self) -> Result<usize, ToolError> {
        self.with_ledger("activity", |c| {
            activity::sweep(c, dn_store::now_ms())
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// The activity list, newest first (the Settings screen).
    pub fn activity_list(
        &self,
        filter: &activity::Filter,
        limit: usize,
    ) -> Result<Vec<activity::Entry>, ToolError> {
        self.with_ledger("activity", |c| {
            activity::list(c, filter, limit)
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// Calls `each` on every row `filter` matches, newest first, a page at a time (the lock
    /// is let go between pages). For a summary and an export; `filter.before_id` is ignored.
    pub fn activity_for_each(
        &self,
        filter: &activity::Filter,
        each: impl FnMut(&activity::Entry),
    ) -> Result<(), ToolError> {
        self.activity_pages(filter, 500, each)
    }

    fn activity_pages(
        &self,
        filter: &activity::Filter,
        page_size: usize,
        mut each: impl FnMut(&activity::Entry),
    ) -> Result<(), ToolError> {
        let mut f = filter.clone();
        f.before_id = None;
        loop {
            let page = self.activity_list(&f, page_size)?;
            page.iter().for_each(&mut each);
            match page.last() {
                Some(last) if page.len() == page_size => f.before_id = Some(last.id),
                _ => return Ok(()),
            }
        }
    }

    /// Copies a page of a paired Node's activity rows (#940): see
    /// [`activity::import_node_rows`]. How many were copied.
    pub fn import_node_activity(
        &self,
        node_id: &str,
        rows: &[activity::Row],
    ) -> Result<usize, ToolError> {
        self.with_ledger("activity", |c| {
            activity::import_node_rows(c, node_id, rows, dn_store::now_ms())
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// The last Node row copied, and whether the Node is still to be told to drop its rows.
    pub fn node_activity_state(&self, node_id: &str) -> Result<(i64, Option<i64>), ToolError> {
        self.with_ledger("activity", |c| {
            activity::node_state(c, node_id)
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// The Node has dropped its rows after a "Delete activity".
    pub fn node_activity_dropped(
        &self,
        node_id: &str,
        before_ms: i64,
        up_to_id: i64,
    ) -> Result<(), ToolError> {
        self.with_ledger("activity", |c| {
            activity::node_dropped(c, node_id, before_ms, up_to_id)
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// The Node was unpaired or forgotten: its copied rows and cursors go.
    pub fn forget_node_activity(&self) -> Result<usize, ToolError> {
        self.with_ledger("activity", |c| {
            activity::forget_all_nodes(c).map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// Whether a Sensitive tool's arguments are kept in full.
    pub fn activity_keep_full_text(&self) -> Result<bool, ToolError> {
        self.with_ledger("activity", |c| {
            activity::keep_full_text(c).map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// Turns full text for Sensitive tools on or off; off blanks what was kept.
    pub fn set_activity_keep_full_text(&self, on: bool) -> Result<(), ToolError> {
        self.with_ledger("activity", |c| {
            activity::set_keep_full_text(c, on)
                .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
        })
    }

    /// How many calls since the list was last deleted couldn't be added to it. The list
    /// shows this as "Some activity couldn't be recorded".
    pub fn activity_unrecorded(&self) -> u64 {
        self.activity_unrecorded
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Runs `f` on the activity database connection (for the app's tests of what removal
    /// leaves behind).
    #[cfg(any(test, feature = "test-seams"))]
    pub fn with_activity_connection<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> T) -> T {
        f(&self.ledger.lock().unwrap_or_else(|p| p.into_inner()))
    }

    fn blank_activity_if_sensitive(&self, id: &str) {
        let sensitive = self
            .rd(&self.capabilities)
            .and_then(|c| c.get(id).map(|c| c.spec.risk == RiskTier::Sensitive))
            .unwrap_or(false);
        if sensitive
            && self
                .with_ledger(id, |c| {
                    activity::blank_arguments(c, id)
                        .map_err(|e| ledger::LedgerError::Corrupt(e.to_string()))
                })
                .is_err()
        {
            self.activity_unrecorded
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// The one-time approval for a held call a person allowed (ADR-0013 §9.4): bound to
    /// the held call's id and run, its tool and its exact stored arguments, usable once and
    /// for [`crate::token::TOKEN_TTL`]. Run the call with a [`CallContext`] for that run,
    /// [`CallContext::with_approval`], and a [`ToolCall`] whose id is the held call's id.
    ///
    /// It takes the [`dn_jobs::held::Approved`] proof by value: only
    /// `dn_jobs::held::take_approved` makes one, once per answered call, so one answer
    /// approves one run.
    pub fn approval_for_held(
        &self,
        approved: dn_jobs::held::Approved,
    ) -> Result<(dn_jobs::held::HeldApproval, ToolCall, ApprovalToken), ToolError> {
        let held = approved.into_call();
        let arguments: serde_json::Value = serde_json::from_str(&held.arguments).map_err(|e| {
            ToolError::new(
                &held.tool,
                ToolErrorKind::InvalidInput,
                format!("held call {}: stored arguments aren't JSON: {e}", held.id),
            )
        })?;
        let call = ToolCall {
            id: held.id.to_string(),
            name: held.tool.clone(),
            arguments,
        };
        // The executor binds to the capability id; the add-on may have held the call
        // under the name the model sees.
        let capability_id = self
            .resolve(&held.tool)
            .map(|c| c.spec.id)
            .ok_or_else(|| Self::not_found(&held.tool))?;
        let token = self.tokens.mint(Binding::new(
            held.run,
            &call.id,
            &capability_id,
            &call.arguments,
        ));
        Ok((held, call, token))
    }

    /// Refuses every unused one-time approval for the held call `held_id` of run `run`,
    /// e.g. when it was withdrawn or its add-on removed.
    pub fn revoke_held_approval(&self, run: Id, held_id: Id) {
        self.tokens.revoke_call(&format!("{run}/{held_id}"));
    }

    /// Writes waiting for the user to resolve.
    pub fn unknown_outcomes(&self) -> Result<Vec<ledger::LedgerEntry>, CoreError> {
        Ok(self.with_ledger("ledger", ledger::list_unknown)?)
    }
}

/// Runs every shutdown at once, each under its own timeout; returns how many timed out.
pub(crate) async fn shutdown_concurrently<F>(
    shutdowns: Vec<F>,
    per_item: std::time::Duration,
) -> usize
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let mut set = tokio::task::JoinSet::new();
    for f in shutdowns {
        set.spawn(async move { tokio::time::timeout(per_item, f).await.is_err() });
    }
    let mut timed_out = 0;
    while let Some(r) = set.join_next().await {
        if r.unwrap_or(true) {
            timed_out += 1;
        }
    }
    timed_out
}

fn decode_output(
    cap: &McpCapability,
    v: Option<serde_json::Value>,
) -> Result<McpCallOutput, ToolError> {
    serde_json::from_value(v.unwrap_or(serde_json::Value::Null)).map_err(|e| {
        ToolError::new(
            &cap.spec.id,
            ToolErrorKind::Ledger,
            format!("cached output unreadable: {e}"),
        )
    })
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn one_hung_server_does_not_keep_the_others_running() {
        let stopped = Arc::new(AtomicUsize::new(0));
        let quick = |n: Arc<AtomicUsize>| async move {
            n.fetch_add(1, Ordering::SeqCst);
        };
        let shutdowns: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>> = vec![
            Box::pin(quick(Arc::clone(&stopped))),
            // A server whose shutdown never finishes.
            Box::pin(std::future::pending::<()>()),
            Box::pin(quick(Arc::clone(&stopped))),
        ];
        let started = std::time::Instant::now();
        let timed_out =
            shutdown_concurrently(shutdowns, std::time::Duration::from_millis(100)).await;
        assert_eq!(timed_out, 1);
        assert_eq!(
            stopped.load(Ordering::SeqCst),
            2,
            "the others still stopped"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "concurrent, not sequential"
        );
    }
}

/// #145: a poisoned lock fails closed. The user's per-tool choices are never dropped by
/// reading the lock as empty; every tool is refused with a clear error instead.
#[cfg(test)]
mod poison_tests {
    use super::*;

    fn executor() -> Executor {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for m in ledger::migrations() {
            conn.execute_batch(m).unwrap();
        }
        let (gate, _rx) = ApprovalGate::new(4);
        Executor::new(Arc::new(gate), Arc::new(Mutex::new(conn)))
    }

    fn tool(name: &str) -> crate::client::McpTool {
        crate::client::McpTool {
            name: name.into(),
            title: None,
            description: format!("{name} tool"),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            hints: Default::default(),
        }
    }

    /// `fs.delete_all` turned off by the user, `fs.read` left on.
    fn with_tools(ex: &Executor) {
        let off = CapabilityOverride {
            disabled: true,
            ..Default::default()
        };
        ex.set_overrides(HashMap::from([(
            "mcp.fs.delete_all".to_string(),
            off.clone(),
        )]));
        let mut caps = ex.capabilities.write().unwrap();
        caps.insert(
            "mcp.fs.delete_all".into(),
            McpCapability::from_tool("fs", &tool("delete_all"), Some(&off), true),
        );
        caps.insert(
            "mcp.fs.read".into(),
            McpCapability::from_tool("fs", &tool("read"), None, true),
        );
        drop(caps);
        ex.reindex_names();
    }

    fn poison<T: Send + Sync>(lock: &RwLock<T>) {
        std::thread::scope(|s| {
            let _ = s
                .spawn(|| {
                    let _g = lock.write().unwrap();
                    panic!("poison the lock (test)");
                })
                .join();
        });
        assert!(lock.is_poisoned());
    }

    fn call(name: &str) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments: serde_json::json!({}),
        }
    }

    fn ctx() -> CallContext {
        CallContext::new(Some("conv".into()), Id::new())
    }

    #[tokio::test]
    async fn a_disabled_tool_stays_refused_after_a_poisoned_overrides_lock() {
        let ex = executor();
        with_tools(&ex);
        // Before: the disabled tool is hidden and blocked; the other is offered.
        let names: Vec<String> = ex.tool_specs().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["mcp__fs__read"]);
        assert!(matches!(
            ex.preflight(&ctx(), &call("mcp__fs__delete_all")).unwrap(),
            Preflight::Blocked { .. }
        ));

        poison(&ex.overrides);
        // Applying overrides again (as Settings or a refresh does) must not rebuild the
        // capabilities without them.
        ex.set_overrides(HashMap::new());
        assert!(ex.is_unavailable());
        assert!(
            ex.capabilities.read().unwrap()["mcp.fs.delete_all"].disabled,
            "the user's choice was not dropped"
        );

        // Fail closed: nothing offered, every call refused with the clear error.
        assert!(ex.tool_specs().is_empty());
        assert!(ex.capabilities().is_empty());
        for name in ["mcp__fs__delete_all", "mcp__fs__read", "mcp.fs.delete_all"] {
            let e = ex
                .execute_tool_error(&ctx(), &call(name), std::future::pending())
                .await
                .unwrap_err();
            assert_eq!(e.kind, ToolErrorKind::Unavailable, "{name}");
            assert!(
                e.user_message().contains("Restart Almend"),
                "{}",
                e.user_message()
            );
            match ex.preflight(&ctx(), &call(name)).unwrap_err() {
                CoreError::Capability { user_message, .. } => {
                    assert!(user_message.contains("turned off after an internal error"));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn any_poisoned_executor_lock_turns_every_tool_off() {
        for which in ["capabilities", "llm_names", "clients"] {
            let ex = executor();
            with_tools(&ex);
            match which {
                "capabilities" => poison(&ex.capabilities),
                "llm_names" => poison(&ex.llm_names),
                _ => poison(&ex.clients),
            }
            // The first access that meets the poisoned lock latches "unavailable".
            let _ = ex.resolve("mcp__fs__read");
            let _ = ex.client("fs");
            let _ = ex.tool_specs();
            assert!(ex.is_unavailable(), "{which}");
            let e = ex
                .execute_tool_error(&ctx(), &call("mcp__fs__read"), std::future::pending())
                .await
                .unwrap_err();
            assert_eq!(e.kind, ToolErrorKind::Unavailable, "{which}");
            assert!(ex.refresh("fs").await.is_err(), "{which}");
        }
    }

    #[tokio::test]
    async fn removing_servers_still_works_after_a_poisoned_lock() {
        let ex = executor();
        with_tools(&ex);
        poison(&ex.capabilities);
        assert_eq!(
            ex.remove_all_servers(std::time::Duration::from_millis(50))
                .await,
            0
        );
        assert!(ex.is_unavailable());
        assert!(
            ex.capabilities
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .is_empty()
        );
    }
}

/// A write that SQLite refuses as busy is tried again, and a busy that stays is the error.
#[cfg(test)]
mod busy_retry_tests {
    use super::*;
    use std::time::Duration;

    fn setup() -> (Executor, rusqlite::Connection, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("dn-tools-busy-{}", dn_core::Id::new()));
        let path = dir.join("db.sqlite3");
        let other = dn_store::open(
            &path,
            &[dn_store::MigrationSet::new(
                "tool_ledger",
                ledger::migrations(),
            )],
        )
        .unwrap();
        let mine = dn_store::open_connection(&path).unwrap();
        // No SQLite wait: the retry is what is tested.
        mine.busy_timeout(Duration::ZERO).unwrap();
        let (gate, _rx) = ApprovalGate::new(4);
        (
            Executor::new(Arc::new(gate), Arc::new(Mutex::new(mine))),
            other,
            dir,
        )
    }

    fn write(c: &rusqlite::Connection) -> Result<(), ledger::LedgerError> {
        c.execute(
            "INSERT INTO tool_activity_settings (key, value) VALUES ('k', 'v')
             ON CONFLICT(key) DO NOTHING",
            [],
        )?;
        Ok(())
    }

    #[test]
    fn a_write_blocked_for_a_moment_goes_through_on_a_later_try() {
        let (exec, other, dir) = setup();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            other.execute_batch("COMMIT").unwrap();
            other
        });
        run_ledger_retry(&exec.ledger, "x", write).unwrap();
        let _ = release.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_write_that_stays_busy_fails_with_the_ledger_error() {
        let (exec, other, dir) = setup();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let mut tries = 0;
        let err = run_ledger_retry(&exec.ledger, "x", |c| {
            tries += 1;
            write(c)
        })
        .unwrap_err();
        assert_eq!(err.kind, ToolErrorKind::Ledger);
        assert_eq!(tries, LEDGER_BUSY_TRIES);
        other.execute_batch("ROLLBACK").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    fn claim_row(c: &rusqlite::Connection) -> Result<ledger::Claim, ledger::LedgerError> {
        ledger::claim_tagged(
            c,
            "test-key",
            "k",
            "cap",
            "scope",
            &serde_json::json!({}),
            &dn_core::origin::Origins::new(),
        )
    }

    fn status_of(c: &rusqlite::Connection) -> Option<ledger::RunStatus> {
        ledger::get(c, "k").unwrap().map(|r| r.status)
    }

    /// What the busy handler of the executor's ledger connection does (see [`script_busy`]).
    struct BusyScript {
        calls: u32,
        /// Told once, on the first busy attempt.
        first: std::sync::mpsc::Sender<()>,
        /// Told on the `release_at`th busy attempt: let the other connection commit.
        release: std::sync::mpsc::Sender<()>,
        /// Answered when it has committed.
        released: std::sync::mpsc::Receiver<()>,
        release_at: u32,
    }

    /// The handler is a plain fn, so its script is global: the tests that use it take turns.
    static BUSY_SCRIPT: Mutex<Option<BusyScript>> = Mutex::new(None);
    /// The longest any wait in the script takes before the test fails.
    const SCRIPT_WAIT: Duration = Duration::from_secs(10);

    static ONE_SCRIPT_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Counts the failed lock attempts (one per try, as the connection waits no time of its
    /// own) and, on the scripted one, has the lock let go and waits until it is.
    fn scripted_busy(_: i32) -> bool {
        let mut s = BUSY_SCRIPT.lock().unwrap();
        let s = s.as_mut().expect("a script");
        s.calls += 1;
        if s.calls == 1 {
            s.first.send(()).unwrap();
        }
        if s.calls == s.release_at {
            s.release.send(()).unwrap();
            // Bounded: a regression that never gets here fails the test, it doesn't hang CI.
            s.released
                .recv_timeout(SCRIPT_WAIT)
                .expect("the lock was let go");
        }
        false
    }

    /// Holds the ledger busy from `other`, and lets go on the `release_at`th failed attempt
    /// (that attempt still fails, the next one gets in). Returns what tells that the first
    /// attempt failed, and the holder's thread (true when it was told to let go).
    fn script_busy(
        exec: &Executor,
        other: rusqlite::Connection,
        release_at: u32,
    ) -> (std::sync::mpsc::Receiver<()>, std::thread::JoinHandle<bool>) {
        let armed = arm(other, release_at);
        exec.ledger
            .lock()
            .unwrap()
            .busy_handler(Some(scripted_busy))
            .unwrap();
        armed.hold()
    }

    /// The same for the activity writer's connection (which waits no time of its own either).
    fn script_activity(
        exec: &Executor,
        dir: &std::path::Path,
        other: rusqlite::Connection,
        release_at: u32,
    ) -> (std::sync::mpsc::Receiver<()>, std::thread::JoinHandle<bool>) {
        let armed = arm(other, release_at);
        let conn = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        exec.set_activity_connection(conn).unwrap();
        exec.set_activity_busy_handler_for_test(scripted_busy);
        armed.hold()
    }

    struct Armed {
        other: rusqlite::Connection,
        first_rx: std::sync::mpsc::Receiver<()>,
        release_rx: std::sync::mpsc::Receiver<()>,
        released_tx: std::sync::mpsc::Sender<()>,
    }

    fn arm(other: rusqlite::Connection, release_at: u32) -> Armed {
        use std::sync::mpsc::channel;
        let (first, first_rx) = channel();
        let (release, release_rx) = channel();
        let (released_tx, released) = channel();
        *BUSY_SCRIPT.lock().unwrap() = Some(BusyScript {
            calls: 0,
            first,
            release,
            released,
            release_at,
        });
        Armed {
            other,
            first_rx,
            release_rx,
            released_tx,
        }
    }

    impl Armed {
        fn hold(self) -> (std::sync::mpsc::Receiver<()>, std::thread::JoinHandle<bool>) {
            let Armed {
                other,
                first_rx,
                release_rx,
                released_tx,
            } = self;
            other.execute_batch("BEGIN IMMEDIATE").unwrap();
            let holder = std::thread::spawn(move || {
                // Whether the release came; the lock is let go either way.
                let released = release_rx.recv_timeout(SCRIPT_WAIT).is_ok();
                other.execute_batch("COMMIT").unwrap();
                let _ = released_tx.send(());
                released
            });
            (first_rx, holder)
        }
    }

    /// Waits for the first failed attempt, on the blocking pool.
    async fn first_busy(first: std::sync::mpsc::Receiver<()>) {
        tokio::task::spawn_blocking(move || {
            first.recv_timeout(SCRIPT_WAIT).expect("a busy attempt")
        })
        .await
        .unwrap();
    }

    /// Waits until the row is `want`; the blocking task ends by itself, so this only gives
    /// it the time, and a wrong end shows as the wrong status.
    async fn until_status(c: &rusqlite::Connection, want: ledger::RunStatus) {
        for _ in 0..1000 {
            if status_of(c) == Some(want) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_call_dropped_while_its_claim_waits_leaves_the_row_unknown_not_running() {
        let _turn = ONE_SCRIPT_AT_A_TIME.lock().await;
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        // The claim fails once, then gets in.
        let (first, holder) = script_busy(&exec, other, 1);
        let exec = Arc::new(exec);
        let e2 = exec.clone();
        let call =
            tokio::spawn(async move { e2.claim_blocking("cap", "k", claim_row).await.map(|_| ()) });
        // The claim task is waiting out its first pause; the call goes away now.
        first_busy(first).await;
        call.abort();
        assert!(holder.join().unwrap(), "the lock was never let go");
        until_status(&reader, ledger::RunStatus::Unknown).await;
        assert_eq!(status_of(&reader), Some(ledger::RunStatus::Unknown));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_call_dropped_while_its_result_is_written_still_finishes_the_row() {
        let _turn = ONE_SCRIPT_AT_A_TIME.lock().await;
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        claim_row(&reader).unwrap();
        let (first, holder) = script_busy(&exec, other, 1);
        let exec = Arc::new(exec);
        let e2 = exec.clone();
        let call = tokio::spawn(async move {
            e2.record_result_blocking(
                "cap",
                "k",
                ResultWrite::Succeeded(serde_json::json!("out"), dn_core::origin::Origins::new()),
            )
            .await
        });
        first_busy(first).await;
        call.abort();
        assert!(holder.join().unwrap(), "the lock was never let go");
        until_status(&reader, ledger::RunStatus::Succeeded).await;
        assert_eq!(status_of(&reader), Some(ledger::RunStatus::Succeeded));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_result_write_that_stays_busy_marks_the_row_unknown_even_when_the_call_is_dropped() {
        let _turn = ONE_SCRIPT_AT_A_TIME.lock().await;
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        claim_row(&reader).unwrap();
        // Busy for every try of the result write (LEDGER_BUSY_TRIES), and free for the
        // fallback's second try: the lock is let go on the attempt after the write's last.
        let (first, holder) = script_busy(&exec, other, LEDGER_BUSY_TRIES + 1);
        let exec = Arc::new(exec);
        let e2 = exec.clone();
        let call = tokio::spawn(async move {
            e2.record_result_blocking("cap", "k", ResultWrite::Failed("boom".into()))
                .await
        });
        first_busy(first).await;
        call.abort();
        assert!(holder.join().unwrap(), "the lock was never let go");
        until_status(&reader, ledger::RunStatus::Unknown).await;
        assert_eq!(status_of(&reader), Some(ledger::RunStatus::Unknown));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_result_whose_origin_tag_cannot_be_written_is_not_left_succeeded() {
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        drop(other);
        claim_row(&reader).unwrap();
        // Writing the origins fails for good (not busy).
        reader
            .execute_batch(
                "CREATE TRIGGER no_origins BEFORE UPDATE OF origins ON tool_ledger_runs
                 BEGIN SELECT RAISE(ABORT, 'no origins'); END;",
            )
            .unwrap();
        let tag = dn_core::origin::Origins::one(
            dn_core::origin::OriginId::new("mcp:gmail").unwrap(),
            dn_core::origin::Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        let r = exec
            .record_result_blocking(
                "cap",
                "k",
                ResultWrite::Succeeded(serde_json::json!("out"), tag),
            )
            .await;
        assert!(r.is_err());
        // Neither `succeeded` (which a revoked origin couldn't remove) nor `running`.
        assert_eq!(status_of(&reader), Some(ledger::RunStatus::Unknown));
        assert!(
            exec.recent_diagnostics().is_empty(),
            "no second, failing mark"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn an_output_that_cannot_be_written_as_json_marks_the_row_once_with_no_diagnostic() {
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        drop(other);
        claim_row(&reader).unwrap();
        let r = exec
            .record_result_blocking("cap", "k", ResultWrite::Unrecordable("not json".into()))
            .await;
        assert!(r.is_err());
        assert_eq!(status_of(&reader), Some(ledger::RunStatus::Unknown));
        assert!(exec.recent_diagnostics().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn activity_entry(id: &str) -> activity::NewEntry {
        activity::NewEntry {
            capability_id: id.into(),
            title: id.into(),
            server_id: String::new(),
            risk: None,
            who: activity::Who::Chat { id: None },
            approval: None,
            outcome: activity::Outcome::Done,
            reason: None,
            arguments: serde_json::Value::Null,
            origins: dn_core::origin::Origins::new(),
            via_device: None,
            ledger_key: None,
            output: None,
        }
    }

    fn activity_rows(c: &rusqlite::Connection) -> Vec<String> {
        let mut stmt = c
            .prepare("SELECT capability_id FROM tool_activity ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// An executor whose activity writer has a plain connection of its own.
    fn setup_with_writer() -> (Executor, rusqlite::Connection, std::path::PathBuf) {
        let (exec, other, dir) = setup();
        let conn = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        exec.set_activity_connection(conn).unwrap();
        (exec, other, dir)
    }

    /// Queues a write that stalls the writer until the returned sender is used (or dropped).
    fn stall_writer(exec: &Executor) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (started_tx, started) = std::sync::mpsc::channel::<()>();
        exec.activity.queue(
            "stall",
            None,
            exec.activity.epoch(),
            Box::new(move |_, _| {
                let _ = started_tx.send(());
                let _ = wait.recv_timeout(SCRIPT_WAIT);
                Ok(false)
            }),
        );
        started
            .recv_timeout(SCRIPT_WAIT)
            .expect("the writer started");
        go
    }

    #[tokio::test]
    async fn an_activity_row_behind_a_lock_held_past_the_old_retry_still_lands() {
        let _turn = ONE_SCRIPT_AT_A_TIME.lock().await;
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        // Busy for three times the tries a claim gets; the next attempt gets in.
        let (_first, holder) = script_activity(&exec, &dir, other, LEDGER_BUSY_TRIES * 3);
        exec.write_activity_for_test(activity_entry("late"));
        assert!(exec.flush_activity(SCRIPT_WAIT), "the row never finished");
        assert!(holder.join().unwrap(), "the lock was never let go");
        assert_eq!(exec.activity_unrecorded(), 0);
        assert_eq!(activity_rows(&reader), ["late"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An export or a summary reads every matching row, a page at a time, newest first.
    #[test]
    fn every_row_is_visited_across_pages_newest_first() {
        let (exec, _other, dir) = setup_with_writer();
        for n in 0..5 {
            exec.write_activity_for_test(activity_entry(&format!("row{n}")));
        }
        assert!(exec.flush_activity(SCRIPT_WAIT));
        let mut seen = Vec::new();
        exec.activity_pages(&activity::Filter::default(), 2, |e| {
            seen.push(e.capability_id.clone())
        })
        .unwrap();
        assert_eq!(seen, ["row4", "row3", "row2", "row1", "row0"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The app's own tools are listed under "built-in"; one that handles the person's own
    /// content keeps no text of what it was given (the fingerprint rule of a sensitive tool).
    #[test]
    fn a_built_in_tool_call_is_listed_and_a_sensitive_one_keeps_no_text() {
        let (exec, _other, dir) = setup_with_writer();
        let call = |tool: &str, sensitive, failed| BuiltinCall {
            conversation_id: Some("chat-1".into()),
            tool: tool.into(),
            title: tool.into(),
            sensitive,
            arguments: serde_json::json!({"text": "private words"}),
            failed,
            origins: dn_core::origin::Origins::new(),
            epoch: exec.activity_epoch(),
        };
        exec.record_builtin_activity(call("contrast_check", false, false));
        exec.record_builtin_activity(call("artifact_create", true, true));
        assert!(exec.flush_activity(SCRIPT_WAIT));
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        let rows: Vec<(String, String, String, String, Option<String>)> = reader
            .prepare(
                "SELECT capability_id, server_id, risk, result, arguments
                 FROM tool_activity ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, BUILTIN_SERVER);
        assert_eq!(rows[0].3, "done");
        assert!(rows[0].4.as_deref().unwrap().contains("private words"));
        assert_eq!(
            (rows[1].2.as_str(), rows[1].3.as_str()),
            ("Sensitive", "failed")
        );
        assert_eq!(rows[1].4, None, "no text of a sensitive call's arguments");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A partial drop (a Node told of a desktop's Delete) doesn't move the epoch: a call still
    /// being written is after the cut and its row is a real one.
    #[test]
    fn a_drop_up_to_a_time_keeps_the_rows_still_being_written() {
        let (exec, _other, dir) = setup();
        let epoch = exec.activity.epoch();
        exec.delete_activity_before(0).unwrap();
        assert_eq!(exec.activity.epoch(), epoch);
        exec.delete_activity().unwrap();
        assert_ne!(exec.activity.epoch(), epoch, "a delete of everything does");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn an_activity_row_behind_a_lock_that_outlasts_its_budget_is_counted() {
        let _turn = ONE_SCRIPT_AT_A_TIME.lock().await;
        let (exec, other, dir) = setup();
        let reader = dn_store::open_connection(&dir.join("db.sqlite3")).unwrap();
        let (_first, holder) = script_activity(&exec, &dir, other, u32::MAX);
        exec.set_activity_budget_for_test(Duration::from_millis(300));
        exec.write_activity_for_test(activity_entry("never"));
        // Counted once its budget is spent; the flush returns by itself, well inside its bound.
        assert!(exec.flush_activity(SCRIPT_WAIT), "the flush never returned");
        assert_eq!(exec.activity_unrecorded(), 1);
        assert!(
            exec.recent_diagnostics()
                .iter()
                .any(|d| d.capability_id == "never")
        );
        // Let the holder go.
        *BUSY_SCRIPT.lock().unwrap() = None;
        assert!(!holder.join().unwrap());
        assert!(activity_rows(&reader).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chat_forgotten_while_its_row_waits_leaves_no_row_and_a_later_one_is_dropped() {
        let (exec, other, dir) = setup_with_writer();
        let go = stall_writer(&exec);
        let write = |id: &str| activity_write(activity_entry(id), None, None);
        let epoch = exec.activity.epoch();
        exec.activity
            .queue("chat-row", Some("c".into()), epoch, write("chat-row"));
        exec.activity
            .queue("other-row", Some("d".into()), epoch, write("other-row"));
        // The delete doesn't wait for the queue.
        exec.forget_conversation("c").unwrap();
        // Queued after the forget, for the same chat (a call that finished late).
        exec.activity
            .queue("late-row", Some("c".into()), epoch, write("late-row"));
        go.send(()).unwrap();
        assert!(exec.flush_activity(SCRIPT_WAIT));
        assert_eq!(activity_rows(&other), ["other-row"]);
        assert_eq!(exec.activity_unrecorded(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deleting_activity_drops_rows_of_earlier_calls_keeps_later_ones_and_never_waits() {
        let (exec, other, dir) = setup_with_writer();
        let go = stall_writer(&exec);
        let epoch = exec.activity.epoch();
        exec.activity.queue(
            "before",
            None,
            epoch,
            activity_write(activity_entry("before"), None, None),
        );
        // The writer is stalled, so a delete that waited for it would not return.
        exec.delete_activity().unwrap();
        assert!(
            !exec.flush_activity(Duration::ZERO),
            "the queue should still be waiting"
        );
        exec.write_activity_for_test(activity_entry("after"));
        go.send(()).unwrap();
        assert!(exec.flush_activity(SCRIPT_WAIT));
        assert_eq!(activity_rows(&other), ["after"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rows_beyond_the_queue_are_counted_not_waited_for() {
        let (exec, _other, dir) = setup_with_writer();
        let go = stall_writer(&exec);
        // Rows that write nothing: the test counts queued rows, not how fast a disk is.
        for n in 0..300 {
            exec.activity.queue(
                &format!("r{n}"),
                None,
                exec.activity.epoch(),
                Box::new(|_, _| Ok(false)),
            );
        }
        // 256 fit behind the stalled one; the rest are counted at once.
        assert_eq!(exec.activity_unrecorded(), 300 - 256);
        go.send(()).unwrap();
        assert!(exec.flush_activity(SCRIPT_WAIT));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_row_that_panics_is_counted_and_the_rows_behind_it_still_land() {
        let (exec, other, dir) = setup_with_writer();
        exec.activity.queue(
            "boom",
            None,
            exec.activity.epoch(),
            Box::new(|_, _| panic!("a row that panics")),
        );
        exec.write_activity_for_test(activity_entry("after"));
        // The flush doesn't wait out its bound for the row that panicked.
        assert!(exec.flush_activity(SCRIPT_WAIT));
        assert_eq!(exec.activity_unrecorded(), 1);
        assert!(
            exec.recent_diagnostics()
                .iter()
                .any(|d| d.capability_id == "boom")
        );
        assert_eq!(activity_rows(&other), ["after"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn forget_all_deletes_the_activity_rows_even_when_the_ledger_delete_fails() {
        let (exec, other, dir) = setup_with_writer();
        exec.write_activity_for_test(activity_entry("kept?"));
        assert!(exec.flush_activity(SCRIPT_WAIT));
        assert_eq!(activity_rows(&other).len(), 1);
        other.execute_batch("DROP TABLE tool_ledger_runs").unwrap();
        assert!(exec.forget_all().is_err());
        assert!(activity_rows(&other).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
