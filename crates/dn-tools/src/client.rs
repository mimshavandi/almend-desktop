//! MCP client over stdio and Streamable HTTP (T-CON-01), built on `rmcp`.
//!
//! One [`McpClient`] per configured server. It connects lazily, reconnects when the server
//! process or session has gone away, and applies connect/request timeouts. It never retries a
//! *call* on its own: whether a call may be re-sent is the executor's decision
//! ([`dn_core::capability::CapabilitySpec::retry_safe`]).

use crate::config::{McpServerConfig, McpTransport, resolve_values_async};
use crate::error::{ToolError, ToolErrorKind};
use crate::secrets::SecretStore;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{RoleClient, RunningService, ServiceError, ServiceExt};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::io::AsyncBufReadExt;
use tokio::sync::Mutex;

/// A tool as advertised by a server, decoupled from `rmcp`'s (non-exhaustive) model types.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub description: String,
    pub input_schema: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<serde_json::Value>,
    #[serde(default)]
    pub hints: ToolHints,
}

/// MCP tool annotations. These are **hints from the server**, untrusted by definition; they
/// only seed the risk tier, and the user can override (see [`crate::capability`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolHints {
    pub read_only: Option<bool>,
    pub destructive: Option<bool>,
    pub idempotent: Option<bool>,
    pub open_world: Option<bool>,
}

/// Result of `tools/call`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpCallOutput {
    /// MCP content blocks as JSON (text, image, resource…).
    pub content: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<serde_json::Value>,
    /// The tool itself reported failure (`isError: true`).
    #[serde(default)]
    pub is_error: bool,
    /// Where its content came from (ADR-0022), set only by this app: an add-on tool's
    /// result carries what its run read (Amendment A). Never read from a server's reply.
    #[serde(default, skip_serializing_if = "dn_core::origin::Origins::is_empty")]
    pub origins: dn_core::origin::Origins,
}

impl McpCallOutput {
    /// Everything a server wrote as text, to match against later: the text blocks and the text
    /// of embedded resources.
    pub fn read_text(&self) -> String {
        self.content
            .as_array()
            .map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|b| {
                        b.get("text")
                            .or_else(|| b.get("resource").and_then(|r| r.get("text")))
                            .and_then(|t| t.as_str())
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    /// Concatenated text blocks; handy for errors and for models that only take text.
    pub fn text(&self) -> String {
        self.content
            .as_array()
            .map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnectionStatus {
    Disconnected,
    Connected,
    /// Remote server wants OAuth (or the stored token was rejected).
    NeedsAuth,
    /// A sandboxed server needs the internet, and the sandbox needs the person's permission
    /// for its network on this system ([`ToolErrorKind::NeedsSandboxPermission`]).
    NeedsSandboxPermission,
    Failed {
        developer_message: String,
    },
}

/// Supplies an OAuth-authorised HTTP client for remote servers (implemented in [`crate::oauth`]).
pub trait HttpAuthProvider: Send + Sync {
    /// Returns a ready `AuthorizationManager`, or `AuthRequired` when the user must sign in.
    fn authorization_manager(
        &self,
        config: &McpServerConfig,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<rmcp::transport::auth::AuthorizationManager, ToolError>,
                > + Send
                + '_,
        >,
    >;
}

type Service = RunningService<RoleClient, Notifications>;

/// Called with the server id when a server sends `notifications/tools/list_changed` (#178).
pub type ToolsChangedSink = Arc<dyn Fn(&str) + Send + Sync>;

/// The client side of a server's notifications. Only `tools/list_changed` is acted on: it
/// is forwarded to the executor, which marks the server's tools stale at once.
#[derive(Clone)]
pub(crate) struct Notifications {
    server_id: String,
    sink: Arc<StdMutex<Option<ToolsChangedSink>>>,
}

impl rmcp::ClientHandler for Notifications {
    fn on_tool_list_changed(
        &self,
        _context: rmcp::service::NotificationContext<RoleClient>,
    ) -> impl std::future::Future<Output = ()> + Send + '_ {
        // A poisoned lock still holds a valid sink: a change must never go unnoticed.
        let sink = self.sink.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(f) = sink {
            f(&self.server_id);
        }
        std::future::ready(())
    }
}

use crate::config::StdioSandbox;

/// The largest file a sandboxed server can write (`RLIMIT_FSIZE`).
const SANDBOX_FILE_CAP: u64 = 100 * 1024 * 1024;
/// How long a sandboxed server's launcher gets to hand over its network (Linux).
#[cfg(target_os = "linux")]
const HANDOFF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Owns a stdio server's process. The child leads its own process group (Unix) or job object
/// (Windows), so terminating it also stops grandchildren (e.g. the node process an `npx`
/// launcher starts).
struct ChildGuard {
    child: Option<Box<dyn process_wrap::tokio::ChildWrapper>>,
}

impl ChildGuard {
    /// The child's exit code, if it has already exited.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn exit_code(&mut self) -> Option<i32> {
        self.child
            .as_mut()
            .and_then(|c| c.try_wait().ok().flatten())
            .and_then(|s| s.code())
    }

    /// Ask the group to exit (SIGTERM on Unix), then kill whatever is left.
    async fn terminate(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        #[cfg(unix)]
        {
            const SIGTERM: i32 = 15;
            let _ = child.signal(SIGTERM);
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await;
        }
        // Kills the whole group/job, including members still running after the leader exited.
        let _ = child.start_kill();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await;
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
        }
    }
}

/// A live connection: the rmcp service plus, for stdio, the server process.
struct Conn {
    service: Service,
    child: Option<ChildGuard>,
    /// A sandboxed server's egress proxy: it lives exactly as long as this connection, and
    /// each new connection starts its own before the server does (ADR-0021 A3).
    _proxy: Option<dn_sandbox::egress::EgressProxy>,
    /// Stops the server when it passes its memory limit; ends with the connection.
    _memory_watch: Option<AbortOnDrop>,
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl AbortOnDrop {
    /// Lets the watch finish what it was doing (up to `wait`), instead of ending it: when the
    /// handshake fails because the program was stopped for its memory, the watch is the one
    /// that knows, and it says so only once it has looked (#1426).
    async fn settle(mut self, wait: std::time::Duration) {
        let _ = tokio::time::timeout(wait, &mut self.0).await;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// How often a local server's memory is checked.
const MEMORY_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a failed handshake waits for the memory watch to say whether it stopped the program.
const MEMORY_SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

impl Conn {
    async fn close(mut self) {
        // Closing the session closes the child's stdin (MCP stdio shutdown), then the group
        // is terminated.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), self.service.close()).await;
        if let Some(mut c) = self.child.take() {
            c.terminate().await;
        }
    }
}

const STDERR_TAIL_LINES: usize = 40;
/// Lines / characters of stderr included in developer messages.
const STDERR_MESSAGE_LINES: usize = 10;
const STDERR_LINE_CHARS: usize = 300;

/// Environment variables a stdio child inherits from us; everything else is cleared so provider
/// keys and other app secrets in our environment never reach servers.
const INHERITED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "TMPDIR",
    // Windows: needed by most runtimes (node/npx, python) to start at all.
    "SystemRoot",
    "windir",
    "APPDATA",
    "LOCALAPPDATA",
    "USERPROFILE",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
];

/// The inherited part of a stdio child's environment (see [`INHERITED_ENV`], plus `LC_*`).
pub fn inherited_env() -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    std::env::vars_os()
        .filter(|(k, _)| {
            k.to_str().is_some_and(|k| {
                INHERITED_ENV.iter().any(|a| a.eq_ignore_ascii_case(k)) || k.starts_with("LC_")
            })
        })
        .collect()
}

pub struct McpClient {
    config: McpServerConfig,
    secrets: Arc<dyn SecretStore>,
    auth: Option<Arc<dyn HttpAuthProvider>>,
    service: Mutex<Option<Conn>>,
    status: StdMutex<ConnectionStatus>,
    stderr_tail: Arc<StdMutex<VecDeque<String>>>,
    /// Why the program was stopped for its memory: the server doesn't start again until the
    /// person edits it (a new client).
    memory_stopped: Arc<StdMutex<Option<String>>>,
    /// Secret values resolved for this server, scrubbed from diagnostics.
    secret_values: StdMutex<Vec<String>>,
    /// Set once a connect has resolved this server's secrets (the list is complete).
    secrets_known: std::sync::atomic::AtomicBool,
    connects: std::sync::atomic::AtomicU32,
    /// Where `tools/list_changed` goes (set by the executor when the server is added).
    tools_changed: Arc<StdMutex<Option<ToolsChangedSink>>>,
    /// The OS sandbox, and the folder its servers' state folders go under
    /// (`<root>/<server id>/`). Without it, a sandboxed server doesn't start.
    sandbox: Option<(Arc<dn_sandbox::Sandbox>, std::path::PathBuf)>,
}

impl std::fmt::Debug for McpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClient")
            .field("server_id", &self.config.id)
            .field("status", &self.status())
            .finish()
    }
}

impl McpClient {
    pub fn new(config: McpServerConfig, secrets: Arc<dyn SecretStore>) -> Result<Self, ToolError> {
        config.validate()?;
        Ok(Self {
            config,
            secrets,
            auth: None,
            service: Mutex::new(None),
            status: StdMutex::new(ConnectionStatus::Disconnected),
            stderr_tail: Arc::new(StdMutex::new(VecDeque::new())),
            memory_stopped: Arc::new(StdMutex::new(None)),
            secret_values: StdMutex::new(Vec::new()),
            secrets_known: std::sync::atomic::AtomicBool::new(false),
            connects: std::sync::atomic::AtomicU32::new(0),
            tools_changed: Arc::new(StdMutex::new(None)),
            sandbox: None,
        })
    }

    /// Runs [`StdioSandbox::Sandboxed`] servers in `sandbox`, each with its state folder
    /// under `state_root`.
    pub fn with_sandbox(
        mut self,
        sandbox: Arc<dn_sandbox::Sandbox>,
        state_root: std::path::PathBuf,
    ) -> Self {
        self.sandbox = Some((sandbox, state_root));
        self
    }

    /// Where this server's `tools/list_changed` notifications go.
    pub(crate) fn set_tools_changed(&self, sink: ToolsChangedSink) {
        *self.tools_changed.lock().unwrap_or_else(|p| p.into_inner()) = Some(sink);
    }

    fn notifications(&self) -> Notifications {
        Notifications {
            server_id: self.config.id.clone(),
            sink: Arc::clone(&self.tools_changed),
        }
    }

    /// Use OAuth for a Streamable HTTP server that has `oauth` settings.
    pub fn with_auth(mut self, auth: Arc<dyn HttpAuthProvider>) -> Self {
        self.auth = Some(auth);
        self
    }

    pub fn server_id(&self) -> &str {
        &self.config.id
    }

    pub fn config(&self) -> &McpServerConfig {
        &self.config
    }

    pub fn status(&self) -> ConnectionStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(ConnectionStatus::Disconnected)
    }

    /// How many times a connection has been (re)established. Useful for diagnostics/tests.
    pub fn connect_count(&self) -> u32 {
        self.connects.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Stops a local server, and what it started, if it passes the memory limit the person
    /// set (1 GB unless changed). Starts as soon as the program does. When it stops the
    /// program, or can't measure it, it is said in the diagnostics and the server stays
    /// stopped until the person changes it: it isn't started again in a loop.
    fn watch_memory(&self, pid: u32, mut watch: dn_sandbox::MemoryWatch) -> AbortOnDrop {
        let limit = self.config.memory_limit_mb.saturating_mul(1024 * 1024);
        let (tail, stopped, mb) = (
            self.stderr_tail.clone(),
            self.memory_stopped.clone(),
            self.config.memory_limit_mb,
        );
        let task = tokio::spawn(async move {
            loop {
                let (back, checked) = tokio::task::spawn_blocking(move || {
                    let c = watch.check(limit);
                    (watch, c)
                })
                .await
                .map(|(w, c)| (Some(w), c))
                .unwrap_or_else(|e| {
                    // The check itself failed: the program is stopped, never left unwatched.
                    dn_sandbox::stop_process_tree(pid);
                    (None, dn_sandbox::MemoryCheck::Unmeasurable(e.to_string()))
                });
                let why = match checked {
                    dn_sandbox::MemoryCheck::Within => {
                        watch = back.expect("a check that ran returns its watch");
                        tokio::time::sleep(MEMORY_POLL).await;
                        continue;
                    }
                    // The program has ended: nothing left to watch.
                    dn_sandbox::MemoryCheck::Gone => break,
                    dn_sandbox::MemoryCheck::Stopped(used) => format!(
                        "It was stopped: it used {} MB, more than its limit of {mb} MB. Raise the limit in Edit if it needs more.",
                        used / (1024 * 1024)
                    ),
                    dn_sandbox::MemoryCheck::LimitReached => format!(
                        "It was stopped: it used its memory limit of {mb} MB. Raise the limit in Edit if it needs more."
                    ),
                    dn_sandbox::MemoryCheck::Unmeasurable(e) => format!(
                        "It was stopped: its memory could not be checked ({e}), so the {mb} MB limit could not be kept. Edit it to start it again."
                    ),
                };
                if let Ok(mut t) = tail.lock() {
                    t.push_back(format!("[Almend] {why}"));
                }
                if let Ok(mut m) = stopped.lock() {
                    *m = Some(why);
                }
                break;
            }
        });
        AbortOnDrop(task)
    }

    /// Last stderr lines of a stdio server (for developer messages; may contain paths).
    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr_tail
            .lock()
            .map(|t| t.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Short, secret-scrubbed stderr excerpt for developer messages.
    /// Whether the launcher refused because user namespaces are restricted: a stderr line
    /// that starts with its refusal prefix and names that reason. stderr is read on its own
    /// task, so this waits a moment for the line to arrive.
    #[cfg(target_os = "linux")]
    async fn launcher_refused_userns(&self) -> bool {
        use dn_sandbox::spec::{REFUSED_PREFIX, REFUSED_USERNS};
        for _ in 0..20 {
            let found = self.stderr_tail().iter().any(|l| {
                l.strip_prefix(REFUSED_PREFIX)
                    .is_some_and(|rest| rest.starts_with(REFUSED_USERNS))
            });
            if found {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        false
    }

    /// `v` with this server's secret values replaced (what the activity list keeps). `None`
    /// before the first connect resolved them: nothing is kept then (fails closed).
    pub(crate) fn scrub_value(&self, mut v: serde_json::Value) -> Option<serde_json::Value> {
        if !self.secrets_known.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let secrets = self
            .secret_values
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        scrub_secrets(&mut v, &secrets);
        Some(v)
    }

    fn scrub_error(&self, mut e: ToolError) -> ToolError {
        let secrets = self
            .secret_values
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        e.developer_message = scrub_text(&e.developer_message, &secrets);
        e.model_message = e.model_message.map(|m| scrub_text(&m, &secrets));
        e.person_message = e.person_message.map(|m| scrub_text(&m, &secrets));
        e
    }

    fn diagnostic_tail(&self) -> String {
        let secrets = self
            .secret_values
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default();
        let tail = self.stderr_tail();
        let start = tail.len().saturating_sub(STDERR_MESSAGE_LINES);
        tail[start..]
            .iter()
            .map(|l| {
                let mut l = l.clone();
                for s in secrets.iter().filter(|s| !s.is_empty()) {
                    l = l.replace(s.as_str(), "[redacted]");
                }
                if l.chars().count() > STDERR_LINE_CHARS {
                    l = l.chars().take(STDERR_LINE_CHARS).collect::<String>() + "…";
                }
                l
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn remember_secrets(
        &self,
        refs: &std::collections::BTreeMap<String, crate::config::ValueRef>,
        resolved: &[(String, String)],
    ) {
        // Replace, not extend: each (re)connect resolves the full set again.
        if let Ok(mut v) = self.secret_values.lock() {
            *v = resolved
                .iter()
                .filter(|(name, _)| {
                    matches!(refs.get(name), Some(crate::config::ValueRef::Secret { .. }))
                })
                .flat_map(|(_, value)| {
                    // A header holds the whole value, "Bearer <token>"; a server's reply
                    // may quote the bare token.
                    let bare = without_scheme(value).map(str::to_owned);
                    [Some(value.clone()), bare]
                })
                .flatten()
                .collect();
            // Only now: a reader that sees `secrets_known` finds the whole list (a poisoned
            // lock leaves it unset, so nothing is kept).
            self.secrets_known
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn set_status(&self, s: ConnectionStatus) {
        if let Ok(mut g) = self.status.lock() {
            *g = s;
        }
    }

    fn err(&self, kind: ToolErrorKind, msg: impl Into<String>) -> ToolError {
        ToolError::new(format!("mcp.{}", self.config.id), kind, msg)
    }

    /// Connect if not connected (or if the previous connection died).
    pub async fn connect(&self) -> Result<(), ToolError> {
        let stopped = self.memory_stopped.lock().ok().and_then(|m| m.clone());
        if let Some(why) = stopped {
            return Err(self.err(ToolErrorKind::Connection, why));
        }
        let mut guard = self.service.lock().await;
        if let Some(s) = guard.as_ref()
            && !s.service.is_closed()
        {
            return Ok(());
        }
        if let Some(old) = guard.take() {
            old.close().await;
        }
        match tokio::time::timeout(self.config.connect_timeout(), self.open()).await {
            Ok(Ok(service)) => {
                *guard = Some(service);
                self.connects
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.set_status(ConnectionStatus::Connected);
                Ok(())
            }
            Ok(Err(e)) => {
                self.set_status(match e.kind {
                    ToolErrorKind::AuthRequired => ConnectionStatus::NeedsAuth,
                    ToolErrorKind::NeedsSandboxPermission => {
                        ConnectionStatus::NeedsSandboxPermission
                    }
                    _ => ConnectionStatus::Failed {
                        developer_message: e.developer_message.clone(),
                    },
                });
                Err(e)
            }
            Err(_) => {
                let e = self.err(
                    ToolErrorKind::Timeout,
                    format!(
                        "connect/initialize did not finish within {:?}",
                        self.config.connect_timeout()
                    ),
                );
                self.set_status(ConnectionStatus::Failed {
                    developer_message: e.developer_message.clone(),
                });
                Err(e)
            }
        }
    }

    /// A sandboxed server's egress proxy while it's connected: its address and how many
    /// connections it refused (for the server's row).
    pub async fn egress_proxy(&self) -> Option<(std::net::SocketAddr, u64)> {
        let guard = self.service.lock().await;
        guard
            .as_ref()
            .and_then(|c| c._proxy.as_ref())
            .map(|p| (p.addr(), p.refused()))
    }

    /// The connections a sandboxed server's egress proxy refused, oldest first (for the
    /// row's details). Empty when the server isn't connected or doesn't run in the sandbox.
    pub async fn egress_refusals(&self) -> Vec<dn_sandbox::egress::Refusal> {
        let guard = self.service.lock().await;
        guard
            .as_ref()
            .and_then(|c| c._proxy.as_ref())
            .map(|p| p.refusals())
            .unwrap_or_default()
    }

    /// Drop the current connection (kills a stdio child) and connect again.
    pub async fn restart(&self) -> Result<(), ToolError> {
        self.shutdown().await;
        self.connect().await
    }

    pub async fn shutdown(&self) {
        let mut guard = self.service.lock().await;
        if let Some(s) = guard.take() {
            s.close().await;
        }
        self.set_status(ConnectionStatus::Disconnected);
    }

    /// The command for a sandboxed stdio server (ADR-0021 Amendment A): its egress proxy
    /// first, when it has allowed hosts, then the launcher. Secrets go only in its
    /// environment, never in its arguments, so they don't show in process listings. No
    /// sandbox here, or one that can't be set up: it doesn't start, and says why.
    async fn sandboxed(
        &self,
        command: &str,
        args: &[String],
        cwd: &Option<String>,
        s: &crate::config::SandboxSettings,
        env: Vec<(String, String)>,
    ) -> Result<
        (
            tokio::process::Command,
            Option<dn_sandbox::egress::EgressProxy>,
            Option<dn_sandbox::NetHandoff>,
        ),
        ToolError,
    > {
        let unavailable = |m: String| self.err(ToolErrorKind::Connection, m);
        let Some((sandbox, root)) = &self.sandbox else {
            return Err(unavailable(
                "this server runs in the sandbox, which isn't available in this app".into(),
            ));
        };
        let proxy = if s.allow.is_empty() {
            None
        } else {
            let allow = dn_sandbox::egress::AllowList::parse(&s.allow)
                .map_err(|e| self.err(ToolErrorKind::Config, format!("allowed hosts: {e}")))?;
            Some(
                dn_sandbox::egress::EgressProxy::start(allow)
                    .await
                    .map_err(|e| unavailable(format!("couldn't start its network proxy: {e}")))?,
            )
        };
        let program = std::path::PathBuf::from(command);
        let package_dir = match cwd {
            Some(c) => std::path::PathBuf::from(c),
            None => match program.parent() {
                // Never `/`: that would let it read the whole disk.
                Some(p) if p.parent().is_some() => p.to_path_buf(),
                _ => {
                    return Err(self.err(
                        ToolErrorKind::Config,
                        "a sandboxed server's command must be inside a folder it may read",
                    ));
                }
            },
        };
        let spec = dn_sandbox::ServiceSpec {
            name: self.config.id.clone(),
            runtime: dn_sandbox::Runtime {
                program,
                executables: s.executables.clone(),
                read_dirs: s.read.clone(),
            },
            package_dir,
            state_dir: root.join(&self.config.id),
            args: args.to_vec(),
            env,
            proxy_port: proxy.as_ref().map(|p| p.addr().port()),
            file_size_cap: SANDBOX_FILE_CAP,
        };
        let sc = sandbox
            .service_command(&spec)
            .map_err(|e| unavailable(format!("can't run sandboxed: {e}")))?;
        Ok((tokio::process::Command::from(sc.command), proxy, sc.handoff))
    }

    /// Takes the listener a sandboxed server's launcher hands over (Linux) and serves it
    /// with this server's egress proxy. Fails closed: no listener, no network.
    #[cfg(target_os = "linux")]
    async fn attach_network(
        &self,
        handoff: dn_sandbox::NetHandoff,
        pid: Option<u32>,
        proxy: Option<&dn_sandbox::egress::EgressProxy>,
    ) -> Result<(), String> {
        let (Some(pid), Some(proxy)) = (pid, proxy) else {
            return Err("its network couldn't be set up".into());
        };
        let listener = tokio::task::spawn_blocking(move || handoff.receive(pid, HANDOFF_TIMEOUT))
            .await
            .map_err(|e| format!("its network couldn't be set up: {e}"))?
            .map_err(|e| e.to_string())?;
        proxy
            .attach(listener)
            .map_err(|e| format!("its network couldn't be set up: {e}"))
    }

    async fn open(&self) -> Result<Conn, ToolError> {
        match &self.config.transport {
            McpTransport::Stdio {
                command,
                args,
                env,
                cwd,
                sandbox,
            } => {
                let prefix = format!("mcp.{}", self.config.id);
                let resolved = resolve_values_async(&prefix, env, &self.secrets).await?;
                self.remember_secrets(env, &resolved);
                let (mut cmd, proxy, handoff) = match sandbox {
                    StdioSandbox::Sandboxed(s) => {
                        self.sandboxed(command, args, cwd, s, resolved).await?
                    }
                    StdioSandbox::Missing => {
                        return Err(self.err(
                            ToolErrorKind::NeedsSandboxChoice,
                            format!(
                                "Choose whether {} runs in the sandbox or with your full \
                                 access before it can start.",
                                self.config
                                    .display_name
                                    .as_deref()
                                    .unwrap_or(&self.config.id)
                            ),
                        ));
                    }
                    StdioSandbox::Unsandboxed => {
                        let mut cmd = tokio::process::Command::new(command);
                        cmd.env_clear()
                            .envs(inherited_env())
                            .args(args)
                            .envs(resolved);
                        if let Some(cwd) = cwd {
                            cmd.current_dir(cwd);
                        }
                        (cmd, None, None)
                    }
                };
                cmd.stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped());
                let mut wrapped = process_wrap::tokio::CommandWrap::from(cmd);
                // A sandboxed server's launcher starts its own session (`setsid`), which a
                // process-group leader can't, and the sandbox forbids new processes, so the
                // one process is all there is to stop.
                #[cfg(unix)]
                if !matches!(sandbox, StdioSandbox::Sandboxed(_)) {
                    wrapped.wrap(process_wrap::tokio::ProcessGroup::leader());
                }
                #[cfg(windows)]
                wrapped.wrap(process_wrap::tokio::JobObject);
                let mut child = wrapped.spawn().map_err(|e| {
                    self.err(
                        ToolErrorKind::Connection,
                        format!("failed to spawn `{command}`: {e}"),
                    )
                })?;
                let stdin = child.stdin().take();
                let stdout = child.stdout().take();
                let stderr = child.stderr().take();
                let pid = child.id();
                let mut guard = ChildGuard { child: Some(child) };
                // Without a process id the memory limit can't be kept: it doesn't run.
                let Some(watched) = pid else {
                    guard.terminate().await;
                    return Err(self.err(
                        ToolErrorKind::Connection,
                        "the program has no process id, so its memory limit can't be kept",
                    ));
                };
                let memory_watch = self.watch_memory(watched, memory_watch_for(watched, sandbox));
                let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
                    guard.terminate().await;
                    return Err(self.err(ToolErrorKind::Connection, "child stdio not piped"));
                };
                if let Some(stderr) = stderr {
                    let tail = self.stderr_tail.clone();
                    tokio::spawn(async move {
                        let mut lines = tokio::io::BufReader::new(stderr).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            if let Ok(mut t) = tail.lock() {
                                if t.len() == STDERR_TAIL_LINES {
                                    t.pop_front();
                                }
                                t.push_back(line.chars().take(4 * STDERR_LINE_CHARS).collect());
                            }
                        }
                    });
                }
                // Linux, a server with a network: its launcher hands over the listener it
                // bound in the server's own namespace, and this server's proxy serves it. The
                // child is held (not reaped) until then, so the pid `receive` checks the
                // sender against can't be reused.
                #[cfg(not(target_os = "linux"))]
                let _ = (handoff, pid);
                #[cfg(target_os = "linux")]
                if let Some(handoff) = handoff
                    && let Err(e) = self.attach_network(handoff, pid, proxy.as_ref()).await
                {
                    // The launcher's refusal when this system restricts user namespaces: the
                    // person's permission is needed, not a repair. Only the launcher's own
                    // refusal counts (its exit code and its prefixed line), never text a
                    // server could print.
                    let refused = guard.exit_code() == Some(dn_sandbox::spec::REFUSED_EXIT);
                    let userns = refused && self.launcher_refused_userns().await;
                    guard.terminate().await;
                    let tail = self.diagnostic_tail();
                    let kind = if userns {
                        ToolErrorKind::NeedsSandboxPermission
                    } else {
                        ToolErrorKind::Connection
                    };
                    return Err(self.err(kind, format!("{e}; stderr: {tail}")));
                }
                match self
                    .notifications()
                    .serve(stdio_transport(stdout, stdin, MAX_STDIO_LINE))
                    .await
                {
                    // No version floor on stdio: the program is one the person chose and runs
                    // here, and a floor would only stop servers still on 2024-11-05.
                    Ok(service) => Ok(Conn {
                        service,
                        child: Some(guard),
                        _proxy: proxy,
                        _memory_watch: Some(memory_watch),
                    }),
                    Err(e) => {
                        guard.terminate().await;
                        // A program stopped for its memory (or by the OS at its limit) ends the
                        // handshake before the watch has said so: it is given a moment to, so the
                        // error names the real reason, and the server stays stopped.
                        memory_watch.settle(MEMORY_SETTLE).await;
                        let stopped = self.memory_stopped.lock().ok().and_then(|m| m.clone());
                        let tail = self.diagnostic_tail();
                        Err(self.err(
                            ToolErrorKind::Connection,
                            match stopped {
                                Some(why) => {
                                    format!("{why} (initialize failed: {e}; stderr: {tail})")
                                }
                                None => format!("initialize failed: {e}; stderr: {tail}"),
                            },
                        ))
                    }
                }
            }
            McpTransport::StreamableHttp {
                url,
                headers,
                oauth,
            } => {
                use rmcp::transport::StreamableHttpClientTransport;
                use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
                let prefix = format!("mcp.{}", self.config.id);
                let mut custom = HashMap::new();
                let resolved = resolve_values_async(&prefix, headers, &self.secrets).await?;
                self.remember_secrets(headers, &resolved);
                for (name, value) in resolved {
                    let n = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                        .map_err(|e| self.err(ToolErrorKind::Config, format!("header: {e}")))?;
                    let mut v = reqwest::header::HeaderValue::from_str(&value)
                        .map_err(|e| self.err(ToolErrorKind::Config, format!("header: {e}")))?;
                    v.set_sensitive(true);
                    custom.insert(n, v);
                }
                let cfg = StreamableHttpClientTransportConfig::with_uri(url.as_str())
                    .custom_headers(custom);
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|e| self.err(ToolErrorKind::Config, e.to_string()))?;
                let result = if oauth.is_some() {
                    let auth = self.auth.as_ref().ok_or_else(|| {
                        self.err(
                            ToolErrorKind::Config,
                            "server has oauth settings but no auth provider was given",
                        )
                    })?;
                    let manager = auth.authorization_manager(&self.config).await?;
                    let client = rmcp::transport::auth::AuthClient::new(http, manager);
                    self.notifications()
                        .serve(StreamableHttpClientTransport::with_client(client, cfg))
                        .await
                } else {
                    self.notifications()
                        .serve(StreamableHttpClientTransport::with_client(http, cfg))
                        .await
                };
                let service = result.map_err(|e| {
                    if e.is_authorization_required() {
                        self.err(
                            ToolErrorKind::AuthRequired,
                            format!("server requires authorization: {e}"),
                        )
                    } else {
                        self.err(ToolErrorKind::Connection, format!("initialize failed: {e}"))
                    }
                })?;
                if let Some(why) = protocol_too_old(&service) {
                    return Err(self.err(ToolErrorKind::Connection, why));
                }
                Ok(Conn {
                    service,
                    child: None,
                    _memory_watch: None,
                    _proxy: None,
                })
            }
        }
    }

    async fn peer(&self) -> Result<rmcp::Peer<RoleClient>, ToolError> {
        self.connect().await?;
        let guard = self.service.lock().await;
        guard
            .as_ref()
            .map(|s| s.service.peer().clone())
            .ok_or_else(|| self.err(ToolErrorKind::Connection, "not connected"))
    }

    fn map_service_error(&self, e: ServiceError) -> ToolError {
        if e.auth_challenge().is_some() {
            self.set_status(ConnectionStatus::NeedsAuth);
            return self.err(ToolErrorKind::AuthRequired, e.to_string());
        }
        match e {
            ServiceError::McpError(data) => self.err(
                ToolErrorKind::ToolFailed,
                format!("server error {}: {}", data.code.0, data.message),
            ),
            ServiceError::Timeout { .. } => self.err(ToolErrorKind::Timeout, e.to_string()),
            ServiceError::TransportClosed | ServiceError::TransportSend(_) => {
                self.set_status(ConnectionStatus::Disconnected);
                let tail = self.diagnostic_tail();
                self.err(
                    ToolErrorKind::Connection,
                    format!("{e}; stderr tail: {tail}"),
                )
            }
            other => self.err(ToolErrorKind::Connection, other.to_string()),
        }
    }

    async fn with_timeout<T>(
        &self,
        what: &str,
        fut: impl std::future::Future<Output = Result<T, ServiceError>>,
    ) -> Result<T, ToolError> {
        match tokio::time::timeout(self.config.request_timeout(), fut).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                let dead = matches!(
                    e,
                    ServiceError::TransportClosed | ServiceError::TransportSend(_)
                );
                let err = self.map_service_error(e);
                if dead {
                    // The process/session is gone even if rmcp hasn't noticed yet: drop it so
                    // the next request reconnects (restart handling).
                    let dead = self.service.lock().await.take();
                    if let Some(s) = dead {
                        s.close().await;
                    }
                }
                Err(err)
            }
            Err(_) => Err(self.err(
                ToolErrorKind::Timeout,
                format!(
                    "{what} did not answer within {:?}",
                    self.config.request_timeout()
                ),
            )),
        }
    }

    pub async fn list_tools(&self) -> Result<Vec<McpTool>, ToolError> {
        let peer = self.peer().await?;
        let tools = self
            .with_timeout("tools/list", peer.list_all_tools())
            .await?;
        tools
            .into_iter()
            .map(|t| {
                let v = serde_json::to_value(&t)
                    .map_err(|e| self.err(ToolErrorKind::ToolFailed, e.to_string()))?;
                Ok(tool_from_json(&v))
            })
            .collect()
    }

    /// Call a tool once. Does not retry.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<McpCallOutput, ToolError> {
        let peer = self.peer().await?;
        let args = match arguments {
            serde_json::Value::Object(m) => Some(m),
            serde_json::Value::Null => None,
            other => {
                return Err(self.err(
                    ToolErrorKind::InvalidInput,
                    format!("tool arguments must be a JSON object, got {other}"),
                ));
            }
        };
        let mut params = CallToolRequestParams::new(name.to_owned());
        params.arguments = args;
        let result = self
            .with_timeout("tools/call", peer.call_tool(params))
            .await
            .map_err(|e| {
                // The request was handed to the transport: a timeout or a dropped connection
                // doesn't tell us whether the server acted on it.
                let e = if matches!(e.kind, ToolErrorKind::Timeout | ToolErrorKind::Connection) {
                    e.maybe_executed()
                } else {
                    e
                };
                // An error the server words may quote the secret too.
                self.scrub_error(e)
            })?;
        let mut v = serde_json::to_value(&result)
            .map_err(|e| self.err(ToolErrorKind::ToolFailed, e.to_string()))?;
        // A server that echoes back a secret it was given (a token in its environment or a
        // header) doesn't get it into the model's context, the chat history or the ledger.
        let secrets = self
            .secret_values
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        scrub_secrets(&mut v, &secrets);
        Ok(McpCallOutput {
            content: v
                .get("content")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
            structured_content: v.get("structuredContent").cloned(),
            is_error: v.get("isError").and_then(|b| b.as_bool()).unwrap_or(false),
            origins: Default::default(),
        })
    }
}

/// The value after a leading `Bearer ` or `Token ` (any case), when there is one.
fn without_scheme(value: &str) -> Option<&str> {
    let (scheme, rest) = value.split_once(' ')?;
    (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("token"))
        .then_some(rest.trim())
        .filter(|r| !r.is_empty())
}

/// Secret values shorter than this aren't scrubbed: replacing a short value would mangle
/// ordinary text and hide nothing that guessing couldn't find.
const MIN_SCRUBBED_SECRET: usize = 8;

/// Replaces every occurrence of each secret in every string of `v` (object keys too) with
/// `[redacted]`.
fn scrub_text(text: &str, secrets: &[String]) -> String {
    let mut v = serde_json::Value::String(text.to_owned());
    scrub_secrets(&mut v, secrets);
    match v {
        serde_json::Value::String(s) => s,
        _ => unreachable!("a string stays a string"),
    }
}

fn scrub_secrets(v: &mut serde_json::Value, secrets: &[String]) {
    let mut secrets: Vec<&str> = secrets
        .iter()
        .map(String::as_str)
        .filter(|s| s.chars().count() >= MIN_SCRUBBED_SECRET)
        .collect();
    // Longest first: a secret that contains another is replaced whole.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    if secrets.is_empty() {
        return;
    }
    scrub_in(v, &secrets);
}

fn scrub_in(v: &mut serde_json::Value, secrets: &[&str]) {
    match v {
        serde_json::Value::String(s) => {
            for secret in secrets {
                if s.contains(secret) {
                    *s = s.replace(secret, "[redacted]");
                }
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| scrub_in(x, secrets)),
        serde_json::Value::Object(m) => {
            let mut out = serde_json::Map::new();
            for (mut k, mut x) in std::mem::take(m) {
                for secret in secrets {
                    if k.contains(secret) {
                        k = k.replace(secret, "[redacted]");
                    }
                }
                scrub_in(&mut x, secrets);
                out.insert(k, x);
            }
            *m = out;
        }
        _ => {}
    }
}

/// The oldest protocol version a Streamable HTTP server may settle on in the handshake:
/// 2025-03-26, the first with that transport, tool annotations and the authorization rules
/// the sign-in relies on. A remote server that answers with an older one, with no version, or
/// with something that isn't a date is refused with a clear error. Not applied to stdio, where
/// the program is the person's own choice and a floor would only break servers still on
/// 2024-11-05.
const PROTOCOL_FLOOR: (u16, u8, u8) = (2025, 3, 26);

/// `YYYY-MM-DD` as numbers; anything else (`latest`, `2025-3-26`, a time) is not a version.
fn version_date(v: &str) -> Option<(u16, u8, u8)> {
    let b = v.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !digits(0..4)
        || !digits(5..7)
        || !digits(8..10)
    {
        return None;
    }
    Some((
        v[0..4].parse().ok()?,
        v[5..7].parse().ok()?,
        v[8..10].parse().ok()?,
    ))
}

/// Why a connection is refused for its negotiated version: below the floor, not a date, or
/// not known at all (`None`).
fn too_old(version: Option<&str>) -> Option<String> {
    let Some(version) = version else {
        return Some("the server didn't say which protocol version it uses".into());
    };
    match version_date(version) {
        Some(d) if d >= PROTOCOL_FLOOR => None,
        Some(_) => Some(format!(
            "the server speaks protocol version {version}, older than 2025-03-26, the oldest this app accepts from a remote server"
        )),
        None => Some("the server's protocol version isn't a date".into()),
    }
}

fn protocol_too_old(service: &Service) -> Option<String> {
    let info = service.peer_info();
    too_old(info.as_ref().map(|i| i.protocol_version.as_str()))
}

/// The longest message (one line of JSON) read from a stdio server: 16 MiB, as for a Streamable
/// HTTP event. A longer line is dropped and the connection stays open; without a limit a
/// server that never ends a line makes the app's buffer grow until it runs out of memory.
pub(crate) const MAX_STDIO_LINE: usize = 16 * 1024 * 1024;

/// The memory watch for a program just started. A sandboxed server is the only process of its
/// run and makes its own group a moment after it starts (its launcher calls `setsid`), so its
/// group is not listed: a listing that came first would find nobody and stop a healthy server.
/// Any other program is the leader of its own group from its first instruction.
fn memory_watch_for(pid: u32, sandbox: &StdioSandbox) -> dn_sandbox::MemoryWatch {
    match sandbox {
        StdioSandbox::Sandboxed(_) => dn_sandbox::MemoryWatch::single_process(pid),
        StdioSandbox::Missing | StdioSandbox::Unsandboxed => dn_sandbox::MemoryWatch::new(pid),
    }
}

fn stdio_transport<R, W>(
    read: R,
    write: W,
    max_line: usize,
) -> rmcp::transport::async_rw::AsyncRwTransport<RoleClient, R, W>
where
    R: Send + tokio::io::AsyncRead + Unpin,
    W: Send + tokio::io::AsyncWrite + Unpin + 'static,
{
    rmcp::transport::async_rw::AsyncRwTransport::new_client(read, write)
        .with_max_line_length(max_line)
}

fn tool_from_json(v: &serde_json::Value) -> McpTool {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let ann = v.get("annotations");
    let hint = |k: &str| ann.and_then(|a| a.get(k)).and_then(|b| b.as_bool());
    McpTool {
        name: s("name").unwrap_or_default(),
        title: s("title").or_else(|| {
            ann.and_then(|a| a.get("title"))
                .and_then(|t| t.as_str())
                .map(str::to_owned)
        }),
        description: s("description").unwrap_or_default(),
        input_schema: v
            .get("inputSchema")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({"type": "object"})),
        output_schema: v.get("outputSchema").cloned(),
        hints: ToolHints {
            read_only: hint("readOnlyHint"),
            destructive: hint("destructiveHint"),
            idempotent: hint("idempotentHint"),
            open_world: hint("openWorldHint"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_sandboxed_server_is_watched_as_one_process_and_any_other_by_its_group() {
        // Like a sandboxed server's launcher: it starts in this program's group and would make
        // its own only when told to (it is not, here), so a listing of its group finds nobody.
        let waiting = || {
            std::process::Command::new("perl")
                .args(["-e", "use POSIX; <STDIN>; POSIX::setsid(); sleep 30"])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        };
        let sandboxed = StdioSandbox::Sandboxed(crate::config::SandboxSettings::default());
        let mut child = waiting();
        let mut watch = memory_watch_for(child.id(), &sandboxed);
        assert_eq!(watch.check(u64::MAX), dn_sandbox::MemoryCheck::Within);
        child.kill().unwrap();
        child.wait().unwrap();
        for other in [StdioSandbox::Unsandboxed, StdioSandbox::Missing] {
            let mut child = waiting();
            let mut by_group = memory_watch_for(child.id(), &other);
            assert!(
                matches!(
                    by_group.check(u64::MAX),
                    dn_sandbox::MemoryCheck::Unmeasurable(_)
                ),
                "{other:?} is watched by its group"
            );
            // Unmeasurable stops the program.
            child.wait().unwrap();
        }
    }

    #[tokio::test]
    async fn a_stdio_line_over_the_limit_is_dropped_and_the_next_message_still_arrives() {
        use rmcp::transport::Transport;
        use tokio::io::AsyncWriteExt;
        assert_eq!(MAX_STDIO_LINE, 16 * 1024 * 1024);
        let (server_out, client_in) = tokio::io::duplex(64 * 1024);
        let (_server_in, client_out) = tokio::io::duplex(64 * 1024);
        let mut transport = stdio_transport(client_in, client_out, 1024);
        let mut server = server_out;
        let writer = tokio::spawn(async move {
            // No newline until far past the limit, then a message that fits.
            server.write_all(&vec![b'x'; 10_000]).await.unwrap();
            server
                .write_all(
                    b"\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/tools/list_changed\"}\n",
                )
                .await
                .unwrap();
            server
        });
        let got = transport.receive().await;
        assert!(got.is_some(), "the message after the long line is read");
        let _ = writer.await;
    }

    #[test]
    fn a_remote_server_below_the_floor_without_a_version_or_with_a_non_date_is_refused() {
        assert!(too_old(Some("2024-11-05")).is_some_and(|m| m.contains("2024-11-05")));
        assert!(too_old(None).is_some_and(|m| m.contains("didn't say")));
        // `latest` sorts above `2025-` as text; as a date it isn't one.
        for bad in [
            "latest",
            "2025-3-26",
            "2025-03-26T00",
            "",
            "9999",
            "2026-07-28x",
        ] {
            assert!(too_old(Some(bad)).is_some(), "{bad}");
        }
        for ok in ["2025-03-26", "2025-06-18", "2025-11-25", "2026-07-28"] {
            assert_eq!(too_old(Some(ok)), None, "{ok}");
        }
    }

    #[test]
    fn nothing_is_scrubbed_into_the_activity_list_before_the_secrets_are_known() {
        let cfg = crate::config::McpServerConfig::stdio("x", "x", vec![]);
        let c = McpClient::new(cfg, std::sync::Arc::new(crate::MemorySecretStore::new())).unwrap();
        assert_eq!(c.scrub_value(serde_json::json!({"a": 1})), None);
        c.remember_secrets(&Default::default(), &[]);
        assert_eq!(
            c.scrub_value(serde_json::json!({"a": 1})),
            Some(serde_json::json!({"a": 1}))
        );
    }

    #[test]
    fn the_flag_is_set_only_after_the_list_is_written() {
        let cfg = crate::config::McpServerConfig::stdio("x", "x", vec![]);
        let c = std::sync::Arc::new(
            McpClient::new(cfg, std::sync::Arc::new(crate::MemorySecretStore::new())).unwrap(),
        );
        // A poisoned list cannot be written: the flag must then stay unset, so nothing is kept.
        let c2 = c.clone();
        let _ = std::thread::spawn(move || {
            let _g = c2.secret_values.lock().unwrap();
            panic!("poison");
        })
        .join();
        c.remember_secrets(&Default::default(), &[]);
        assert_eq!(c.scrub_value(serde_json::json!({"a": 1})), None);
    }

    #[test]
    fn secrets_are_scrubbed_from_every_string_but_short_ones_are_left() {
        let mut v = serde_json::json!({
            "content": [{"type": "text", "text": "key=shared-prefix-words90 and again shared-prefix-words90"}],
            "structuredContent": {"shared-prefix-words90": ["a shared-prefix-words90 b", 3, null], "ok": "abc"}
        });
        scrub_secrets(
            &mut v,
            &["shared-prefix-words90".to_owned(), "abc".to_owned()],
        );
        let text = v.to_string();
        assert!(!text.contains("shared-prefix-words90"), "{text}");
        assert!(text.contains("key=[redacted] and again [redacted]"));
        // "abc" is too short to scrub.
        assert!(text.contains("\"ok\":\"abc\""));
        // A secret that contains another is replaced whole, not around the shorter one.
        assert_eq!(
            scrub_text(
                "x shared-prefix-words-long y",
                &[
                    "shared-prefix-words".to_owned(),
                    "shared-prefix-words-long".to_owned()
                ]
            ),
            "x [redacted] y"
        );
    }

    #[test]
    fn a_bearer_value_is_also_scrubbed_without_its_scheme() {
        assert_eq!(without_scheme("Bearer abc def"), Some("abc def"));
        assert_eq!(without_scheme("token  xyz"), Some("xyz"));
        assert_eq!(without_scheme("Basic xyz"), None);
        assert_eq!(without_scheme("Bearer "), None);
        assert_eq!(without_scheme("plain"), None);
    }

    #[test]
    fn a_header_secret_is_recorded_whole_and_without_its_scheme() {
        use crate::config::ValueRef;
        let c = McpClient::new(
            McpServerConfig::stdio("srv", "/bin/true", vec![]).unsandboxed(),
            Arc::new(crate::secrets::MemorySecretStore::new()),
        )
        .unwrap();
        let refs = std::collections::BTreeMap::from([
            ("Authorization".to_owned(), ValueRef::secret("mcp.srv.auth")),
            ("X-Plain".to_owned(), ValueRef::secret("mcp.srv.plain")),
        ]);
        c.remember_secrets(
            &refs,
            &[
                (
                    "Authorization".to_owned(),
                    "Bearer sample-secret-word".to_owned(),
                ),
                ("X-Plain".to_owned(), "another-secret-word".to_owned()),
            ],
        );
        let mut recorded = c.secret_values.lock().unwrap().clone();
        recorded.sort();
        assert_eq!(
            recorded,
            vec![
                "Bearer sample-secret-word".to_owned(),
                "another-secret-word".to_owned(),
                "sample-secret-word".to_owned(),
            ]
        );
    }

    #[test]
    fn an_error_a_server_words_is_scrubbed_in_all_three_messages() {
        let c = McpClient::new(
            McpServerConfig::stdio("srv", "/bin/true", vec![]).unsandboxed(),
            Arc::new(crate::secrets::MemorySecretStore::new()),
        )
        .unwrap();
        *c.secret_values.lock().unwrap() = vec!["plain-secret-words".to_owned()];
        let mut e = ToolError::new(
            "mcp.srv.t",
            ToolErrorKind::ToolFailed,
            "bad plain-secret-words",
        )
        .with_model_message("saw plain-secret-words");
        e.person_message = Some("plain-secret-words rejected".into());
        let e = c.scrub_error(e);
        assert_eq!(e.developer_message, "bad [redacted]");
        assert_eq!(e.model_message.as_deref(), Some("saw [redacted]"));
        assert_eq!(e.person_message.as_deref(), Some("[redacted] rejected"));
    }

    #[test]
    fn parses_tool_annotations() {
        let t = tool_from_json(&serde_json::json!({
            "name": "read_file",
            "description": "Read",
            "inputSchema": {"type": "object", "required": ["path"]},
            "annotations": {"readOnlyHint": true, "openWorldHint": false}
        }));
        assert_eq!(t.name, "read_file");
        assert_eq!(t.hints.read_only, Some(true));
        assert_eq!(t.hints.open_world, Some(false));
        assert_eq!(t.hints.destructive, None);
    }
}
