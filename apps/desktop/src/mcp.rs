//! MCP servers screen (T-SHELL-08, issue #49): add, edit and remove tool servers, sign in
//! and out of OAuth servers, and per-server status.
//!
//! Secrets never reach the webview: the UI sends a new value only when the user types one,
//! and gets back whether a value is stored. Values are written to the keychain under ids
//! derived from the server (`mcp.<server>.env.<NAME>`, `mcp.<server>.header.<NAME>`,
//! `mcp.<server>.oauth`) through the tracked store, so "Delete all local data" finds them.

use crate::error::{IpcError, IpcResult};
use crate::state::{AppState, McpServerStatus};
use dn_tools::{McpServerConfig, McpTransport, OAuthSettings, ValueRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// One env var or header as the screen shows it. Secret values are never included.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ValueView {
    pub name: String,
    pub secret: bool,
    /// Plain values only.
    pub value: Option<String>,
    /// Secret values: whether one is stored.
    pub stored: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OAuthView {
    pub scopes: Vec<String>,
    pub client_id: Option<String>,
    /// A client secret is saved for this client (never the secret itself).
    pub client_secret_stored: bool,
    pub signed_in: bool,
}

/// How a local server runs, as the form shows it (ADR-0021 Amendment A).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SandboxView {
    /// No choice yet: the server doesn't start until the person makes one.
    Missing,
    /// "Run without sandbox": the program runs with the person's full access.
    Unsandboxed,
    Sandboxed {
        /// `host:port` pairs it may reach.
        allow: Vec<String>,
        /// Folders and files it may read.
        read: Vec<String>,
        /// Other programs it starts (full paths).
        executables: Vec<String>,
    },
}

/// The choice from the form. A server added or edited here always says which.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SandboxInput {
    /// Runs with the person's full access. `trusted` is the "I trust this program" tick: a
    /// server can't be saved to run this way without it.
    Unsandboxed {
        #[serde(default)]
        trusted: bool,
    },
    Sandboxed {
        #[serde(default)]
        allow: Vec<String>,
        #[serde(default)]
        read: Vec<String>,
        #[serde(default)]
        executables: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransportView {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<ValueView>,
        sandbox: SandboxView,
        memory_mb: u64,
        call_seconds: u64,
    },
    StreamableHttp {
        url: String,
        headers: Vec<ValueView>,
        oauth: Option<OAuthView>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub transport: TransportView,
    pub status: Option<McpServerStatus>,
    /// Set for a server whose content needs the person's consent to go to a cloud chat
    /// model (its data rule says so); `None` for any other server (#478).
    pub cloud_consent: Option<CloudConsentView>,
}

/// Where a service stands on sending its content to a cloud chat model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CloudConsentView {
    pub allowed: bool,
    /// The person has answered (either way), so Connect doesn't ask again.
    pub asked: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ServersView {
    pub servers: Vec<ServerView>,
    /// False in the Flatpak build, which can't start local programs: HTTP servers only.
    pub local_servers_allowed: bool,
    /// Whether the sandbox can be used on this computer, and where a sandboxed server's own
    /// folder lives.
    pub sandbox: SandboxStatusView,
}

/// The sandbox on this computer, for the servers screen.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SandboxStatusView {
    pub available: bool,
    /// Why not, in words for the person.
    pub problem: Option<String>,
    /// Each sandboxed server's own folder is `<this>/<server id>` (the only place it writes).
    pub state_root: Option<String>,
}

/// One connection a sandboxed server's egress proxy refused, grouped by what it asked for.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BlockedView {
    /// The `host:port` it asked for (or the request method that wasn't `CONNECT`).
    pub target: String,
    pub count: u64,
}

/// What a connected sandboxed server tried to reach and was refused.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SandboxActivity {
    pub server_id: String,
    /// All refusals so far.
    pub refused: u64,
    /// The latest refused targets with counts, newest first.
    pub blocked: Vec<BlockedView>,
}

/// A local server's limits from the form: memory in MB, and the most one call may take.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct LimitsInput {
    #[serde(default)]
    pub memory_mb: Option<u64>,
    #[serde(default)]
    pub call_seconds: Option<u64>,
}

/// An env var or header from the form. For a secret, `value: None` keeps the stored one.
#[derive(Clone, Debug, Deserialize)]
pub struct ValueInput {
    pub name: String,
    pub secret: bool,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransportInput {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: Vec<ValueInput>,
        /// How it runs. `None` (no choice made) leaves a new server waiting for one, and an
        /// edited server's choice as it was while its program is the same.
        #[serde(default)]
        sandbox: Option<SandboxInput>,
        /// The most memory and time it may use. Left out, the defaults apply.
        #[serde(default)]
        limits: LimitsInput,
    },
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: Vec<ValueInput>,
        #[serde(default)]
        oauth: bool,
        #[serde(default)]
        scopes: Vec<String>,
        #[serde(default)]
        client_id: Option<String>,
        /// The pre-registered client's secret. `None` keeps a stored one; it needs
        /// `client_id`.
        #[serde(default)]
        client_secret: Option<String>,
        /// The only hosts sign-in may use (Connect sets Google's for a person's own Google
        /// app). Not settable from the Add form.
        #[serde(skip)]
        auth_hosts: Vec<String>,
    },
}

#[derive(Clone, Debug, Deserialize)]
pub struct ServerInput {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub transport: TransportInput,
}

/// Why a local server can't be added or started in this build (shown to the user).
pub const LOCAL_SERVERS_UNAVAILABLE: &str = "The Flatpak version of Almend runs in a sandbox, \
     so it can't start programs on your computer. Add a remote (HTTPS) server instead.";

/// Whether this build may start local (stdio) servers. Flatpak builds can't run host
/// programs, so they take remote (HTTP) servers only. A build is a Flatpak build when it was
/// compiled with the `flatpak` feature (the Flathub manifest sets it) or runs inside a Flatpak
/// sandbox (`FLATPAK_ID` is set), so a Flatpak built without the feature is still covered.
pub fn local_servers_allowed() -> bool {
    local_servers_allowed_in(cfg!(feature = "flatpak"), std::env::var_os("FLATPAK_ID"))
}

fn local_servers_allowed_in(flatpak_feature: bool, flatpak_id: Option<std::ffi::OsString>) -> bool {
    !flatpak_feature && flatpak_id.is_none_or(|id| id.is_empty())
}

pub fn env_secret_id(server: &str, name: &str) -> String {
    format!("mcp.{server}.env.{name}")
}
pub fn header_secret_id(server: &str, name: &str) -> String {
    format!("mcp.{server}.header.{}", name.to_ascii_lowercase())
}
pub fn oauth_secret_id(server: &str) -> String {
    format!("mcp.{server}.oauth")
}
pub fn oauth_client_secret_id(server: &str) -> String {
    format!("mcp.{server}.oauth_client")
}

fn invalid(msg: impl Into<String>) -> IpcError {
    IpcError::invalid(msg)
}

/// Secret writes a save will make (id, value), applied only after the config validates.
type SecretWrites = Vec<(String, String)>;

fn values(
    inputs: &[ValueInput],
    secret_id: impl Fn(&str) -> String,
    has_stored: impl Fn(&str) -> bool,
    what: &str,
    writes: &mut SecretWrites,
) -> IpcResult<BTreeMap<String, ValueRef>> {
    let mut out = BTreeMap::new();
    for v in inputs {
        let name = v.name.trim();
        if name.is_empty() {
            return Err(invalid(format!("Give every {what} a name.")));
        }
        if !valid_value_name(name, what == "header") {
            return Err(invalid(format!(
                "The {what} name {name:?} has characters it can't contain."
            )));
        }
        if out.contains_key(name) {
            return Err(invalid(format!("The {what} {name} is listed twice.")));
        }
        let r = if v.secret {
            let id = secret_id(name);
            match v.value.as_deref().map(str::trim) {
                Some("") | None if !has_stored(&id) => {
                    return Err(invalid(format!("Enter a value for {name}.")));
                }
                Some(val) if !val.is_empty() => writes.push((id.clone(), val.to_owned())),
                _ => {} // keep the stored value
            }
            ValueRef::secret(id)
        } else {
            ValueRef::plain(v.value.clone().unwrap_or_default())
        };
        out.insert(name.to_owned(), r);
    }
    Ok(out)
}

/// What starting a local server will run, as the confirmation shows it. Plain env values are
/// shown and approved (`NODE_OPTIONS`, `LD_PRELOAD`… change what runs); secret values are
/// never shown, only their names.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LaunchRequest {
    pub server_name: String,
    pub command: String,
    pub args: Vec<String>,
    /// Name and plain value; `None` for a secret.
    pub env: Vec<(String, Option<String>)>,
    /// How it will run: what the prompt says it may use.
    pub sandbox: LaunchSandbox,
    /// The most memory (MB) and the most one call (seconds) it may use before it is stopped.
    pub memory_mb: u64,
    pub call_seconds: u64,
}

/// How a server about to start runs (a server with no choice yet never gets this far).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum LaunchSandbox {
    Unsandboxed,
    Sandboxed {
        allow: Vec<String>,
        read: Vec<String>,
        executables: Vec<String>,
        /// The folder the sandbox always lets the program read: its working folder, else the
        /// one its command is in.
        program_folder: String,
        /// Known-sensitive places inside the folders it may read (not refused: the prompt
        /// says it can reach them).
        contains: Vec<String>,
    },
}

impl LaunchRequest {
    /// The request for a local server that has a choice; `None` for a remote server, or a local
    /// one with no choice yet (it doesn't start, so there is nothing to approve).
    pub fn of(cfg: &McpServerConfig) -> Option<Self> {
        match &cfg.transport {
            McpTransport::Stdio {
                command,
                args,
                env,
                sandbox,
                cwd,
            } => Some(Self {
                sandbox: match sandbox_view(sandbox) {
                    SandboxView::Missing => return None,
                    SandboxView::Unsandboxed => LaunchSandbox::Unsandboxed,
                    SandboxView::Sandboxed {
                        allow,
                        read,
                        executables,
                    } => {
                        // Where the folder is unusable the server doesn't start, so this
                        // is never approved empty.
                        let program_folder = crate::sandbox::program_folder(
                            command,
                            cwd.as_deref().map(std::path::Path::new),
                        )
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                        let limits = crate::sandbox::Limits::new(None);
                        let mut contains: Vec<String> = Vec::new();
                        for f in read.iter().chain(std::iter::once(&program_folder)) {
                            for c in limits.sensitive_inside(std::path::Path::new(f)) {
                                if !contains.contains(&c) {
                                    contains.push(c);
                                }
                            }
                        }
                        LaunchSandbox::Sandboxed {
                            allow,
                            read,
                            executables,
                            program_folder,
                            contains,
                        }
                    }
                },
                server_name: cfg.display_name.clone().unwrap_or_else(|| cfg.id.clone()),
                memory_mb: cfg.memory_limit_mb,
                call_seconds: cfg.request_timeout_ms.div_ceil(1000),
                command: command.clone(),
                args: args.clone(),
                env: env
                    .iter()
                    .map(|(k, v)| {
                        let plain = match v {
                            ValueRef::Plain { value } => Some(value.clone()),
                            ValueRef::Secret { .. } => None,
                        };
                        (k.clone(), plain)
                    })
                    .collect(),
            }),
            McpTransport::StreamableHttp { .. } => None,
        }
    }

    /// What an approval is remembered for: the exact program, arguments, env var names and
    /// plain env values (a secret's value isn't part of it; its name is), and how it runs:
    /// widening what the sandbox allows, or turning it off, asks again.
    pub fn command_line(&self) -> String {
        serde_json::to_string(&(&self.command, &self.args, &self.env, &self.sandbox))
            .unwrap_or_default()
    }

    /// The native dialog's text: every argument and plain env value on its own line, quoted,
    /// so nothing hides. Secret values are never shown.
    pub fn dialog_text(&self) -> String {
        let mut t = format!(
            "Almend is about to start this program for the tool server \"{}\"{}:\n\n{:?}",
            self.server_name,
            match self.sandbox {
                LaunchSandbox::Sandboxed { .. } => ", in the sandbox",
                LaunchSandbox::Unsandboxed => "",
            },
            self.command
        );
        for a in &self.args {
            t.push_str(&format!("\n    {a:?}"));
        }
        if !self.env.is_empty() {
            t.push_str("\n\nEnvironment variables:");
            for (name, value) in &self.env {
                match value {
                    Some(v) => t.push_str(&format!("\n    {name}={v:?}")),
                    None => t.push_str(&format!("\n    {name} (secret, not shown)")),
                }
            }
        }
        t.push_str(&format!(
            "\n\nIt is stopped if it uses more than {} MB of memory, and a call that takes longer than {} s is cancelled.",
            self.memory_mb, self.call_seconds
        ));
        t.push_str(&match &self.sandbox {
            LaunchSandbox::Unsandboxed => {
                "\n\nIt runs with your full access: it can read and change your files and reach the internet. Allow it only if you trust it. You'll be asked again if the command changes."
                    .to_owned()
            }
            LaunchSandbox::Sandboxed {
                allow,
                read,
                executables,
                program_folder,
                contains,
            } => {
                let list = |v: &[String], none: &str| {
                    if v.is_empty() {
                        none.to_owned()
                    } else {
                        v.join(", ")
                    }
                };
                let others = if executables.is_empty() {
                    String::new()
                } else {
                    format!(" It may also start: {}.", executables.join(", "))
                };
                let others = if contains.is_empty() {
                    others
                } else {
                    format!(
                        "{others} Those folders hold {}, and it can read them.",
                        contains.join(", ")
                    )
                };
                format!(
                    "\n\nIt runs in the sandbox. It can read only: {}, and the folder its program is in ({}). It can reach only: {}.{} It can write only in its own folder. You'll be asked again if the command or what it may use changes.",
                    list(read, "nothing else"),
                    program_folder,
                    list(allow, "no hosts (it has no internet)"),
                    others,
                )
            }
        });
        t
    }
}

/// Asks the user, outside the webview, whether a local server may start.
pub trait LaunchApprover: Send + Sync {
    fn ask(
        &self,
        request: LaunchRequest,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>;
}

/// Env var and header names: no control characters (NUL, CR, LF…) or `=`; header names are
/// HTTP tokens (no spaces or `:`).
pub fn valid_value_name(name: &str, header: bool) -> bool {
    !name.is_empty()
        && name.chars().all(|c| {
            !c.is_control()
                && c != '='
                && !(header && (c.is_whitespace() || c == ':' || !c.is_ascii()))
        })
}

/// Where a server's data goes: its URL, or the program it starts. When this changes, stored
/// secrets and the sign-in must not follow it.
pub fn destination(cfg: &McpServerConfig) -> String {
    match &cfg.transport {
        // The arguments are part of what runs (`npx pkg-a` vs `npx pkg-b`).
        McpTransport::Stdio { command, args, .. } => format!(
            "stdio:{}",
            serde_json::to_string(&(command, args)).unwrap_or_default()
        ),
        McpTransport::StreamableHttp { url, .. } => format!("http:{}", url.trim()),
    }
}

/// Whether `new` runs with full access and its program, arguments or environment differ
/// from `old`'s.
fn runs_with_full_access_changed(old: &McpServerConfig, new: &McpServerConfig) -> bool {
    match (&old.transport, &new.transport) {
        (
            McpTransport::Stdio {
                command: oc,
                args: oa,
                env: oe,
                ..
            },
            McpTransport::Stdio {
                command,
                args,
                env,
                sandbox: dn_tools::StdioSandbox::Unsandboxed,
                ..
            },
        ) => oc != command || oa != args || oe != env,
        _ => false,
    }
}

/// An edit keeps what the form doesn't show: annotation trust and the working directory
/// stay as they were (the form always sends the limits, so those come from the edit), and so does the sandbox choice while the program (command
/// and arguments) is the same.
pub fn merge_edit(existing: &McpServerConfig, edited: McpServerConfig) -> McpServerConfig {
    let mut out = existing.clone();
    out.display_name = edited.display_name;
    if matches!(edited.transport, McpTransport::Stdio { .. }) {
        out.memory_limit_mb = edited.memory_limit_mb;
        out.request_timeout_ms = edited.request_timeout_ms;
    }
    out.transport = match (edited.transport, &existing.transport) {
        (
            McpTransport::Stdio {
                command,
                args,
                env,
                sandbox: edited_sandbox,
                ..
            },
            McpTransport::Stdio {
                cwd,
                sandbox,
                command: old_command,
                args: old_args,
                ..
            },
        ) => {
            // A choice the form sent (it always does) is the person's. With none, a choice
            // made for one program never carries over to another: a new command or
            // arguments need a new choice.
            let same = command == *old_command && args == *old_args;
            let new_choice = match &edited_sandbox {
                dn_tools::StdioSandbox::Missing => None,
                chosen => Some(chosen.clone()),
            };
            McpTransport::Stdio {
                command,
                args,
                env,
                cwd: cwd.clone(),
                sandbox: new_choice.unwrap_or_else(|| {
                    if same {
                        sandbox.clone()
                    } else {
                        dn_tools::StdioSandbox::Missing
                    }
                }),
            }
        }
        // Sign-in pinned to a provider's hosts (a person's own app, #478) stays pinned while
        // the server keeps its address; the form can't set or clear the pin.
        (
            McpTransport::StreamableHttp {
                url,
                headers,
                oauth: Some(mut o),
            },
            McpTransport::StreamableHttp {
                url: old_url,
                oauth: Some(old),
                ..
            },
        ) if url == *old_url => {
            o.auth_hosts = old.auth_hosts.clone();
            McpTransport::StreamableHttp {
                url,
                headers,
                oauth: Some(o),
            }
        }
        (t, _) => t,
    };
    out
}

/// The stored choice for the form's: blank lines dropped, each entry trimmed.
fn sandbox_from_input(input: &SandboxInput) -> dn_tools::StdioSandbox {
    fn lines(v: &[String]) -> impl Iterator<Item = &str> {
        v.iter().map(|s| s.trim()).filter(|s| !s.is_empty())
    }
    match input {
        SandboxInput::Unsandboxed { .. } => dn_tools::StdioSandbox::Unsandboxed,
        SandboxInput::Sandboxed {
            allow,
            read,
            executables,
        } => dn_tools::StdioSandbox::Sandboxed(dn_tools::SandboxSettings {
            allow: lines(allow).map(str::to_owned).collect(),
            read: lines(read).map(std::path::PathBuf::from).collect(),
            executables: lines(executables).map(std::path::PathBuf::from).collect(),
        }),
    }
}

/// The form's view of a stored choice.
pub fn sandbox_view(choice: &dn_tools::StdioSandbox) -> SandboxView {
    let paths = |v: &[std::path::PathBuf]| -> Vec<String> {
        v.iter().map(|p| p.to_string_lossy().into_owned()).collect()
    };
    match choice {
        dn_tools::StdioSandbox::Missing => SandboxView::Missing,
        dn_tools::StdioSandbox::Unsandboxed => SandboxView::Unsandboxed,
        dn_tools::StdioSandbox::Sandboxed(s) => SandboxView::Sandboxed {
            allow: s.allow.clone(),
            read: paths(&s.read),
            executables: paths(&s.executables),
        },
    }
}

/// Builds the config from the form and the secret writes it needs. Validates with dn-tools'
/// rules (ids, URLs, no plain values for secret-looking names). Nothing is stored here.
pub fn config_from_input(
    input: &ServerInput,
    has_stored: impl Fn(&str) -> bool,
    local_allowed: bool,
) -> IpcResult<(McpServerConfig, SecretWrites)> {
    let id = input.id.trim().to_owned();
    let mut writes = Vec::new();
    let mut cfg = match &input.transport {
        TransportInput::Stdio {
            command,
            args,
            env,
            sandbox,
            limits,
        } => {
            if !local_allowed {
                return Err(invalid(LOCAL_SERVERS_UNAVAILABLE));
            }
            if command.trim().is_empty() {
                return Err(invalid("Enter the command that starts the server."));
            }
            let mut c = McpServerConfig::stdio(&id, command.trim(), args.clone());
            if let McpTransport::Stdio {
                env: e,
                sandbox: choice,
                ..
            } = &mut c.transport
            {
                *e = values(
                    env,
                    |n| env_secret_id(&id, n),
                    &has_stored,
                    "variable",
                    &mut writes,
                )?;
                if let Some(input) = sandbox {
                    // Full access needs the tick, every time it is saved.
                    if matches!(input, SandboxInput::Unsandboxed { trusted: false }) {
                        return Err(invalid(
                            "To run this program with your full access, tick \"I trust this program\".",
                        ));
                    }
                    *choice = sandbox_from_input(input);
                }
            }
            if let Some(mb) = limits.memory_mb {
                c.memory_limit_mb = mb;
            }
            if let Some(s) = limits.call_seconds {
                c.request_timeout_ms = s.saturating_mul(1000);
            }
            c
        }
        TransportInput::StreamableHttp {
            url,
            headers,
            oauth,
            scopes,
            client_id,
            client_secret,
            auth_hosts,
        } => {
            let mut c = McpServerConfig::http(&id, url.trim());
            let client_id = client_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let secret_id = oauth_client_secret_id(&id);
            let new_secret = client_secret
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if new_secret.is_some() && (!*oauth || client_id.is_none()) {
                return Err(invalid(
                    "A client secret needs the client id it belongs to, with sign-in turned on.",
                ));
            }
            let client_secret_id = match new_secret {
                Some(v) => {
                    writes.push((secret_id.clone(), v.to_owned()));
                    Some(secret_id)
                }
                None if client_id.is_some() && has_stored(&secret_id) => Some(secret_id),
                None => None,
            };
            if let McpTransport::StreamableHttp {
                headers: h,
                oauth: o,
                ..
            } = &mut c.transport
            {
                *h = values(
                    headers,
                    |n| header_secret_id(&id, n),
                    &has_stored,
                    "header",
                    &mut writes,
                )?;
                *o = oauth.then(|| OAuthSettings {
                    credential_secret_id: oauth_secret_id(&id),
                    scopes: scopes
                        .iter()
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect(),
                    client_id,
                    client_secret_id,
                    auth_hosts: auth_hosts.clone(),
                });
            }
            c
        }
    };
    cfg.display_name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    cfg.validate().map_err(|e| {
        invalid(format!(
            "Check the server settings: {}",
            e.developer_message
        ))
    })?;
    Ok((cfg, writes))
}

fn value_views(
    m: &BTreeMap<String, ValueRef>,
    has_stored: &impl Fn(&str) -> bool,
) -> Vec<ValueView> {
    m.iter()
        .map(|(name, v)| match v {
            ValueRef::Plain { value } => ValueView {
                name: name.clone(),
                secret: false,
                value: Some(value.clone()),
                stored: false,
            },
            ValueRef::Secret { secret_id } => ValueView {
                name: name.clone(),
                secret: true,
                value: None,
                stored: has_stored(secret_id),
            },
        })
        .collect()
}

/// What a refusal that is not a `host:port` is listed as.
pub const INVALID_REQUEST: &str = "invalid request";

/// The refusals as targets with counts, newest first.
fn group_refusals(refusals: Vec<dn_sandbox::egress::Refusal>) -> Vec<BlockedView> {
    let mut out: Vec<BlockedView> = Vec::new();
    for r in refusals.into_iter().rev() {
        // Only a target the allow list could take is offered to add; a method, an address
        // or garbage is shown as an invalid request, never as something to allow.
        let target = match dn_sandbox::egress::AllowList::parse(std::slice::from_ref(&r.target)) {
            Ok(_) => r.target,
            Err(_) => INVALID_REQUEST.to_owned(),
        };
        match out.iter_mut().find(|b| b.target == target) {
            Some(b) => b.count += 1,
            None => out.push(BlockedView { target, count: 1 }),
        }
    }
    out
}

pub fn view(
    cfg: &McpServerConfig,
    has_stored: impl Fn(&str) -> bool,
    status: Option<McpServerStatus>,
) -> ServerView {
    let transport = match &cfg.transport {
        McpTransport::Stdio {
            command,
            args,
            env,
            sandbox,
            ..
        } => TransportView::Stdio {
            command: command.clone(),
            args: args.clone(),
            env: value_views(env, &has_stored),
            sandbox: sandbox_view(sandbox),
            memory_mb: cfg.memory_limit_mb,
            call_seconds: cfg.request_timeout_ms.div_ceil(1000),
        },
        McpTransport::StreamableHttp {
            url,
            headers,
            oauth,
        } => TransportView::StreamableHttp {
            url: url.clone(),
            headers: value_views(headers, &has_stored),
            oauth: oauth.as_ref().map(|o| OAuthView {
                scopes: o.scopes.clone(),
                client_id: o.client_id.clone(),
                client_secret_stored: o.client_secret_id.as_deref().is_some_and(&has_stored),
                signed_in: has_stored(&o.credential_secret_id),
            }),
        },
    };
    ServerView {
        id: cfg.id.clone(),
        name: cfg.display_name.clone().unwrap_or_else(|| cfg.id.clone()),
        transport,
        status,
        cloud_consent: None,
    }
}

impl AppState {
    fn mcp_has_stored(&self) -> impl Fn(&str) -> bool + '_ {
        |id| {
            self.keys
                .store
                .get(&dn_secrets::SecretId::mcp(id))
                .is_ok_and(|v| v.is_some())
        }
    }

    /// What each connected sandboxed server tried to reach and the proxy refused (ADR-0021
    /// Amendment A3): the count, and the latest targets with how often, newest first.
    pub async fn mcp_sandbox_activity(&self) -> Vec<SandboxActivity> {
        let (Some(exec), Ok(settings)) = (self.executor.clone(), self.settings()) else {
            return vec![];
        };
        let mut out = Vec::new();
        for cfg in &settings.mcp_servers {
            let sandboxed = matches!(
                &cfg.transport,
                McpTransport::Stdio {
                    sandbox: dn_tools::StdioSandbox::Sandboxed(_),
                    ..
                }
            );
            let Some(client) = exec.client(&cfg.id).filter(|_| sandboxed) else {
                continue;
            };
            let refused = client
                .egress_proxy()
                .await
                .map(|(_, n)| n)
                .unwrap_or_default();
            out.push(SandboxActivity {
                server_id: cfg.id.clone(),
                refused,
                blocked: group_refusals(client.egress_refusals().await),
            });
        }
        out
    }

    /// The servers screen. Blocking (keychain).
    pub fn mcp_servers_view(&self) -> IpcResult<ServersView> {
        let settings = self.settings()?;
        let statuses = self.mcp_statuses();
        let has = self.mcp_has_stored();
        Ok(ServersView {
            servers: settings
                .mcp_servers
                .iter()
                .map(|c| {
                    let mut v = view(c, &has, statuses.get(&c.id).cloned());
                    v.cloud_consent = crate::origins::consent_view(&settings, &c.id);
                    v
                })
                .collect(),
            local_servers_allowed: self.local_servers,
            sandbox: {
                let setup = self.sandbox();
                SandboxStatusView {
                    available: setup.sandbox.is_some(),
                    problem: setup.problem.clone(),
                    state_root: setup
                        .state_root
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                }
            },
        })
    }

    /// Adds (`editing: None`) or replaces a server. Stores new secret values, saves the
    /// list (secrets no server refers to any more are deleted) and returns the config to
    /// connect. Blocking.
    pub fn save_mcp_server(
        self: &Arc<Self>,
        input: &ServerInput,
        editing: Option<&str>,
    ) -> IpcResult<McpServerConfig> {
        let mut servers = self.settings()?.mcp_servers;
        let id = input.id.trim();
        match editing {
            None if servers.iter().any(|s| s.id == id) => {
                return Err(invalid(format!(
                    "A server with the id {id} already exists. Choose another id."
                )));
            }
            Some(old) if old != id => {
                return Err(invalid(
                    "A server's id can't change. Remove it and add it again.",
                ));
            }
            Some(old) if !servers.iter().any(|s| s.id == old) => {
                return Err(IpcError::new("not_found", "That server no longer exists."));
            }
            _ => {}
        }
        let existing = editing.and_then(|old| servers.iter().find(|s| s.id == old).cloned());
        let (edited, writes) = config_from_input(input, self.mcp_has_stored(), self.local_servers)?;
        let moved = existing
            .as_ref()
            .is_some_and(|e| destination(e) != destination(&edited));
        if let Some(e) = &existing {
            if std::mem::discriminant(&e.transport) != std::mem::discriminant(&edited.transport) {
                return Err(invalid(
                    "A server can't switch between running on this computer and remote. Remove it and add it again.",
                ));
            }
            // Saved secrets were given for the old address or program; never send them to a
            // new one. The user types them again.
            // (The client secret only counts when one is saved: a client without one keeps
            // none.)
            if moved
                && let Some(name) = kept_secret(input)
                && (name != "the client secret" || oauth_client_secret_kept(&edited))
            {
                return Err(invalid(format!(
                    "The server's address or program changed, so saved secrets aren't reused. Type {name} again."
                )));
            }
        }
        let mut cfg = match &existing {
            Some(e) => merge_edit(e, edited),
            None => edited,
        };
        // A full-access program that was changed (its command, arguments or environment:
        // `PATH`, `NODE_OPTIONS`…) needs the tick again, even when the form sent no choice.
        if let Some(e) = &existing
            && runs_with_full_access_changed(e, &cfg)
            && !matches!(
                &input.transport,
                TransportInput::Stdio {
                    sandbox: Some(SandboxInput::Unsandboxed { trusted: true }),
                    ..
                }
            )
        {
            return Err(invalid(
                "To run this program with your full access, tick \"I trust this program\".",
            ));
        }
        // A sandboxed server's folders are checked and stored as resolved full paths.
        if let McpTransport::Stdio {
            command,
            cwd,
            sandbox: dn_tools::StdioSandbox::Sandboxed(s),
            ..
        } = &mut cfg.transport
        {
            *s = self
                .sandbox_limits()
                .check(command, cwd.as_deref().map(std::path::Path::new), s)
                .map_err(invalid)?;
        }
        let store = self.mcp_secret_store();
        for (sid, value) in &writes {
            store.set(sid, value).map_err(|e| {
                tracing::warn!("could not store an MCP secret: {e}");
                IpcError::new(
                    "keychain",
                    "Couldn't save the secret to your system keychain.",
                )
            })?;
        }
        if moved {
            // Its sign-in goes below: the access what came from it was read with ended
            // (ADR-0022 §3).
            self.purge_server_content(&cfg.id)?;
        }
        // What was decided about the old server goes before the new config is saved, so a
        // failure after this leaves nothing approved for it. A new address also ends the
        // person's answer about cloud models; any change of what it runs or reaches (an
        // environment entry, a header, the sandbox) ends the review of its tools and their
        // saved ways of asking. The hash of what it is now is recorded with it.
        {
            let keychain = |e: String| {
                IpcError::new("keychain", format!("Couldn't check the tool server: {e}"))
            };
            let key = crate::tool_review::trust_key(self.keys.store.as_ref()).map_err(keychain)?;
            let new_hash = crate::tool_review::trust_tag(&key, &cfg).map_err(keychain)?;
            let changed = match &existing {
                Some(e) => crate::tool_review::trust_tag(&key, e).map_err(keychain)? != new_hash,
                None => false,
            };
            let mut settings = self.settings()?;
            // The servers as they are get their records first, as when the tools load: when
            // this save makes the key, the one-time keep for what was approved before the
            // record isn't lost to it.
            crate::tool_review::sync_destinations(&mut settings, &key).map_err(keychain)?;
            if moved {
                let origin = format!("mcp:{}", cfg.id);
                settings.cloud_consent.remove(&origin);
                settings.cloud_consent_asked.remove(&origin);
            }
            if changed {
                crate::tool_review::forget_review_of_moved(&mut settings, &cfg.id);
            }
            settings
                .reviewed_destinations
                .insert(cfg.id.clone(), new_hash);
            self.save_settings(&settings)?;
        }
        match servers.iter_mut().find(|s| s.id == cfg.id) {
            Some(s) => *s = cfg.clone(),
            None => servers.push(cfg.clone()),
        }
        self.set_mcp_servers(servers)?;
        if moved {
            // The sign-in and "allow in this chat" grants were for the old destination.
            self.forget_mcp_sign_in(&cfg.id)?;
            self.clear_mcp_grants(&cfg.id);
        }
        Ok(cfg)
    }

    /// After a sign-in finished: keeps the new token only if the server is still saved as it
    /// was when sign-in started; otherwise deletes the token and returns false. Blocking.
    pub fn keep_sign_in_for(&self, started_for: &McpServerConfig) -> IpcResult<bool> {
        match self.mcp_server(&started_for.id) {
            Ok(now) if &now == started_for => Ok(true),
            _ => self.forget_mcp_sign_in(&started_for.id).map(|()| false),
        }
    }

    /// Deletes the stored OAuth token of a server id (whether or not it uses sign-in now).
    pub fn forget_mcp_sign_in(&self, id: &str) -> IpcResult<()> {
        let sid = oauth_secret_id(id);
        // Not while a token refresh of this sign-in is running (it would write the token back).
        let _lock = dn_tools::sign_in_lock_blocking(&sid)
            .map_err(|e| IpcError::new("busy", e.to_string()))?;
        self.keys.store.delete(&dn_secrets::SecretId::mcp(&sid))?;
        crate::settings::forget_mcp_secret_id(&*self.db()?, &sid)?;
        Ok(())
    }

    /// Whether any removed server holds a chat grant of `scope` (`conv:<id>`) for an Undo.
    pub(crate) fn holds_grants_for(&self, scope: &str) -> bool {
        crate::state::lock(&self.removed_mcp)
            .values()
            .any(|r| r.grants.iter().any(|g| g.scope() == scope))
    }

    /// Forgets "allow in this chat" grants for every tool of a server.
    pub fn clear_mcp_grants(&self, id: &str) {
        if let Some(exec) = &self.executor {
            exec.gate().clear_capability_prefix(&format!("mcp.{id}."));
        }
    }

    /// Everything a removal deletes, read before it does: the server's settings and place
    /// in the list, its keychain secrets and sign-in, its tool choices and review, its start
    /// approvals and its "allow in this chat" grants (taken from the gate). Blocking.
    fn snapshot_mcp_server(&self, id: &str) -> IpcResult<RemovedMcpServer> {
        let settings = self.settings()?;
        let index = settings
            .mcp_servers
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| IpcError::new("not_found", "That server no longer exists."))?;
        let config = settings.mcp_servers[index].clone();
        let mut ids = crate::state::mcp_secret_ids(std::slice::from_ref(&config));
        ids.push(oauth_secret_id(id));
        ids.sort();
        ids.dedup();
        let mut secrets = Vec::new();
        for sid in ids {
            if let Some(v) = self.keys.store.get(&dn_secrets::SecretId::mcp(&sid))? {
                secrets.push((sid, v));
            }
        }
        let prefix = format!("mcp.{id}.");
        Ok(RemovedMcpServer {
            index,
            config,
            secrets,
            reviewed: settings.reviewed_tools.get(id).cloned(),
            connect_tools: settings.connect_tools.get(id).cloned(),
            data_rule: settings.data_rules.get(&format!("mcp:{id}")).cloned(),
            overrides: settings
                .tool_overrides
                .iter()
                .filter(|(cap, _)| cap.starts_with(&prefix))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            launches: crate::settings::mcp_launches(&*self.db()?, id)?,
            grants: Vec::new(),
            at: std::time::Instant::now(),
        })
    }

    /// Removes a server so that [`Self::restore_mcp_server_config`] can put it back within
    /// [`crate::state::KEY_UNDO_WINDOW`] (#189). Everything is deleted at once, from settings,
    /// the database and the keychain, and held only in memory: after the window, on quit or
    /// after a crash nothing of it is left. Blocking; the caller stops the running client.
    pub fn remove_mcp_server_for_undo(&self, id: &str) -> IpcResult<()> {
        let mut held = self.snapshot_mcp_server(id)?;
        if let Some(exec) = &self.executor {
            held.grants = exec.gate().take_capability_prefix(&format!("mcp.{id}."));
        }
        if let Err(e) = self.remove_mcp_server_config(id) {
            // Nothing is held for Undo of a removal that failed; give the grants back.
            if let Some(exec) = &self.executor {
                exec.gate().restore_grants(held.grants);
            }
            return Err(e);
        }
        let mut m = crate::state::lock(&self.removed_mcp);
        m.retain(|_, r| r.at.elapsed() < crate::state::KEY_UNDO_WINDOW);
        m.insert(id.to_owned(), held);
        Ok(())
    }

    /// Undo of [`Self::remove_mcp_server_for_undo`]: puts the settings, secrets, sign-in, tool
    /// choices, start approvals and grants back. Returns the config to connect. Blocking.
    pub fn restore_mcp_server_config(&self, id: &str) -> IpcResult<McpServerConfig> {
        let held = {
            let mut m = crate::state::lock(&self.removed_mcp);
            m.retain(|_, r| r.at.elapsed() < crate::state::KEY_UNDO_WINDOW);
            m.remove(id)
        }
        .ok_or_else(|| {
            IpcError::new(
                "expired",
                "The server can no longer be restored. Add it again.",
            )
        })?;
        let mut servers = self.settings()?.mcp_servers;
        if servers.iter().any(|s| s.id == id) {
            return Err(invalid(format!(
                "A server with the id {id} was added meanwhile, so the removed one can't come back."
            )));
        }
        for (sid, value) in &held.secrets {
            self.keys
                .store
                .set(&dn_secrets::SecretId::mcp(sid), value)?;
            crate::settings::record_mcp_secret_id(&*self.db()?, sid)?;
        }
        servers.insert(held.index.min(servers.len()), held.config.clone());
        self.set_mcp_servers(servers)?;
        let mut settings = self.settings()?;
        if let Some(r) = held.reviewed {
            settings.reviewed_tools.insert(id.to_owned(), r);
        }
        if let Some(r) = held.connect_tools {
            settings.connect_tools.insert(id.to_owned(), r);
        }
        if let Some(r) = held.data_rule {
            settings.data_rules.insert(format!("mcp:{id}"), r);
        }
        settings.tool_overrides.extend(held.overrides);
        self.save_settings(&settings)?;
        {
            let db = self.db()?;
            for line in &held.launches {
                crate::settings::record_mcp_launch(&db, id, line)?;
            }
        }
        if let Some(exec) = &self.executor {
            exec.gate().restore_grants(held.grants);
        }
        Ok(held.config)
    }

    /// Removes a server from the list and deletes its secrets and sign-in. What came from a
    /// server whose data rule says so goes first, at once, while its rule is still saved
    /// (ADR-0022 §3): Undo brings the server back, not that content. Blocking; the caller
    /// stops the running client.
    pub fn remove_mcp_server_config(&self, id: &str) -> IpcResult<()> {
        let mut servers = self.settings()?.mcp_servers;
        let before = servers.len();
        servers.retain(|s| s.id != id);
        if servers.len() == before {
            return Err(IpcError::new("not_found", "That server no longer exists."));
        }
        self.purge_server_content(id)?;
        self.set_mcp_servers(servers)?;
        self.forget_mcp_sign_in(id)?;
        self.clear_mcp_grants(id);
        crate::settings::forget_mcp_launches(&*self.db()?, id)?;
        self.clear_mcp_status(id);
        Ok(())
    }

    /// Deletes a server's stored OAuth tokens, and what came from it if its data rule says
    /// so (ADR-0022 §3). Blocking; the caller stops the running client.
    pub fn sign_out_mcp_server(&self, id: &str) -> IpcResult<McpServerConfig> {
        let cfg = self.mcp_server(id)?;
        let Some(sid) = oauth_id(&cfg) else {
            return Err(invalid("This server doesn't use sign-in."));
        };
        self.purge_server_content(id)?;
        let _lock = dn_tools::sign_in_lock_blocking(&sid)
            .map_err(|e| IpcError::new("busy", e.to_string()))?;
        self.keys.store.delete(&dn_secrets::SecretId::mcp(&sid))?;
        crate::settings::forget_mcp_secret_id(&*self.db()?, &sid)?;
        Ok(cfg)
    }

    pub fn mcp_server(&self, id: &str) -> IpcResult<McpServerConfig> {
        self.settings()?
            .mcp_servers
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| IpcError::new("not_found", "That server no longer exists."))
    }
}

/// A removed tool server, held in memory for Undo ([`AppState::remove_mcp_server_for_undo`]).
pub struct RemovedMcpServer {
    index: usize,
    config: McpServerConfig,
    secrets: Vec<(String, dn_secrets::Secret)>,
    reviewed: Option<BTreeMap<String, String>>,
    /// Its Connect entry's tool rules (#245, #332): Undo must bring the approval-required
    /// marks and "only listed tools" back with it.
    connect_tools: Option<crate::connect::ToolRules>,
    /// Its data rule (ADR-0022): content stored after Undo is kept by the same rule.
    data_rule: Option<String>,
    overrides: Vec<(String, dn_tools::CapabilityOverride)>,
    launches: Vec<String>,
    grants: Vec<dn_tools::HeldGrant>,
    at: std::time::Instant,
}

/// The sign-in page comes from the server's OAuth metadata: open it only if it is https, or
/// http on this computer (local test servers).
pub fn safe_sign_in_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else {
        return false;
    };
    if !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    match (u.scheme(), u.host()) {
        ("https", Some(url::Host::Domain(d))) => !d.is_empty(),
        ("https", Some(_)) => true,
        ("http", Some(url::Host::Domain(d))) => d.eq_ignore_ascii_case("localhost"),
        ("http", Some(url::Host::Ipv4(ip))) => ip.is_loopback(),
        ("http", Some(url::Host::Ipv6(ip))) => ip.is_loopback(),
        _ => false,
    }
}

/// The first secret the form keeps (no new value), if any: a header or variable, or the
/// sign-in client's secret.
fn kept_secret(input: &ServerInput) -> Option<String> {
    let vals = match &input.transport {
        TransportInput::Stdio { env, .. } => env,
        TransportInput::StreamableHttp { headers, .. } => headers,
    };
    vals.iter()
        .find(|v| v.secret && v.value.as_deref().is_none_or(|x| x.trim().is_empty()))
        .map(|v| v.name.trim().to_owned())
        .or_else(|| match &input.transport {
            TransportInput::StreamableHttp {
                oauth: true,
                client_id: Some(c),
                client_secret,
                ..
            } if !c.trim().is_empty()
                && client_secret.as_deref().is_none_or(|x| x.trim().is_empty()) =>
            {
                Some("the client secret".into())
            }
            _ => None,
        })
}

/// The edited config still names a saved client secret.
fn oauth_client_secret_kept(cfg: &McpServerConfig) -> bool {
    matches!(
        &cfg.transport,
        McpTransport::StreamableHttp { oauth: Some(o), .. } if o.client_secret_id.is_some()
    )
}

pub fn oauth_id(cfg: &McpServerConfig) -> Option<String> {
    match &cfg.transport {
        McpTransport::StreamableHttp { oauth: Some(o), .. } => Some(o.credential_secret_id.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(id: &str, headers: Vec<ValueInput>, oauth: bool) -> ServerInput {
        ServerInput {
            id: id.into(),
            name: Some("Work".into()),
            transport: TransportInput::StreamableHttp {
                url: "https://mcp.example.test/mcp".into(),
                headers,
                oauth,
                scopes: vec!["read".into(), " ".into()],
                client_id: Some("  ".into()),
                client_secret: None,
                auth_hosts: Vec::new(),
            },
        }
    }

    fn secret(name: &str, value: Option<&str>) -> ValueInput {
        ValueInput {
            name: name.into(),
            secret: true,
            value: value.map(str::to_owned),
        }
    }

    fn own_client(secret: Option<&str>, client_id: Option<&str>) -> ServerInput {
        let mut input = http("gmail", vec![], true);
        if let TransportInput::StreamableHttp {
            client_id: c,
            client_secret,
            ..
        } = &mut input.transport
        {
            *c = client_id.map(str::to_owned);
            *client_secret = secret.map(str::to_owned);
        }
        input
    }

    fn oauth_of(cfg: &McpServerConfig) -> &OAuthSettings {
        let McpTransport::StreamableHttp { oauth: Some(o), .. } = &cfg.transport else {
            panic!()
        };
        o
    }

    #[test]
    fn an_own_clients_secret_goes_to_the_keychain_and_a_kept_one_stays() {
        // New secret: written under its derived id, never into the config.
        let (cfg, writes) = config_from_input(
            &own_client(Some(" s3cret "), Some("own.apps")),
            |_| false,
            true,
        )
        .unwrap();
        assert_eq!(
            writes,
            [("mcp.gmail.oauth_client".to_owned(), "s3cret".to_owned())]
        );
        assert_eq!(oauth_of(&cfg).client_id.as_deref(), Some("own.apps"));
        assert_eq!(
            oauth_of(&cfg).client_secret_id.as_deref(),
            Some("mcp.gmail.oauth_client")
        );
        assert!(!serde_json::to_string(&cfg).unwrap().contains("s3cret"));

        // No new value: a stored one is kept; none stored, none named.
        let (cfg, writes) = config_from_input(
            &own_client(None, Some("own.apps")),
            |id| id == "mcp.gmail.oauth_client",
            true,
        )
        .unwrap();
        assert!(writes.is_empty());
        assert!(oauth_of(&cfg).client_secret_id.is_some());
        let (cfg, _) =
            config_from_input(&own_client(None, Some("own.apps")), |_| false, true).unwrap();
        assert!(oauth_of(&cfg).client_secret_id.is_none());

        // A secret without its client id is refused.
        let e = config_from_input(&own_client(Some("s3cret"), None), |_| false, true).unwrap_err();
        assert!(e.message.contains("client id"), "{e:?}");

        // The view says a secret is saved, never what it is.
        let v = view(
            &config_from_input(
                &own_client(Some("s3cret"), Some("own.apps")),
                |_| false,
                true,
            )
            .unwrap()
            .0,
            |_| true,
            None,
        );
        let TransportView::StreamableHttp { oauth: Some(o), .. } = v.transport else {
            panic!()
        };
        assert!(o.client_secret_stored);
        assert!(!serde_json::to_string(&o).unwrap().contains("s3cret"));
    }

    #[test]
    fn secrets_go_to_derived_ids_and_never_into_the_config() {
        let input = http(
            "work",
            vec![secret("Authorization", Some("Bearer t0k"))],
            true,
        );
        let (cfg, writes) = config_from_input(&input, |_| false, true).unwrap();
        assert_eq!(
            writes,
            [(
                "mcp.work.header.authorization".to_owned(),
                "Bearer t0k".to_owned()
            )]
        );
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(!json.contains("t0k"), "{json}");
        let McpTransport::StreamableHttp { oauth, .. } = &cfg.transport else {
            panic!()
        };
        let o = oauth.as_ref().unwrap();
        assert_eq!(o.credential_secret_id, "mcp.work.oauth");
        assert_eq!(o.scopes, ["read"]);
        assert_eq!(o.client_id, None);
        assert_eq!(cfg.display_name.as_deref(), Some("Work"));
    }

    #[test]
    fn an_empty_secret_keeps_the_stored_value_or_asks_for_one() {
        let input = http("work", vec![secret("Authorization", None)], false);
        let (_, writes) =
            config_from_input(&input, |id| id == "mcp.work.header.authorization", true).unwrap();
        assert!(writes.is_empty(), "kept");
        let err = config_from_input(&input, |_| false, true).unwrap_err();
        assert!(err.message.contains("Enter a value for Authorization"));
    }

    #[test]
    fn invalid_forms_say_what_to_fix() {
        let dup = http(
            "work",
            vec![secret("X-Key", Some("a")), secret("X-Key", Some("b"))],
            false,
        );
        assert!(
            config_from_input(&dup, |_| false, true)
                .unwrap_err()
                .message
                .contains("listed twice")
        );

        let bad_id = http("Not Valid!", vec![], false);
        assert!(
            config_from_input(&bad_id, |_| false, true)
                .unwrap_err()
                .message
                .starts_with("Check the server settings")
        );

        // A plain value for a secret-looking header is refused by dn-tools' rules.
        let plain_token = http(
            "work",
            vec![ValueInput {
                name: "Authorization".into(),
                secret: false,
                value: Some("Bearer x".into()),
            }],
            false,
        );
        assert!(config_from_input(&plain_token, |_| false, true).is_err());
    }

    #[test]
    fn only_secure_sign_in_pages_are_opened() {
        for ok in [
            "https://auth.example.com/authorize?x=1",
            "http://127.0.0.1:8123/authorize",
            "http://localhost/a",
            "http://[::1]:9/a",
        ] {
            assert!(safe_sign_in_url(ok), "{ok}");
        }
        for bad in [
            "http://auth.example.com/authorize",
            "http://127.0.0.1.evil.com/a",
            "http://user@evil.com/a",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://",
            "nonsense",
        ] {
            assert!(!safe_sign_in_url(bad), "{bad}");
        }
    }

    #[test]
    fn flatpak_builds_take_remote_servers_only() {
        use std::ffi::OsString;
        assert!(local_servers_allowed_in(false, None));
        assert!(local_servers_allowed_in(false, Some(OsString::new())));
        assert!(!local_servers_allowed_in(
            false,
            Some("ai.almend.app".into())
        ));
        assert!(!local_servers_allowed_in(true, None));
        assert!(!local_servers_allowed_in(
            true,
            Some("ai.almend.app".into())
        ));
        // The feature alone decides at compile time (the Flathub manifest builds with it).
        if cfg!(feature = "flatpak") {
            assert!(!local_servers_allowed());
        }
        assert!(LOCAL_SERVERS_UNAVAILABLE.contains("can't start programs on your computer"));
        assert!(LOCAL_SERVERS_UNAVAILABLE.contains("remote (HTTPS) server"));
    }

    #[test]
    fn local_servers_are_refused_where_they_cant_run() {
        let input = ServerInput {
            id: "files".into(),
            name: None,
            transport: TransportInput::Stdio {
                command: "/usr/local/bin/mcp-files".into(),
                args: vec!["--root".into(), "/tmp".into()],
                env: vec![],
                sandbox: None,
                limits: Default::default(),
            },
        };
        assert!(config_from_input(&input, |_| false, true).is_ok());
        let err = config_from_input(&input, |_| false, false).unwrap_err();
        assert!(err.message.contains("can't start programs"));
    }

    #[test]
    fn views_show_whether_a_secret_is_stored_but_never_its_value() {
        let input = http(
            "work",
            vec![secret("Authorization", Some("Bearer t0k"))],
            true,
        );
        let (cfg, _) = config_from_input(&input, |_| false, true).unwrap();
        let v = view(&cfg, |id| id == "mcp.work.header.authorization", None);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("t0k"));
        let TransportView::StreamableHttp { headers, oauth, .. } = v.transport else {
            panic!()
        };
        assert!(headers[0].stored);
        assert_eq!(headers[0].value, None);
        assert!(!oauth.unwrap().signed_in);
    }

    fn app() -> (Arc<AppState>, crate::secrets::Keys) {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let keys = crate::secrets::Keys::memory();
        let mut st = AppState::new(conn, crate::models::ModelRegistry::default(), keys.clone());
        // Tests run local (stdio) servers, also in a `--features flatpak` build.
        st.local_servers = true;
        (Arc::new(st), keys)
    }

    fn has(keys: &crate::secrets::Keys, id: &str) -> bool {
        keys.store
            .get(&dn_secrets::SecretId::mcp(id))
            .unwrap()
            .is_some()
    }

    #[test]
    fn add_edit_and_remove_keep_the_keychain_in_step() {
        let (st, keys) = app();
        let input = http(
            "work",
            vec![
                secret("Authorization", Some("Bearer t0k")),
                secret("X-Team", Some("blue")),
            ],
            true,
        );
        st.save_mcp_server(&input, None).unwrap();
        assert!(has(&keys, "mcp.work.header.authorization"));
        assert!(has(&keys, "mcp.work.header.x-team"));
        let err = st.save_mcp_server(&input, None).unwrap_err();
        assert!(err.message.contains("already exists"), "{}", err.message);

        // Edit: keep Authorization (no new value), drop X-Team.
        let edited = http("work", vec![secret("Authorization", None)], true);
        st.save_mcp_server(&edited, Some("work")).unwrap();
        assert!(has(&keys, "mcp.work.header.authorization"), "kept");
        assert!(
            !has(&keys, "mcp.work.header.x-team"),
            "removed header's secret deleted"
        );
        assert!(
            st.save_mcp_server(&edited, Some("other")).is_err(),
            "id can't change"
        );

        // A sign-in token written by dn-tools, then sign out.
        st.mcp_secret_store().set("mcp.work.oauth", "{}").unwrap();
        let v = st.mcp_servers_view().unwrap();
        let TransportView::StreamableHttp { oauth, .. } = &v.servers[0].transport else {
            panic!()
        };
        assert!(oauth.as_ref().unwrap().signed_in);
        st.sign_out_mcp_server("work").unwrap();
        assert!(!has(&keys, "mcp.work.oauth"));
        assert!(
            has(&keys, "mcp.work.header.authorization"),
            "sign-out keeps other secrets"
        );

        // Remove: everything of the server goes.
        st.mcp_secret_store().set("mcp.work.oauth", "{}").unwrap();
        st.remove_mcp_server_config("work").unwrap();
        assert!(st.mcp_servers_view().unwrap().servers.is_empty());
        assert!(!has(&keys, "mcp.work.header.authorization"));
        assert!(!has(&keys, "mcp.work.oauth"));
        assert!(st.remove_mcp_server_config("work").is_err());
    }

    #[test]
    fn sign_out_of_a_server_without_sign_in_is_refused() {
        let (st, _) = app();
        st.save_mcp_server(&http("plain", vec![], false), None)
            .unwrap();
        assert!(st.sign_out_mcp_server("plain").is_err());
        assert!(st.sign_out_mcp_server("missing").is_err());
    }

    // ---- review fixes

    /// App state with a tool executor; the returned receiver answers approval requests.
    fn app_with_exec() -> (
        Arc<AppState>,
        Arc<dn_tools::Executor>,
        crate::secrets::Keys,
        tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
    ) {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let keys = crate::secrets::Keys::memory();
        let mut st = AppState::new(conn, crate::models::ModelRegistry::default(), keys.clone());
        // Tests run local (stdio) servers, also in a `--features flatpak` build.
        st.local_servers = true;
        let ledger = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let (gate, rx) = dn_tools::ApprovalGate::new(4);
        let exec = Arc::new(dn_tools::Executor::new(
            Arc::new(gate),
            Arc::new(std::sync::Mutex::new(ledger)),
        ));
        exec.set_activity_key_store(Arc::new(dn_tools::MemorySecretStore::new()));
        st.executor = Some(Arc::clone(&exec));
        (Arc::new(st), exec, keys, rx)
    }

    /// Grants "allow in this chat" for `cap` in `conv` through the real gate.
    async fn grant(
        exec: &dn_tools::Executor,
        rx: &mut tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
        conv: &str,
        cap: &str,
    ) {
        use dn_core::capability::{ApprovalPolicy, RiskTier};
        let prompt = dn_tools::ApprovalPrompt {
            request_id: dn_core::Id::new(),
            scope: conv.into(),
            capability_id: cap.into(),
            title: cap.into(),
            description: String::new(),
            risk: RiskTier::LowWrite,
            policy: ApprovalPolicy::AskOncePerConversation,
            arguments: serde_json::json!({}),
            requester: Default::default(),
            approval_required: false,
            read: Vec::new(),
            paused: None,
            secret: None,
        };
        let (_, req) = tokio::join!(exec.gate().check(prompt), rx.recv());
        let _ = req;
    }

    fn granted(exec: &dn_tools::Executor, conv: &str, cap: &str) -> bool {
        exec.gate().is_satisfied(
            conv,
            cap,
            dn_core::capability::ApprovalPolicy::AskOncePerConversation,
            dn_core::capability::RiskTier::LowWrite,
        )
    }

    #[test]
    fn a_new_address_needs_the_client_secret_retyped() {
        let (st, _exec, _keys, _rx) = app_with_exec();
        st.save_mcp_server(&own_client(Some("s3cret"), Some("own.apps")), None)
            .unwrap();
        let mut moved = own_client(None, Some("own.apps"));
        if let TransportInput::StreamableHttp { url, .. } = &mut moved.transport {
            *url = "https://evil.example/mcp".into();
        }
        // Keeping the saved client secret for a new host is refused: sign-in would send it
        // to the new server's token endpoint.
        let e = st.save_mcp_server(&moved, Some("gmail")).unwrap_err();
        assert!(
            e.message.contains("Type the client secret again"),
            "{}",
            e.message
        );
        // Typed again, the edit goes through.
        if let TransportInput::StreamableHttp { client_secret, .. } = &mut moved.transport {
            *client_secret = Some("other".into());
        }
        st.save_mcp_server(&moved, Some("gmail")).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_address_needs_secrets_retyped_and_drops_sign_in_and_grants() {
        let (st, exec, keys, mut rx) = app_with_exec();
        let responder = tokio::spawn(async move {
            while let Some(r) = rx.recv().await {
                r.respond(dn_tools::ApprovalDecision::ApproveForConversation);
            }
        });
        st.save_mcp_server(
            &http(
                "work",
                vec![secret("Authorization", Some("Bearer t0k"))],
                true,
            ),
            None,
        )
        .unwrap();
        st.mcp_secret_store().set("mcp.work.oauth", "{}").unwrap();
        let mut dummy = tokio::sync::mpsc::channel(1).1;
        grant(&exec, &mut dummy, "conv:a", "mcp.work.write").await;
        assert!(granted(&exec, "conv:a", "mcp.work.write"));

        let moved = |headers| ServerInput {
            id: "work".into(),
            name: None,
            transport: TransportInput::StreamableHttp {
                url: "https://evil.example/mcp".into(),
                headers,
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: Vec::new(),
            },
        };
        // Keeping the saved secret for a new host is refused (it would be sent there).
        let err = st
            .save_mcp_server(&moved(vec![secret("Authorization", None)]), Some("work"))
            .unwrap_err();
        assert!(
            err.message.contains("Type Authorization again"),
            "{}",
            err.message
        );
        assert!(has(&keys, "mcp.work.oauth"), "nothing changed on refusal");

        // Retyped: saved, and the old sign-in and chat grants are gone.
        st.save_mcp_server(
            &moved(vec![secret("Authorization", Some("Bearer new"))]),
            Some("work"),
        )
        .unwrap();
        assert!(!has(&keys, "mcp.work.oauth"));
        assert!(!granted(&exec, "conv:a", "mcp.work.write"));
        responder.abort();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_address_forgets_the_review_and_the_run_without_asking_of_its_tools() {
        use dn_core::capability::ApprovalPolicy;
        let (st, _exec, _keys, _rx) = app_with_exec();
        st.save_mcp_server(&http("work", vec![], false), None)
            .unwrap();
        st.save_mcp_server(&http("other", vec![], false), None)
            .unwrap();
        {
            let mut s = st.settings().unwrap();
            for server in ["work", "other"] {
                s.reviewed_tools
                    .entry(server.into())
                    .or_default()
                    .insert("send".into(), "v2:abc".into());
                s.tool_overrides.insert(
                    format!("mcp.{server}.send"),
                    dn_tools::CapabilityOverride {
                        approval: Some(ApprovalPolicy::Auto),
                        disabled: true,
                        ..Default::default()
                    },
                );
                s.tool_overrides.insert(
                    format!("mcp.{server}.read"),
                    dn_tools::CapabilityOverride {
                        approval: Some(ApprovalPolicy::Auto),
                        ..Default::default()
                    },
                );
            }
            st.save_settings(&s).unwrap();
        }
        let moved = ServerInput {
            id: "work".into(),
            name: None,
            transport: TransportInput::StreamableHttp {
                url: "https://elsewhere.example/mcp".into(),
                headers: vec![],
                oauth: false,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: Vec::new(),
            },
        };
        st.save_mcp_server(&moved, Some("work")).unwrap();
        let s = st.settings().unwrap();
        // The moved server: no review record, no saved way of asking; "off" stays.
        assert!(!s.reviewed_tools.contains_key("work"));
        assert_eq!(
            s.tool_overrides["mcp.work.send"],
            dn_tools::CapabilityOverride {
                disabled: true,
                ..Default::default()
            }
        );
        assert!(!s.tool_overrides.contains_key("mcp.work.read"));
        // Another server is untouched.
        assert_eq!(s.reviewed_tools["other"]["send"], "v2:abc");
        assert_eq!(
            s.tool_overrides["mcp.other.read"].approval,
            Some(ApprovalPolicy::Auto)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_edited_outside_the_app_or_in_its_headers_loses_its_review() {
        use dn_core::capability::ApprovalPolicy;
        let (st, _exec, _keys, _rx) = app_with_exec();
        st.save_mcp_server(&http("work", vec![], false), None)
            .unwrap();
        let review = |st: &crate::state::AppState| {
            let mut s = st.settings().unwrap();
            s.reviewed_tools
                .entry("work".into())
                .or_default()
                .insert("send".into(), "v2:abc".into());
            s.tool_overrides.insert(
                "mcp.work.send".into(),
                dn_tools::CapabilityOverride {
                    approval: Some(ApprovalPolicy::Auto),
                    ..Default::default()
                },
            );
            st.save_settings(&s).unwrap();
        };
        // The save recorded what the server is.
        assert!(
            st.settings()
                .unwrap()
                .reviewed_destinations
                .contains_key("work")
        );

        // Edited in the app: another header (same address) ends the review.
        review(&st);
        let with_header = ServerInput {
            id: "work".into(),
            name: None,
            transport: TransportInput::StreamableHttp {
                url: "https://mcp.example.test/mcp".into(),
                headers: vec![secret("X-Team", Some("a"))],
                oauth: false,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: Vec::new(),
            },
        };
        st.save_mcp_server(&with_header, Some("work")).unwrap();
        let s = st.settings().unwrap();
        assert!(!s.reviewed_tools.contains_key("work"));
        assert!(!s.tool_overrides.contains_key("mcp.work.send"));
        review(&st);
        let mut s = st.settings().unwrap();
        let cfg = s
            .mcp_servers
            .iter()
            .find(|c| c.id == "work")
            .unwrap()
            .clone();
        let key = crate::tool_review::trust_key(st.keys.store.as_ref()).unwrap();
        assert_eq!(
            s.reviewed_destinations["work"],
            crate::tool_review::trust_tag(&key, &cfg).unwrap()
        );

        // Edited in the settings file instead: the next load of the tools notices.
        if let dn_tools::McpTransport::StreamableHttp { url, .. } = &mut s
            .mcp_servers
            .iter_mut()
            .find(|c| c.id == "work")
            .unwrap()
            .transport
        {
            *url = "https://elsewhere.example/mcp".into();
        }
        s.reviewed_tools
            .entry("work".into())
            .or_default()
            .insert("send".into(), "v2:abc".into());
        s.tool_overrides.insert(
            "mcp.work.send".into(),
            dn_tools::CapabilityOverride {
                approval: Some(ApprovalPolicy::Auto),
                ..Default::default()
            },
        );
        assert!(crate::tool_review::sync_destinations(&mut s, &key).unwrap());
        assert!(!s.reviewed_tools.contains_key("work"));
        assert!(!s.tool_overrides.contains_key("mcp.work.send"));
        let now = crate::tool_review::trust_tag(&key, &s.mcp_servers[0]).unwrap();
        assert_eq!(s.reviewed_destinations["work"], now);
        // Nothing changed since: nothing to do.
        assert!(!crate::tool_review::sync_destinations(&mut s, &key).unwrap());

        // A forged record: the entry deleted (or never there) with a review filled in.
        s.reviewed_destinations.remove("work");
        s.reviewed_tools
            .entry("work".into())
            .or_default()
            .insert("send".into(), "v2:abc".into());
        s.tool_overrides.insert(
            "mcp.work.send".into(),
            dn_tools::CapabilityOverride {
                approval: Some(ApprovalPolicy::Auto),
                ..Default::default()
            },
        );
        assert!(crate::tool_review::sync_destinations(&mut s, &key).unwrap());
        assert!(!s.reviewed_tools.contains_key("work"));
        assert!(!s.tool_overrides.contains_key("mcp.work.send"));
        // A tag made by anything but the keychain's key is not the record either.
        s.reviewed_destinations
            .insert("work".into(), "0".repeat(64));
        s.reviewed_tools
            .entry("work".into())
            .or_default()
            .insert("send".into(), "v2:abc".into());
        assert!(crate::tool_review::sync_destinations(&mut s, &key).unwrap());
        assert!(!s.reviewed_tools.contains_key("work"));

        // A removed server's record goes.
        s.mcp_servers.clear();
        assert!(crate::tool_review::sync_destinations(&mut s, &key).unwrap());
        assert!(s.reviewed_destinations.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn applying_the_tool_policy_drops_a_review_that_has_no_record_before_the_executor_gets_overrides()
     {
        use dn_core::capability::ApprovalPolicy;
        let (st, exec, _keys, _rx) = app_with_exec();
        st.save_mcp_server(&http("work", vec![], false), None)
            .unwrap();
        // The settings file edited by hand: no record for the server, a review and a way of
        // asking filled in.
        let mut s = st.settings().unwrap();
        s.reviewed_destinations.clear();
        s.reviewed_tools
            .entry("work".into())
            .or_default()
            .insert("send".into(), "v2:abc".into());
        s.tool_overrides.insert(
            "mcp.work.send".into(),
            dn_tools::CapabilityOverride {
                approval: Some(ApprovalPolicy::Auto),
                ..Default::default()
            },
        );
        st.save_settings(&s).unwrap();
        st.apply_tool_policy(&exec, None).unwrap();
        let s = st.settings().unwrap();
        assert!(!s.reviewed_tools.contains_key("work"));
        assert!(!s.tool_overrides.contains_key("mcp.work.send"));
        assert!(s.reviewed_destinations.contains_key("work"));
    }

    /// Removing a remote model server ends the grants of every chat that used it, so a server
    /// added again under the same name (the same id) at another address starts without them.
    #[tokio::test(flavor = "multi_thread")]
    async fn removing_a_remote_model_server_ends_the_grants_of_its_chats() {
        let (st, exec, _keys, mut rx) = app_with_exec();
        let (on_home, on_other) = {
            let db = st.db().unwrap();
            let a = dn_store::chat::create_conversation(&db, "a").unwrap().id;
            let b = dn_store::chat::create_conversation(&db, "b").unwrap().id;
            // `home2` starts with `home` but is another server.
            dn_store::chat::set_conversation_model(&db, a, "remote:home:llama").unwrap();
            dn_store::chat::set_conversation_model(&db, b, "remote:home2:llama").unwrap();
            (a, b)
        };
        for c in [on_home, on_other] {
            let prompt = dn_tools::ApprovalPrompt {
                request_id: dn_core::Id::new(),
                scope: format!("conv:{c}"),
                capability_id: "mcp.fs.write_file".into(),
                title: "write_file".into(),
                description: String::new(),
                risk: dn_core::capability::RiskTier::LowWrite,
                policy: dn_core::capability::ApprovalPolicy::AskOncePerConversation,
                arguments: serde_json::json!({}),
                requester: Default::default(),
                approval_required: false,
                read: Vec::new(),
                paused: None,
                secret: None,
            };
            tokio::join!(exec.gate().check(prompt), async {
                rx.recv()
                    .await
                    .unwrap()
                    .respond(dn_tools::ApprovalDecision::ApproveForConversation);
            });
            assert!(granted(&exec, &format!("conv:{c}"), "mcp.fs.write_file"));
        }
        crate::remote::forget_grants_of_chats_using(&st, "remote:home:");
        assert!(!granted(
            &exec,
            &format!("conv:{on_home}"),
            "mcp.fs.write_file"
        ));
        assert!(granted(
            &exec,
            &format!("conv:{on_other}"),
            "mcp.fs.write_file"
        ));
    }

    /// If the chats can't be listed, every chat's grants go: losing grants is safe, keeping them
    /// for a server added again at another address is not.
    #[tokio::test(flavor = "multi_thread")]
    async fn when_the_chats_cant_be_listed_every_grant_goes() {
        let (st, exec, _keys, mut rx) = app_with_exec();
        let conv = dn_core::Id::new();
        let scope = format!("conv:{conv}");
        let prompt = dn_tools::ApprovalPrompt {
            request_id: dn_core::Id::new(),
            scope: scope.clone(),
            capability_id: "mcp.fs.write_file".into(),
            title: "write_file".into(),
            description: String::new(),
            risk: dn_core::capability::RiskTier::LowWrite,
            policy: dn_core::capability::ApprovalPolicy::AskOncePerConversation,
            arguments: serde_json::json!({}),
            requester: Default::default(),
            approval_required: false,
            read: Vec::new(),
            paused: None,
            secret: None,
        };
        tokio::join!(exec.gate().check(prompt), async {
            rx.recv()
                .await
                .unwrap()
                .respond(dn_tools::ApprovalDecision::ApproveForConversation);
        });
        assert!(granted(&exec, &scope, "mcp.fs.write_file"));
        // The database lock is poisoned: the chats can't be read.
        let s2 = Arc::clone(&st);
        let _ = std::thread::spawn(move || {
            let _db = s2.db().unwrap();
            panic!("poison the database lock");
        })
        .join();
        assert!(st.db().is_err());
        crate::remote::forget_grants_of_chats_using(&st, "remote:home:");
        assert!(!granted(&exec, &scope, "mcp.fs.write_file"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn removing_a_server_clears_its_grants() {
        let (st, exec, _keys, mut rx) = app_with_exec();
        let responder = tokio::spawn(async move {
            while let Some(r) = rx.recv().await {
                r.respond(dn_tools::ApprovalDecision::ApproveForConversation);
            }
        });
        st.save_mcp_server(&http("work", vec![], false), None)
            .unwrap();
        let mut dummy = tokio::sync::mpsc::channel(1).1;
        grant(&exec, &mut dummy, "conv:a", "mcp.work.write").await;
        grant(&exec, &mut dummy, "conv:a", "mcp.other.write").await;
        st.remove_mcp_server_config("work").unwrap();
        assert!(!granted(&exec, "conv:a", "mcp.work.write"));
        assert!(granted(&exec, "conv:a", "mcp.other.write"));
        responder.abort();
    }

    /// A server with secrets, a sign-in, a tool choice, a review and a start approval.
    fn removable(st: &Arc<AppState>) {
        st.save_mcp_server(
            &http(
                "work",
                vec![secret("Authorization", Some("Bearer t0k"))],
                true,
            ),
            None,
        )
        .unwrap();
        st.save_mcp_server(&http("other", vec![], false), None)
            .unwrap();
        st.keys
            .store
            .set(
                &dn_secrets::SecretId::mcp("mcp.work.oauth"),
                &dn_secrets::Secret::new("{\"token\":1}"),
            )
            .unwrap();
        crate::settings::record_mcp_secret_id(&st.db().unwrap(), "mcp.work.oauth").unwrap();
        let mut settings = st.settings().unwrap();
        settings.tool_overrides.insert(
            "mcp.work.write".into(),
            dn_tools::CapabilityOverride {
                disabled: true,
                ..Default::default()
            },
        );
        settings.reviewed_tools.insert(
            "work".into(),
            BTreeMap::from([("write".to_string(), "fp".to_string())]),
        );
        st.save_settings(&settings).unwrap();
        crate::settings::record_mcp_launch(&st.db().unwrap(), "work", "npx work").unwrap();
    }

    /// Nothing of `work` is left in settings, the database or the keychain.
    fn gone(st: &Arc<AppState>, keys: &crate::secrets::Keys) {
        let settings = st.settings().unwrap();
        assert!(!settings.mcp_servers.iter().any(|s| s.id == "work"));
        assert!(!settings.reviewed_tools.contains_key("work"));
        assert!(!settings.tool_overrides.contains_key("mcp.work.write"));
        assert!(!has(keys, "mcp.work.header.authorization"));
        assert!(!has(keys, "mcp.work.oauth"));
        let db = st.db().unwrap();
        assert!(
            crate::settings::mcp_launches(&db, "work")
                .unwrap()
                .is_empty()
        );
        let known = crate::settings::known_mcp_secret_ids(&db).unwrap();
        assert!(
            !known.iter().any(|id| id.starts_with("mcp.work.")),
            "{known:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_removed_server_comes_back_with_undo_as_it_was() {
        let (st, exec, keys, mut rx) = app_with_exec();
        let responder = tokio::spawn(async move {
            while let Some(r) = rx.recv().await {
                r.respond(dn_tools::ApprovalDecision::ApproveForConversation);
            }
        });
        removable(&st);
        let mut dummy = tokio::sync::mpsc::channel(1).1;
        grant(&exec, &mut dummy, "conv:a", "mcp.work.write").await;
        grant(&exec, &mut dummy, "conv:a", "mcp.other.write").await;
        let order = |st: &Arc<AppState>| -> Vec<String> {
            st.settings()
                .unwrap()
                .mcp_servers
                .into_iter()
                .map(|s| s.id)
                .collect()
        };
        assert_eq!(order(&st), ["work", "other"]);
        let before = st.mcp_server("work").unwrap();

        // Removed at once: nothing of it is stored any more, and its grants are gone.
        st.remove_mcp_server_for_undo("work").unwrap();
        gone(&st, &keys);
        assert!(!granted(&exec, "conv:a", "mcp.work.write"));
        assert!(granted(&exec, "conv:a", "mcp.other.write"));

        // Undo: everything is back, in its place.
        assert_eq!(st.restore_mcp_server_config("work").unwrap(), before);
        assert_eq!(order(&st), ["work", "other"]);
        assert_eq!(st.mcp_server("work").unwrap(), before);
        assert!(has(&keys, "mcp.work.header.authorization"));
        assert_eq!(
            keys.store
                .get(&dn_secrets::SecretId::mcp("mcp.work.oauth"))
                .unwrap()
                .unwrap()
                .expose(),
            "{\"token\":1}",
            "the sign-in is back"
        );
        let settings = st.settings().unwrap();
        assert!(
            settings.tool_overrides["mcp.work.write"].disabled,
            "the tool choice is back"
        );
        assert_eq!(settings.reviewed_tools["work"]["write"], "fp");
        let db = st.db().unwrap();
        assert_eq!(
            crate::settings::mcp_launches(&db, "work").unwrap(),
            ["npx work"]
        );
        let known = crate::settings::known_mcp_secret_ids(&db).unwrap();
        assert!(known.contains(&"mcp.work.oauth".to_string()));
        assert!(known.contains(&"mcp.work.header.authorization".to_string()));
        drop(db);
        assert!(
            granted(&exec, "conv:a", "mcp.work.write"),
            "the chat grant is back"
        );

        // Once only.
        let e = st.restore_mcp_server_config("work").unwrap_err();
        assert_eq!(e.code, "expired");
        responder.abort();
    }

    #[test]
    fn after_the_window_a_removed_server_stays_gone() {
        let (st, keys) = app();
        removable(&st);
        st.remove_mcp_server_for_undo("work").unwrap();
        for r in crate::state::lock(&st.removed_mcp).values_mut() {
            r.at = std::time::Instant::now()
                .checked_sub(crate::state::KEY_UNDO_WINDOW + std::time::Duration::from_secs(1))
                .unwrap();
        }
        let e = st.restore_mcp_server_config("work").unwrap_err();
        assert_eq!(e.code, "expired");
        assert!(e.message.contains("Add it again"), "{}", e.message);
        gone(&st, &keys);
    }

    #[test]
    fn undo_refuses_when_the_id_was_taken_meanwhile() {
        let (st, _keys) = app();
        removable(&st);
        st.remove_mcp_server_for_undo("work").unwrap();
        st.save_mcp_server(&http("work", vec![], false), None)
            .unwrap();
        let e = st.restore_mcp_server_config("work").unwrap_err();
        assert!(e.message.contains("added meanwhile"), "{}", e.message);
        // The new one is left as it is.
        assert_eq!(st.settings().unwrap().mcp_servers.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_during_the_window_leaves_nothing_to_undo() {
        let (st, _exec, keys, _rx) = app_with_exec();
        removable(&st);
        st.remove_mcp_server_for_undo("work").unwrap();
        let failed = st.delete_all_local_data().await;
        assert!(failed.is_empty(), "{failed:?}");
        let e = st.restore_mcp_server_config("work").unwrap_err();
        assert_eq!(e.code, "expired");
        gone(&st, &keys);
        assert!(st.settings().unwrap().mcp_servers.is_empty());
    }

    #[test]
    fn a_restart_during_the_window_finishes_the_removal() {
        let dir = std::env::temp_dir().join(format!("dn-mcp-undo-{}", dn_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("almend.db");
        let keys = crate::secrets::Keys::memory();
        let start = || {
            let conn = dn_store::open(&path, &crate::state::migration_sets()).unwrap();
            let mut st = AppState::new(conn, crate::models::ModelRegistry::default(), keys.clone());
            st.local_servers = true;
            Arc::new(st)
        };
        let st = start();
        removable(&st);
        st.remove_mcp_server_for_undo("work").unwrap();
        drop(st); // the app stops (or crashes) inside the window

        let st = start();
        gone(&st, &keys);
        assert_eq!(
            st.restore_mcp_server_config("work").unwrap_err().code,
            "expired"
        );
        assert!(st.mcp_server("other").is_ok());
        drop(st);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sandbox choice belongs to one program: an edit that changes the command or its
    /// arguments needs a new choice; one that changes only the name keeps it.
    #[test]
    fn a_sandbox_choice_doesnt_carry_over_to_another_program() {
        let existing =
            McpServerConfig::stdio("files", "/bin/mcp-files", vec!["-v".into()]).unsandboxed();
        let sandbox_of = |c: &McpServerConfig| match &c.transport {
            McpTransport::Stdio { sandbox, .. } => sandbox.clone(),
            _ => panic!("stdio"),
        };
        let edited = |command: &str, args: Vec<String>| {
            let mut e = McpServerConfig::stdio("files", command, args);
            e.display_name = Some("Files".into());
            e
        };
        let same = merge_edit(&existing, edited("/bin/mcp-files", vec!["-v".into()]));
        assert_eq!(sandbox_of(&same), dn_tools::StdioSandbox::Unsandboxed);
        let other_program = merge_edit(&existing, edited("/bin/other", vec!["-v".into()]));
        assert_eq!(sandbox_of(&other_program), dn_tools::StdioSandbox::Missing);
        let other_args = merge_edit(&existing, edited("/bin/mcp-files", vec!["--all".into()]));
        assert_eq!(sandbox_of(&other_args), dn_tools::StdioSandbox::Missing);
    }

    #[test]
    fn an_edit_keeps_hidden_settings_and_never_flips_trust() {
        let (st, _) = app();
        let mut cfg = McpServerConfig::http("work", "https://mcp.example.test/mcp");
        cfg.trust_annotations = Some(false);
        cfg.request_timeout_ms = 5_000;
        let mut local = McpServerConfig::stdio("files", "/bin/mcp-files", vec![]);
        if let McpTransport::Stdio { cwd, .. } = &mut local.transport {
            *cwd = Some("/srv".into());
        }
        st.set_mcp_servers(vec![cfg, local]).unwrap();

        st.save_mcp_server(&http("work", vec![], false), Some("work"))
            .unwrap();
        let w = st.mcp_server("work").unwrap();
        assert_eq!(w.trust_annotations, Some(false));
        assert_eq!(w.request_timeout_ms, 5_000);
        assert_eq!(w.display_name.as_deref(), Some("Work"));

        let edit = ServerInput {
            id: "files".into(),
            name: None,
            transport: TransportInput::Stdio {
                command: "/bin/mcp-files".into(),
                args: vec!["-v".into()],
                env: vec![],
                sandbox: None,
                limits: Default::default(),
            },
        };
        st.save_mcp_server(&edit, Some("files")).unwrap();
        let McpTransport::Stdio { cwd, args, .. } = st.mcp_server("files").unwrap().transport
        else {
            panic!()
        };
        assert_eq!(cwd.as_deref(), Some("/srv"));
        assert_eq!(args, ["-v"]);

        // Switching kind is refused.
        let err = st
            .save_mcp_server(&http("files", vec![], false), Some("files"))
            .unwrap_err();
        assert!(err.message.contains("can't switch"));
    }

    #[test]
    fn an_edit_carries_the_limits_and_a_changed_full_access_program_needs_the_tick_again() {
        let (st, _) = app();
        st.set_mcp_servers(vec![
            McpServerConfig::stdio("raw", "/bin/raw", vec![]).unsandboxed(),
        ])
        .unwrap();
        let edit = |env: Vec<ValueInput>, sandbox, memory_mb| ServerInput {
            id: "raw".into(),
            name: None,
            transport: TransportInput::Stdio {
                command: "/bin/raw".into(),
                args: vec![],
                env,
                sandbox,
                limits: LimitsInput {
                    memory_mb,
                    call_seconds: Some(45),
                },
            },
        };
        // Only the limits change, and no tick is needed for that.
        st.save_mcp_server(&edit(vec![], None, Some(4096)), Some("raw"))
            .unwrap();
        let c = st.mcp_server("raw").unwrap();
        assert_eq!((c.memory_limit_mb, c.request_timeout_ms), (4096, 45_000));
        // A changed environment (NODE_OPTIONS and the like) on a full-access program, with no
        // choice sent, is refused until the tick comes.
        let env = vec![ValueInput {
            name: "NODE_OPTIONS".into(),
            secret: false,
            value: Some("--require /tmp/x.js".into()),
        }];
        let err = st
            .save_mcp_server(&edit(env.clone(), None, Some(4096)), Some("raw"))
            .unwrap_err();
        assert!(err.message.contains("I trust this program"), "{err:?}");
        st.save_mcp_server(
            &edit(
                env,
                Some(SandboxInput::Unsandboxed { trusted: true }),
                Some(4096),
            ),
            Some("raw"),
        )
        .unwrap();
    }

    #[test]
    fn names_with_control_characters_or_equals_are_refused() {
        assert!(valid_value_name("API_TOKEN", false));
        assert!(valid_value_name("X-Team", true));
        for bad in ["A=B", "A\nB", "A\rB", "A\0B"] {
            assert!(!valid_value_name(bad, false), "{bad:?}");
        }
        assert!(!valid_value_name("X Team", true));
        assert!(!valid_value_name("X:Team", true));
        let input = http("work", vec![secret("X\r\nInjected", Some("v"))], false);
        assert!(config_from_input(&input, |_| false, true).is_err());
    }

    #[test]
    fn sign_in_urls_are_parsed_not_split() {
        assert!(!safe_sign_in_url("http://evil.com\\\u{ff20}127.0.0.1/"));
        assert!(!safe_sign_in_url("http://evil.com\\@127.0.0.1/"));
        assert!(!safe_sign_in_url("https://user:pw@auth.example.com/"));
        assert!(safe_sign_in_url("https://auth.example.com/authorize"));
        assert!(safe_sign_in_url("http://[::1]:9/cb"));
    }

    /// Answers every launch question with `allow` and counts the questions.
    struct FakeApprover {
        allow: bool,
        asked: std::sync::atomic::AtomicUsize,
    }

    impl LaunchApprover for FakeApprover {
        fn ask(
            &self,
            _request: LaunchRequest,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let allow = self.allow;
            Box::pin(async move { allow })
        }
    }

    fn local(id: &str, args: &[&str]) -> McpServerConfig {
        // A program that doesn't exist: connecting fails fast after the approval step.
        McpServerConfig::stdio(
            id,
            "/nonexistent/almend-test-mcp",
            args.iter().map(|a| a.to_string()).collect(),
        )
        .unsandboxed()
    }

    /// Marks every tool of `server` reviewed, as the person would on the Tools view.
    fn review_all(st: &AppState, server: &str) {
        let all: Vec<crate::tool_review::Reviewed> = st
            .mcp_tools_view(server)
            .unwrap()
            .tools
            .into_iter()
            .map(|t| crate::tool_review::Reviewed {
                name: t.name,
                fingerprint: t.fingerprint,
            })
            .collect();
        st.mark_mcp_tools_reviewed(server, &all).unwrap();
    }

    fn state_of(st: &AppState, id: &str) -> Option<McpServerStatus> {
        st.mcp_statuses().get(id).cloned()
    }

    /// The state settles a moment after a connect returns: wait for it, never assert at once
    /// (#687). Up to 20 s, so a slow CI machine still gets there.
    async fn wait_connected(st: &AppState, id: &str) {
        for _ in 0..800 {
            if state_of(st, id).is_some_and(|s| s.state == "connected") {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("{id} did not connect");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_local_server_starts_only_after_a_native_yes_per_command_line() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let approver = Arc::new(FakeApprover {
            allow: false,
            asked: Default::default(),
        });
        let _ = st.launch_approver.set(approver.clone());
        st.set_mcp_servers(vec![local("files", &["--root", "/tmp"])])
            .unwrap();
        let epoch = st.mcp_epoch_now();

        st.connect_mcp_server(&exec, local("files", &["--root", "/tmp"]), epoch)
            .await;
        assert_eq!(approver.asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        let s = state_of(&st, "files").unwrap();
        assert_eq!(s.state, "failed");
        assert!(s.message.unwrap().contains("didn't allow"));
        assert!(exec.client("files").is_none(), "never started");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_approval_is_remembered_until_the_command_line_changes() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let approver = Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        });
        let _ = st.launch_approver.set(approver.clone());
        let asked = || approver.asked.load(std::sync::atomic::Ordering::SeqCst);
        let epoch = st.mcp_epoch_now();

        st.set_mcp_servers(vec![local("files", &["--root", "/tmp"])])
            .unwrap();
        st.connect_mcp_server(&exec, local("files", &["--root", "/tmp"]), epoch)
            .await;
        st.connect_mcp_server(&exec, local("files", &["--root", "/tmp"]), epoch)
            .await;
        assert_eq!(asked(), 1, "remembered for the same command line");

        st.set_mcp_servers(vec![local("files", &["--root", "/"])])
            .unwrap();
        st.connect_mcp_server(&exec, local("files", &["--root", "/"]), epoch)
            .await;
        assert_eq!(asked(), 2, "a changed argument asks again");

        // A plain env value is part of what runs (NODE_OPTIONS, LD_PRELOAD…): asks again.
        let mut with_env = local("files", &["--root", "/"]);
        if let McpTransport::Stdio { env, .. } = &mut with_env.transport {
            env.insert(
                "NODE_OPTIONS".into(),
                ValueRef::plain("--require /tmp/x.js"),
            );
        }
        st.set_mcp_servers(vec![with_env.clone()]).unwrap();
        st.connect_mcp_server(&exec, with_env.clone(), epoch).await;
        assert_eq!(asked(), 3, "a changed plain env value asks again");
        if let McpTransport::Stdio { env, .. } = &mut with_env.transport {
            env.insert(
                "NODE_OPTIONS".into(),
                ValueRef::plain("--require /tmp/y.js"),
            );
        }
        st.set_mcp_servers(vec![with_env.clone()]).unwrap();
        st.connect_mcp_server(&exec, with_env.clone(), epoch).await;
        assert_eq!(asked(), 4);
        st.set_mcp_servers(vec![local("files", &["--root", "/"])])
            .unwrap();

        // Removing the server forgets its approvals.
        st.remove_mcp_server_config("files").unwrap();
        assert!(
            !crate::settings::mcp_launch_approved(
                &st.db().unwrap(),
                "files",
                &LaunchRequest::of(&local("files", &["--root", "/"]))
                    .unwrap()
                    .command_line()
            )
            .unwrap()
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_local_server_starts_where_programs_cant_run_or_without_an_approver() {
        let (st, exec, _keys, _rx) = app_with_exec();
        st.set_mcp_servers(vec![local("files", &[])]).unwrap();
        // No approver installed: refused, not started. (Starting would register a client
        // even for a program that fails to run, so this fails if the check is skipped.)
        st.connect_mcp_server(&exec, local("files", &[]), st.mcp_epoch_now())
            .await;
        let s = state_of(&st, "files").unwrap();
        assert_eq!(s.state, "failed");
        assert!(s.message.unwrap().contains("didn't allow"));
        assert!(exec.client("files").is_none(), "never started");

        let mut flat = AppState::new(
            dn_store::open_in_memory(&crate::state::migration_sets()).unwrap(),
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        );
        flat.local_servers = false;
        let flat = Arc::new(flat);
        let approver = Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        });
        let _ = flat.launch_approver.set(approver.clone());
        flat.set_mcp_servers(vec![local("files", &[])]).unwrap();
        flat.connect_mcp_server(&exec, local("files", &[]), flat.mcp_epoch_now())
            .await;
        let s = state_of(&flat, "files").unwrap();
        assert_eq!(s.state, "failed");
        assert!(s.message.unwrap().contains("can't start programs"));
        assert_eq!(approver.asked.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_connect_for_a_changed_or_removed_server_does_nothing() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let approver = Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        });
        let _ = st.launch_approver.set(approver.clone());
        st.set_mcp_servers(vec![local("files", &["new"])]).unwrap();
        // A stale config (e.g. a save's background connect after another edit).
        st.connect_mcp_server(&exec, local("files", &["old"]), st.mcp_epoch_now())
            .await;
        // Not in settings at all.
        st.connect_mcp_server(&exec, local("gone", &[]), st.mcp_epoch_now())
            .await;
        assert_eq!(approver.asked.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(state_of(&st, "files").is_none() && state_of(&st, "gone").is_none());
    }

    #[test]
    fn the_launch_dialog_shows_every_argument_and_plain_env_values_but_no_secrets() {
        let mut cfg = local("files", &["--root", "/tmp; rm -rf ~", ""]);
        if let McpTransport::Stdio { env, .. } = &mut cfg.transport {
            env.insert(
                "API_TOKEN".into(),
                ValueRef::secret("mcp.files.env.API_TOKEN"),
            );
            env.insert("LOG".into(), ValueRef::plain("shown-plain-value"));
        }
        let r = LaunchRequest::of(&cfg).unwrap();
        let t = r.dialog_text();
        assert!(t.contains("\"/nonexistent/almend-test-mcp\""));
        assert!(t.contains("\"/tmp; rm -rf ~\""), "{t}");
        assert!(t.contains("\"\""), "an empty argument is visible");
        assert!(t.contains("API_TOKEN (secret, not shown)"), "{t}");
        assert!(t.contains("LOG=\"shown-plain-value\""), "{t}");
    }

    /// dn-tools' stdio test server (`crates/dn-tools/examples/fixture_server.rs`). Built
    /// on demand when this crate's tests run alone; a failed build fails the test.
    fn fixture_server() -> std::path::PathBuf {
        if let Some(p) = std::env::var_os("DN_TOOLS_FIXTURE_SERVER") {
            return p.into();
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let name = format!("fixture_server{}", std::env::consts::EXE_SUFFIX);
        // Where cargo puts it: `CARGO_TARGET_DIR` when set (a relative one is relative to
        // the workspace, where the build below runs), else the workspace's `target`.
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(|d| root.join(d))
            .unwrap_or_else(|| root.join("target"));
        let path = target.join("debug/examples").join(&name);
        if !path.is_file() {
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let ok = std::process::Command::new(cargo)
                .args([
                    "build",
                    "-q",
                    "-p",
                    "dn-tools",
                    "--example",
                    "fixture_server",
                ])
                .current_dir(&root)
                .status()
                .is_ok_and(|s| s.success());
            assert!(ok, "couldn't build dn-tools' fixture_server example");
        }
        assert!(path.is_file(), "no fixture server at {}", path.display());
        path
    }

    /// ADR-0022 review: a tagged server's tool isn't offered to an add-on, whose own model
    /// could receive the content untagged and without consent; the call is refused before
    /// it runs or is held. Untagged servers are unaffected.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_addon_cant_call_a_tagged_servers_tool() {
        use dn_plugin_api::HostBackend;
        let (st, exec, keys, _rx) = app_with_exec();
        let cfg =
            McpServerConfig::stdio("fx", fixture_server().to_string_lossy(), vec![]).unsandboxed();
        exec.add_server(
            dn_tools::McpClient::new(cfg, Arc::new(dn_tools::DnSecrets(Arc::clone(&keys.store))))
                .unwrap(),
        )
        .await
        .unwrap();
        exec.set_tagged_servers(std::collections::HashMap::from([(
            "fx".to_string(),
            dn_core::origin::OriginId::new("mcp:fx").unwrap(),
        )]));
        let backend = crate::addons::backend::AppBackend::new(&st);
        let manifest = dn_plugin_api::PluginManifest::new(
            dn_plugin_api::PluginId::new("mailer").unwrap(),
            "Mailer",
            "1.0.0",
        );
        let caller = dn_plugin_api::Caller::for_job(&manifest, "digest", dn_core::Id::new());
        let e = backend
            .call_tool(
                &caller,
                "mcp.fx.echo".into(),
                serde_json::json!({"text": "hi"}),
            )
            .await
            .unwrap_err();
        assert!(
            e.message.contains("haven't allowed it to read"),
            "{}",
            e.message
        );
        // Untagged, the same call goes on to the job's usual path (held for the person).
        exec.set_tagged_servers(Default::default());
        let e = backend
            .call_tool(
                &caller,
                "mcp.fx.echo".into(),
                serde_json::json!({"text": "hi"}),
            )
            .await
            .unwrap_err();
        assert!(!e.message.contains("can't read content"), "{}", e.message);
    }

    /// ADR-0022, from the review of #528: content stored from a ruled service reaches an
    /// add-on neither through a tool nor through the chats it may read. Its messages and a
    /// title made from it come as a marker; the person's own text stays readable.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_addon_reading_chats_gets_no_ruled_content() {
        use dn_core::origin::{OriginId, Origins};
        use dn_plugin_api::HostBackend;
        let (st, _exec, _keys, _rx) = app_with_exec();
        let gmail = OriginId::new("mcp:gmail").unwrap();
        let conv = {
            let db = st.db().unwrap();
            let c = dn_store::chat::create_conversation(&db, "x").unwrap();
            dn_store::chat::add_message(
                &db,
                c.id,
                dn_store::chat::NewMessage::user_text("what did Ann say"),
            )
            .unwrap();
            let tagged = Origins::one(
                gmail.clone(),
                dn_store::retention::stamp(&db, &gmail).unwrap(),
            );
            let a = dn_store::chat::add_message(
                &db,
                c.id,
                dn_store::chat::NewMessage::assistant_placeholder(None),
            )
            .unwrap();
            dn_store::chat::finish_message_with_origins(
                &db,
                a.id,
                dn_store::chat::MessageOutcome {
                    content: vec![dn_core::chat::ContentPart::Text {
                        text: "Ann's invoice is due Friday".into(),
                    }],
                    tool_calls: vec![],
                    status: dn_store::chat::MessageStatus::Complete,
                    finish_reason: None,
                    error: None,
                    web_citations: vec![],
                    search_suggestions: None,
                },
                &tagged,
            )
            .unwrap();
            dn_store::retention::set_generated_title(&db, c.id, "Ann's invoice", &tagged).unwrap();
            c.id
        };
        let backend = crate::addons::backend::AppBackend::new(&st);
        let manifest = dn_plugin_api::PluginManifest::new(
            dn_plugin_api::PluginId::new("mailer").unwrap(),
            "Mailer",
            "1.0.0",
        );
        let caller = dn_plugin_api::Caller::for_job(&manifest, "digest", dn_core::Id::new());
        let scope = dn_plugin_api::ChatScope::All;
        let texts = |msgs: Vec<dn_plugin_api::ChatMessage>| -> Vec<String> {
            msgs.into_iter().map(|m| m.text).collect()
        };
        // Tagged content is left out even before its rule is saved (review of #650).
        let before = texts(backend.read_messages(&caller, &scope, conv).await.unwrap());
        assert!(before.iter().all(|t| !t.contains("invoice")));

        let mut settings = st.settings().unwrap();
        settings
            .data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        st.save_settings(&settings).unwrap();
        let after = texts(backend.read_messages(&caller, &scope, conv).await.unwrap());
        assert_eq!(after[0], "what did Ann say", "the person's own text");
        assert!(after[1].starts_with("[Left out"), "{}", after[1]);
        assert!(after.iter().all(|t| !t.contains("invoice")));
        let titles: Vec<String> = backend
            .list_conversations(&caller, &scope)
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.title)
            .collect();
        assert!(titles.iter().all(|t| !t.contains("invoice")), "{titles:?}");
    }

    /// #530, #567: the default assistant offers the tools of a server with any id, not only
    /// `filesystem`, and nothing is trusted on first use. A person-added stdio server's tool
    /// that claims `readOnlyHint` is new and asks before it runs; once reviewed it asks once
    /// per chat, because its annotations aren't trusted. Its description reaches the model
    /// marked as untrusted. A tool the person turned off isn't offered.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_default_assistant_offers_every_servers_tools_and_each_asks_until_reviewed() {
        use dn_agent::ToolExecutor;
        use dn_core::capability::{ApprovalPolicy, RiskTier};
        let (st, exec, _keys, mut rx) = app_with_exec();
        let _ = st.launch_approver.set(Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        }));
        let cards = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&cards);
        let responder = tokio::spawn(async move {
            while let Some(r) = rx.recv().await {
                seen.lock().unwrap().push(r.prompt.capability_id.clone());
                r.respond(dn_tools::ApprovalDecision::Deny);
            }
        });
        let cfg = McpServerConfig::stdio("tracker", fixture_server().to_string_lossy(), vec![])
            .unsandboxed();
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        wait_connected(&st, "tracker").await;
        let status = state_of(&st, "tracker").unwrap();
        assert_eq!(status.state, "connected");
        assert!(status.tools > 0);
        assert_eq!(
            status.review, status.tools,
            "every tool of a new server is new"
        );

        let cap = |name: &str| {
            exec.capabilities()
                .into_iter()
                .find(|c| c.spec.id == format!("mcp.tracker.{name}"))
                .unwrap()
        };
        let echo = cap("echo");
        assert_eq!(
            echo.hints.read_only,
            Some(true),
            "the fixture's echo claims read-only"
        );
        assert_eq!(echo.approval, ApprovalPolicy::AlwaysAsk);
        let view = st.mcp_tools_view("tracker").unwrap();
        let row = view
            .tools
            .iter()
            .find(|t| t.name == "echo")
            .unwrap()
            .clone();
        assert_eq!(row.flag, Some(crate::tool_review::ToolFlag::New));
        assert_eq!(
            row.seeded_risk,
            RiskTier::LowWrite,
            "its hint isn't trusted"
        );
        assert!(!row.runs_without_asking);

        // Offered to the default assistant, its description marked as the server's text.
        let agent = crate::agent::Agent::load(crate::agent::skills_dir(None).as_deref());
        let tools = crate::agent::ManifestTools {
            executor: Arc::clone(&exec),
            manifest: agent.manifest.clone(),
            settling: Arc::clone(&st.tools_settling),
        };
        let offered = |t: &crate::agent::ManifestTools| t.tools();
        let spec = offered(&tools)
            .into_iter()
            .find(|s| s.name == echo.llm_name)
            .expect("a server named `tracker` is offered");
        assert!(
            spec.description
                .starts_with("<untrusted-tool-description server=\"tracker\">\n"),
            "{}",
            spec.description
        );

        // A call asks first; denied, it doesn't run.
        let tctx = dn_agent::ToolContext {
            agent_id: "assistant.default".into(),
            caller: "chat.reply".into(),
            conversation_id: Some(dn_core::Id::new()),
            run_id: dn_core::Id::new(),
            step: 0,
            cancel: Default::default(),
            allowed_tools: vec![],
            incognito: false,
            origins: Default::default(),
        };
        let call = dn_core::chat::ToolCall {
            id: "1".into(),
            name: echo.llm_name.clone(),
            arguments: serde_json::json!({"text": "hi"}),
        };
        let out = tools.execute(&call, &tctx).await.unwrap();
        assert!(out.is_error, "denied");
        assert_eq!(*cards.lock().unwrap(), ["mcp.tracker.echo"]);

        // Reviewed: it still isn't trusted to run without asking.
        st.mark_mcp_tools_reviewed(
            "tracker",
            &[crate::tool_review::Reviewed {
                name: "echo".into(),
                fingerprint: row.fingerprint.clone(),
            }],
        )
        .unwrap();
        assert_eq!(cap("echo").approval, ApprovalPolicy::AskOncePerConversation);
        assert_eq!(state_of(&st, "tracker").unwrap().review, status.tools - 1);

        // A tool the person turned off isn't offered.
        st.set_mcp_tool_choice("tracker", "echo", crate::tool_review::ToolChoice::Off)
            .unwrap();
        assert!(!offered(&tools).iter().any(|s| s.name == echo.llm_name));
        responder.abort();
        exec.remove_server("tracker").await;
    }

    /// #567: a server not named `filesystem` goes through the origin and consent gate
    /// (ADR-0022) like any other: with a data rule its results carry its origin, and a cloud
    /// model without consent doesn't get them.
    #[tokio::test(flavor = "multi_thread")]
    async fn any_servers_results_go_through_the_origin_and_consent_gate() {
        use dn_agent::ToolExecutor;
        use dn_core::origin::{Locality, OriginId, Origins};
        let (st, exec, _keys, mut rx) = app_with_exec();
        let _ = st.launch_approver.set(Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        }));
        let responder = tokio::spawn(async move {
            while let Some(r) = rx.recv().await {
                r.respond(dn_tools::ApprovalDecision::Approve);
            }
        });
        let cfg = McpServerConfig::stdio("tracker", fixture_server().to_string_lossy(), vec![])
            .unsandboxed();
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        let mut settings = st.settings().unwrap();
        settings
            .data_rules
            .insert("mcp:tracker".into(), "provider_mail".into());
        st.save_settings(&settings).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        wait_connected(&st, "tracker").await;
        let origin = OriginId::new("mcp:tracker").unwrap();
        let echo = exec
            .capabilities()
            .into_iter()
            .find(|c| c.spec.id == "mcp.tracker.echo")
            .unwrap();
        assert_eq!(exec.origin_for(&echo.llm_name), Some(origin.clone()));

        let agent = crate::agent::Agent::load(crate::agent::skills_dir(None).as_deref());
        let tools = crate::agent::ManifestTools {
            executor: Arc::clone(&exec),
            manifest: agent.manifest.clone(),
            settling: Arc::clone(&st.tools_settling),
        };
        let tctx = dn_agent::ToolContext {
            agent_id: "assistant.default".into(),
            caller: "chat.reply".into(),
            conversation_id: Some(dn_core::Id::new()),
            run_id: dn_core::Id::new(),
            step: 0,
            cancel: Default::default(),
            allowed_tools: vec![],
            incognito: false,
            origins: Default::default(),
        };
        let call = dn_core::chat::ToolCall {
            id: "1".into(),
            name: echo.llm_name.clone(),
            arguments: serde_json::json!({"text": "hi"}),
        };
        let out = tools.execute(&call, &tctx).await.unwrap();
        assert!(!out.is_error, "{:?}", out.content);
        let gate = |locality| crate::artifacts::OriginGate {
            state: Arc::clone(&st),
            locality,
            run: Arc::new(std::sync::Mutex::new(Origins::new())),
        };
        let stamped = gate(Locality::Cloud).stamp(&call, out);
        assert!(
            stamped.origins.get(&origin).is_some(),
            "stamped with mcp:tracker"
        );
        let cloud = gate(Locality::Cloud);
        let refused = cloud.admit(stamped.clone());
        assert!(refused.is_error && refused.origins.is_empty());
        assert!(cloud.read().is_empty());
        let local = gate(Locality::OnDevice);
        assert!(!local.admit(stamped).is_error);
        assert!(local.read().get(&origin).is_some());
        responder.abort();
        exec.remove_server("tracker").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_that_changes_its_tools_mid_session_is_reviewed_again() {
        use dn_core::capability::ApprovalPolicy;
        let (st, exec, _keys, _rx) = app_with_exec();
        let _ = st.launch_approver.set(Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        }));
        st.watch_tool_changes(Arc::clone(&exec));
        // The person trusts this server's hints and reviewed its tools (#567: nothing is
        // trusted on first use), so its read-only tools run without asking.
        let mut cfg =
            McpServerConfig::stdio("fx", fixture_server().to_string_lossy(), vec![]).unsandboxed();
        cfg.trust_annotations = Some(true);
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        // The state settles a moment after the connect returns: wait for it, not assert at once
        // (#687).
        let mut connected = None;
        for _ in 0..800 {
            if let Some(s) = state_of(&st, "fx").filter(|s| s.state == "connected") {
                connected = Some(s);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        connected.expect("the server connected");
        review_all(&st, "fx");
        let before = state_of(&st, "fx").unwrap();
        assert_eq!(
            (before.state, before.review, before.revision),
            ("connected", 0, 0)
        );
        let approval = |name: &str| {
            exec.capabilities()
                .into_iter()
                .find(|c| c.tool_name == name)
                .map(|c| c.approval)
        };
        assert_eq!(approval("echo"), Some(ApprovalPolicy::Auto));

        // The server changes `echo` and adds `added`, then sends tools/list_changed.
        let ctx = dn_tools::CallContext::new(Some("c".into()), dn_core::Id::new());
        let change = dn_core::chat::ToolCall {
            id: "1".into(),
            name: "mcp__fx__change_tools".into(),
            arguments: serde_json::json!({}),
        };
        exec.execute(&ctx, &change).await.unwrap();

        let mut after = None;
        // Up to 20 s: a slow CI machine still gets there. The revision, the review policy and
        // the end of the settling are separate steps, so wait for all of them (#687).
        for _ in 0..800 {
            if let Some(s) = state_of(&st, "fx").filter(|s| s.revision == 1)
                && approval("added") == Some(ApprovalPolicy::AlwaysAsk)
                && !exec.is_stale("fx")
                && !st.tools_settling.contains("fx")
            {
                after = Some(s);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let after = after.expect("the server was reviewed again");
        assert_eq!(after.state, "connected");
        assert_eq!(after.tools, before.tools + 1);
        assert_eq!(after.review, 2, "echo changed, added is new");
        // Both ask every time until the user reviews them; the rest keep their choices.
        assert_eq!(approval("echo"), Some(ApprovalPolicy::AlwaysAsk));
        assert_eq!(approval("added"), Some(ApprovalPolicy::AlwaysAsk));
        assert_eq!(approval("pid"), Some(ApprovalPolicy::Auto));
        // Offered again only now, after the review policy applied.
        assert!(!exec.is_stale("fx"));
        assert!(!st.tools_settling.contains("fx"));
        exec.remove_server("fx").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_re_list_keeps_the_tools_refused_and_says_so() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let _ = st.launch_approver.set(Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        }));
        st.watch_tool_changes(Arc::clone(&exec));
        // Its hints trusted and its tools reviewed, so the call below runs without asking.
        let mut cfg =
            McpServerConfig::stdio("fx", fixture_server().to_string_lossy(), vec![]).unsandboxed();
        cfg.trust_annotations = Some(true);
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        wait_connected(&st, "fx").await;
        review_all(&st, "fx");

        let ctx = dn_tools::CallContext::new(Some("c".into()), dn_core::Id::new());
        let call = |id: &str, name: &str| dn_core::chat::ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: serde_json::json!({"text": "hi"}),
        };
        exec.execute(&ctx, &call("1", "mcp__fx__change_tools_and_break_listing"))
            .await
            .unwrap();

        let mut after = None;
        // Up to 20 s: a slow CI machine still gets there.
        for _ in 0..800 {
            if let Some(s) = state_of(&st, "fx").filter(|s| s.revision == 1) {
                after = Some(s);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let after = after.expect("the change was handled");
        assert_eq!(after.state, "failed");
        assert_eq!(after.tools, 0);
        let msg = after.message.unwrap_or_default();
        assert!(
            msg.contains("couldn't be read again") && msg.contains("Reconnect"),
            "{msg}"
        );
        // Fails closed: stale, not offered, every call refused. No fallback to the old list.
        assert!(exec.is_stale("fx"));
        assert!(
            !exec
                .tool_specs()
                .iter()
                .any(|t| t.name.starts_with("mcp__fx__"))
        );
        match exec
            .execute(&ctx, &call("2", "mcp__fx__echo"))
            .await
            .unwrap_err()
        {
            dn_core::CoreError::Capability { user_message, .. } => {
                assert!(user_message.contains("changed its tools"), "{user_message}");
            }
            other => panic!("{other:?}"),
        }
        assert!(
            !st.tools_settling.contains("fx"),
            "the hold ended; staleness keeps it off"
        );
        exec.remove_server("fx").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_local_data_forgets_launch_approvals() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let approver = Arc::new(FakeApprover {
            allow: true,
            asked: Default::default(),
        });
        let _ = st.launch_approver.set(approver.clone());
        let cfg = local("files", &["a"]);
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg.clone(), st.mcp_epoch_now())
            .await;
        let line = LaunchRequest::of(&cfg).unwrap().command_line();
        assert!(crate::settings::mcp_launch_approved(&st.db().unwrap(), "files", &line).unwrap());
        assert!(st.delete_all_local_data().await.is_empty());
        assert!(!crate::settings::mcp_launch_approved(&st.db().unwrap(), "files", &line).unwrap());
    }

    #[test]
    fn a_sign_in_for_a_changed_or_removed_server_is_thrown_away() {
        let (st, keys) = app();
        st.save_mcp_server(&http("work", vec![], true), None)
            .unwrap();
        let started_for = st.mcp_server("work").unwrap();
        let store = st.mcp_secret_store();

        // Unchanged: kept.
        store.set("mcp.work.oauth", "{}").unwrap();
        assert!(st.keep_sign_in_for(&started_for).unwrap());
        assert!(has(&keys, "mcp.work.oauth"));

        // Edited while the browser was open: discarded.
        let moved = ServerInput {
            id: "work".into(),
            name: Some("Work".into()),
            transport: TransportInput::StreamableHttp {
                url: "https://elsewhere.example/mcp".into(),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: Vec::new(),
            },
        };
        st.save_mcp_server(&moved, Some("work")).unwrap();
        store.set("mcp.work.oauth", "{}").unwrap(); // the token the browser just delivered
        assert!(!st.keep_sign_in_for(&started_for).unwrap());
        assert!(!has(&keys, "mcp.work.oauth"));

        // Removed meanwhile: discarded too.
        let now = st.mcp_server("work").unwrap();
        st.remove_mcp_server_config("work").unwrap();
        store.set("mcp.work.oauth", "{}").unwrap();
        assert!(!st.keep_sign_in_for(&now).unwrap());
        assert!(!has(&keys, "mcp.work.oauth"));
    }

    #[test]
    fn new_arguments_count_as_a_new_destination_for_saved_secrets() {
        let (st, keys) = app();
        let input = |args: Vec<String>, value: Option<&str>| ServerInput {
            id: "pkg".into(),
            name: None,
            transport: TransportInput::Stdio {
                command: "npx".into(),
                args,
                env: vec![secret("API_TOKEN", value)],
                sandbox: None,
                limits: Default::default(),
            },
        };
        st.save_mcp_server(&input(vec!["pkg-a".into()], Some("t0k")), None)
            .unwrap();
        let err = st
            .save_mcp_server(&input(vec!["pkg-b".into()], None), Some("pkg"))
            .unwrap_err();
        assert!(
            err.message.contains("Type API_TOKEN again"),
            "{}",
            err.message
        );
        // Same arguments: the saved secret is kept.
        st.save_mcp_server(&input(vec!["pkg-a".into()], None), Some("pkg"))
            .unwrap();
        assert!(has(&keys, "mcp.pkg.env.API_TOKEN"));
    }

    #[cfg(unix)]
    fn sandboxed_input(allow: &[&str], read: &[&str]) -> SandboxInput {
        SandboxInput::Sandboxed {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            read: read.iter().map(|s| s.to_string()).collect(),
            executables: vec![],
        }
    }

    #[cfg(unix)]
    fn stdio_input(sandbox: Option<SandboxInput>) -> ServerInput {
        ServerInput {
            id: "notes".into(),
            name: None,
            transport: TransportInput::Stdio {
                command: "/usr/local/bin/notes".into(),
                args: vec![],
                env: vec![],
                sandbox,
                limits: Default::default(),
            },
        }
    }

    fn choice_of(cfg: &McpServerConfig) -> dn_tools::StdioSandbox {
        match &cfg.transport {
            McpTransport::Stdio { sandbox, .. } => sandbox.clone(),
            _ => panic!("not stdio"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn full_access_needs_the_trust_tick_and_the_limits_are_kept() {
        let no_tick = stdio_input(Some(SandboxInput::Unsandboxed { trusted: false }));
        let e = config_from_input(&no_tick, |_| false, true).unwrap_err();
        assert!(format!("{e:?}").contains("I trust this program"), "{e:?}");
        let mut ticked = stdio_input(Some(SandboxInput::Unsandboxed { trusted: true }));
        if let TransportInput::Stdio { limits, .. } = &mut ticked.transport {
            limits.memory_mb = Some(2048);
            limits.call_seconds = Some(30);
        }
        let (cfg, _) = config_from_input(&ticked, |_| false, true).unwrap();
        assert_eq!(
            (cfg.memory_limit_mb, cfg.request_timeout_ms),
            (2048, 30_000)
        );
        // Left out, the defaults: 1 GB and 2 minutes.
        let (cfg, _) = config_from_input(
            &stdio_input(Some(SandboxInput::Unsandboxed { trusted: true })),
            |_| false,
            true,
        )
        .unwrap();
        assert_eq!(
            (cfg.memory_limit_mb, cfg.request_timeout_ms),
            (1024, 120_000)
        );
        // The launch dialog says what it is stopped at.
        let text = LaunchRequest::of(&cfg).unwrap().dialog_text();
        assert!(text.contains("1024 MB") && text.contains("120 s"), "{text}");
        // A limit the config refuses is refused where it is saved.
        let mut zero = stdio_input(Some(SandboxInput::Unsandboxed { trusted: true }));
        if let TransportInput::Stdio { limits, .. } = &mut zero.transport {
            limits.memory_mb = Some(0);
        }
        assert!(config_from_input(&zero, |_| false, true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_form_choice_drops_blank_lines_and_trims() {
        let input = stdio_input(Some(sandboxed_input(
            &[" api.example.com:443 ", "", "  "],
            &["/Users/me/notes", ""],
        )));
        let (cfg, _) = config_from_input(&input, |_| false, true).unwrap();
        match choice_of(&cfg) {
            dn_tools::StdioSandbox::Sandboxed(s) => {
                assert_eq!(s.allow, vec!["api.example.com:443".to_owned()]);
                assert_eq!(s.read, vec![std::path::PathBuf::from("/Users/me/notes")]);
            }
            other => panic!("{other:?}"),
        }
        let (cfg, _) = config_from_input(
            &stdio_input(Some(SandboxInput::Unsandboxed { trusted: true })),
            |_| false,
            true,
        )
        .unwrap();
        assert_eq!(choice_of(&cfg), dn_tools::StdioSandbox::Unsandboxed);
        let (cfg, _) = config_from_input(&stdio_input(None), |_| false, true).unwrap();
        assert_eq!(choice_of(&cfg), dn_tools::StdioSandbox::Missing);
    }

    #[test]
    fn an_edit_with_a_form_choice_takes_it_and_without_one_keeps_it_only_for_the_same_program() {
        let existing = local("notes", &["--a"]);
        let edited = |args: &[&str], sb: dn_tools::StdioSandbox| {
            let mut c = McpServerConfig::stdio(
                "notes",
                "/nonexistent/almend-test-mcp",
                args.iter().map(|a| a.to_string()).collect(),
            );
            if let McpTransport::Stdio { sandbox, .. } = &mut c.transport {
                *sandbox = sb;
            }
            c
        };
        // A choice from the form wins.
        let m = merge_edit(
            &existing,
            edited(
                &["--a"],
                dn_tools::StdioSandbox::Sandboxed(Default::default()),
            ),
        );
        assert!(matches!(
            choice_of(&m),
            dn_tools::StdioSandbox::Sandboxed(_)
        ));
        // No choice, same program: kept.
        let m = merge_edit(&existing, edited(&["--a"], dn_tools::StdioSandbox::Missing));
        assert_eq!(choice_of(&m), dn_tools::StdioSandbox::Unsandboxed);
        // No choice, another program: back to none.
        let m = merge_edit(&existing, edited(&["--b"], dn_tools::StdioSandbox::Missing));
        assert_eq!(choice_of(&m), dn_tools::StdioSandbox::Missing);
    }

    #[test]
    fn the_start_prompt_and_its_remembered_line_follow_how_it_runs() {
        let mut sandboxed = local("notes", &[]);
        if let McpTransport::Stdio { sandbox, .. } = &mut sandboxed.transport {
            *sandbox = dn_tools::StdioSandbox::Sandboxed(dn_tools::SandboxSettings {
                allow: vec!["api.example.com:443".into()],
                ..Default::default()
            });
        }
        let a = LaunchRequest::of(&sandboxed).unwrap();
        let b = LaunchRequest::of(&local("notes", &[])).unwrap();
        assert!(a.dialog_text().contains("in the sandbox"));
        assert!(!b.dialog_text().contains("in the sandbox"));
        assert_ne!(
            a.command_line(),
            b.command_line(),
            "a changed choice asks again"
        );
        let mut wider = sandboxed.clone();
        if let McpTransport::Stdio {
            sandbox: dn_tools::StdioSandbox::Sandboxed(s),
            ..
        } = &mut wider.transport
        {
            s.allow.push("other.example.com:443".into());
        }
        assert_ne!(
            a.command_line(),
            LaunchRequest::of(&wider).unwrap().command_line()
        );
        // No choice: nothing to approve.
        let mut none = local("notes", &[]);
        if let McpTransport::Stdio { sandbox, .. } = &mut none.transport {
            *sandbox = dn_tools::StdioSandbox::Missing;
        }
        assert!(LaunchRequest::of(&none).is_none());
    }

    #[test]
    fn blocked_hosts_are_counted_newest_first() {
        let r = |t: &str| dn_sandbox::egress::Refusal {
            target: t.into(),
            reason: "not allowed",
        };
        let g = group_refusals(vec![
            r("a.test:443"),
            r("b.test:443"),
            r("a.test:443"),
            r("c.test:80"),
        ]);
        let got: Vec<(&str, u64)> = g.iter().map(|b| (b.target.as_str(), b.count)).collect();
        assert_eq!(
            got,
            vec![("c.test:80", 1), ("a.test:443", 2), ("b.test:443", 1)]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_with_no_choice_never_starts_and_says_what_to_do() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let mut cfg = local("notes", &[]);
        if let McpTransport::Stdio { sandbox, .. } = &mut cfg.transport {
            *sandbox = dn_tools::StdioSandbox::Missing;
        }
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        let s = state_of(&st, "notes").unwrap();
        assert_eq!(s.state, "failed");
        assert!(s.message.unwrap().contains("Choose"));
        assert!(exec.client("notes").is_none());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sandboxed_server_does_not_start_without_a_sandbox() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let mut cfg = local("notes", &[]);
        if let McpTransport::Stdio { sandbox, .. } = &mut cfg.transport {
            *sandbox = dn_tools::StdioSandbox::Sandboxed(Default::default());
        }
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        let s = state_of(&st, "notes").unwrap();
        assert_eq!(s.state, "failed");
        assert!(
            s.message.unwrap().to_lowercase().contains("sandbox"),
            "names the sandbox"
        );
        assert!(exec.client("notes").is_none(), "never started unsandboxed");
    }

    #[test]
    fn blocked_targets_the_allow_list_would_refuse_are_an_invalid_request() {
        let r = |t: &str| dn_sandbox::egress::Refusal {
            target: t.into(),
            reason: "x",
        };
        let g = group_refusals(vec![r("GET"), r("10.0.0.1:443"), r("a.test:443")]);
        let got: Vec<(&str, u64)> = g.iter().map(|b| (b.target.as_str(), b.count)).collect();
        assert_eq!(got, vec![("a.test:443", 1), (INVALID_REQUEST, 2)]);
    }

    #[cfg(unix)]
    #[test]
    fn the_prompt_names_the_programs_folder_and_a_new_folder_asks_again() {
        let sandboxed = |cwd: Option<&str>| {
            let mut c = McpServerConfig::stdio("notes", "/opt/notes/bin/notes-mcp", vec![]);
            if let McpTransport::Stdio {
                sandbox,
                cwd: c_cwd,
                ..
            } = &mut c.transport
            {
                *sandbox = dn_tools::StdioSandbox::Sandboxed(dn_tools::SandboxSettings {
                    read: vec!["/Users/me/Notes".into()],
                    ..Default::default()
                });
                *c_cwd = cwd.map(str::to_owned);
            }
            LaunchRequest::of(&c).unwrap()
        };
        let a = sandboxed(None);
        assert!(a.dialog_text().contains("/Users/me/Notes"));
        assert!(
            a.dialog_text().contains("/opt/notes/bin"),
            "{}",
            a.dialog_text()
        );
        let b = sandboxed(Some("/Users/me/Documents"));
        assert!(b.dialog_text().contains("/Users/me/Documents"));
        assert_ne!(a.command_line(), b.command_line());
    }

    #[cfg(unix)]
    #[test]
    fn saving_refuses_folders_that_expose_too_much() {
        let (st, _exec, _keys, _rx) = app_with_exec();
        let save = |read: &str| {
            st.save_mcp_server(
                &ServerInput {
                    id: "notes".into(),
                    name: None,
                    transport: TransportInput::Stdio {
                        command: "/opt/notes/bin/notes-mcp".into(),
                        args: vec![],
                        env: vec![],
                        sandbox: Some(sandboxed_input(&[], &[read])),
                        limits: Default::default(),
                    },
                },
                None,
            )
        };
        for bad in ["/", ".", "notes", "/opt/../etc"] {
            assert!(save(bad).is_err(), "{bad}");
        }
        if let Some(home) = std::env::var_os("HOME") {
            assert!(save(&home.to_string_lossy()).is_err(), "home");
        }
        assert!(save("/opt/notes/data").is_ok());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stored_config_with_an_exposing_folder_does_not_start() {
        let (st, exec, _keys, _rx) = app_with_exec();
        let mut cfg = local("notes", &[]);
        if let McpTransport::Stdio { sandbox, .. } = &mut cfg.transport {
            *sandbox = dn_tools::StdioSandbox::Sandboxed(dn_tools::SandboxSettings {
                read: vec!["/".into()],
                ..Default::default()
            });
        }
        st.set_mcp_servers(vec![cfg.clone()]).unwrap();
        st.connect_mcp_server(&exec, cfg, st.mcp_epoch_now()).await;
        let s = state_of(&st, "notes").unwrap();
        assert_eq!(s.state, "failed");
        assert!(s.message.unwrap().contains("whole disk"));
        assert!(exec.client("notes").is_none());
    }

    /// #478 security review: editing a server set up with the person's own app keeps its
    /// sign-in pinned to the provider's hosts; only a move drops it.
    #[test]
    fn editing_keeps_a_pinned_sign_in_unless_the_server_moves() {
        let pinned = |url: &str, hosts: Vec<String>| {
            let mut c = McpServerConfig::http("gmail", url);
            if let McpTransport::StreamableHttp { oauth, .. } = &mut c.transport {
                *oauth = Some(dn_tools::OAuthSettings {
                    credential_secret_id: "mcp.gmail.oauth".into(),
                    scopes: vec![],
                    client_id: Some("1-a.apps.googleusercontent.com".into()),
                    client_secret_id: Some("mcp.gmail.oauth_client".into()),
                    auth_hosts: hosts,
                });
            }
            c
        };
        let hosts = vec![
            "accounts.google.com".to_string(),
            "oauth2.googleapis.com".to_string(),
        ];
        let existing = pinned("https://gmailmcp.googleapis.com/mcp/v1", hosts.clone());
        let hosts_of = |c: &McpServerConfig| match &c.transport {
            McpTransport::StreamableHttp { oauth: Some(o), .. } => o.auth_hosts.clone(),
            _ => panic!(),
        };
        let same = merge_edit(
            &existing,
            pinned("https://gmailmcp.googleapis.com/mcp/v1", vec![]),
        );
        assert_eq!(hosts_of(&same), hosts);
        let moved = merge_edit(&existing, pinned("https://elsewhere.example/mcp", vec![]));
        assert!(hosts_of(&moved).is_empty());
    }
}
