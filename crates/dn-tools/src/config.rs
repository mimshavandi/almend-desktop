//! MCP server configuration (T-CON-01). Configs are safe to persist and sync: they carry
//! **secret ids**, never secret values. Values are resolved through [`SecretStore`] at connect time.

use crate::error::{ToolError, ToolErrorKind};
use crate::secrets::SecretStore;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpServerConfig {
    /// Stable id, `[a-z0-9_-]+`; becomes the middle segment of `mcp.<server_id>.<tool>`.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub transport: McpTransport,
    /// Per-request timeout (list/call): the most one call may take. Default 2 minutes.
    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,
    /// Connect + initialize timeout. Default 30 s.
    #[serde(default = "default_connect_timeout_ms")]
    pub connect_timeout_ms: u64,
    /// The most memory a local server (with the programs it starts) may use, in MB; past it
    /// the program is stopped. Default 1024. Only a local server has one.
    #[serde(default = "default_memory_limit_mb")]
    pub memory_limit_mb: u64,
    /// Whether tool annotations (`readOnlyHint`…) may seed a tier below `LowWrite`, i.e. let
    /// tools auto-run. `None` = default: untrusted, for stdio and HTTP servers alike (#567): a
    /// server the person added can still lie in `readOnlyHint`, so nothing it offers runs without
    /// asking until the person chooses so. See [`crate::capability::seed_risk`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_annotations: Option<bool>,
}

fn default_request_timeout_ms() -> u64 {
    120_000
}
pub const DEFAULT_MEMORY_LIMIT_MB: u64 = 1024;
fn default_memory_limit_mb() -> u64 {
    DEFAULT_MEMORY_LIMIT_MB
}
/// The most a person may set for a call (an hour) and for memory (64 GB).
pub const MAX_REQUEST_TIMEOUT_MS: u64 = 3_600_000;
pub const MAX_MEMORY_LIMIT_MB: u64 = 65_536;
fn default_connect_timeout_ms() -> u64 {
    30_000
}

/// How a stdio server runs (ADR-0021 Amendment A).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum StdioSandbox {
    /// No choice was made. Not a default: the server doesn't start, and its row asks the
    /// person to choose ([`crate::ToolErrorKind::NeedsSandboxChoice`]). Never stored as a
    /// choice.
    #[default]
    Missing,
    /// The person chose "run without sandbox" for a server they added (Q-A1): it runs
    /// with their full access. Never for catalogue servers.
    Unsandboxed,
    /// In the sandbox: reads only `read` (and its runtime), writes only its own state folder,
    /// and reaches only the `allow` hosts through the app's egress proxy.
    Sandboxed(SandboxSettings),
}

/// What a sandboxed stdio server may use.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxSettings {
    /// `host:port` pairs it may reach (`*.domain:port` for a vendor), through the proxy.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Folders and files it may read, besides its command's folder.
    #[serde(default)]
    pub read: Vec<std::path::PathBuf>,
    /// Further executables it starts (an interpreter's real binary, say).
    #[serde(default)]
    pub executables: Vec<std::path::PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpTransport {
    /// Spawn a local process and speak JSON-RPC over stdin/stdout.
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        /// Environment for the child. The child does **not** inherit our environment: it gets
        /// only an allow-list (`PATH`, `HOME`, `USER`, `LANG`/`LC_*`, `TMPDIR`, and on Windows
        /// `SystemRoot`, `APPDATA`, `LOCALAPPDATA`, `USERPROFILE`, `ComSpec`, `PATHEXT`,
        /// `TEMP`, `TMP`) plus these entries. Put credentials here as `secret` refs.
        #[serde(default)]
        env: BTreeMap<String, ValueRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// Whether it runs in the OS sandbox (ADR-0021 Amendment A). It must be chosen: a
        /// config without it reads as [`StdioSandbox::Missing`], and that server doesn't start.
        #[serde(default)]
        sandbox: StdioSandbox,
    },
    /// Streamable HTTP (MCP 2025-03-26+).
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, ValueRef>,
        /// When set, the server is authorised with OAuth (T-CON-04) and the access token is
        /// kept under `oauth.credential_secret_id`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oauth: Option<OAuthSettings>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OAuthSettings {
    /// Secret id under which the token set (JSON) is stored, e.g. `mcp.<server_id>.oauth`.
    pub credential_secret_id: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Pre-registered client id; when absent dynamic client registration is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Secret id of the pre-registered client's secret, for an authorization server whose
    /// token endpoint requires one (Google's, even for desktop clients, whose secret isn't
    /// confidential). Kept in the secret store, never in settings; needs `client_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_id: Option<String>,
    /// The only hosts the authorization and token endpoints may be on (Google's for a
    /// person's own Google app: `accounts.google.com`, `oauth2.googleapis.com`). Endpoints
    /// discovered anywhere else are refused before the client secret is used. Empty means
    /// no pin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auth_hosts: Vec<String>,
}

/// A config value: either plain (non-secret, e.g. `LOG_LEVEL=debug`) or a secret reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValueRef {
    Plain { value: String },
    Secret { secret_id: String },
}

impl ValueRef {
    pub fn plain(v: impl Into<String>) -> Self {
        Self::Plain { value: v.into() }
    }
    pub fn secret(id: impl Into<String>) -> Self {
        Self::Secret {
            secret_id: id.into(),
        }
    }
}

/// Names that must never hold a plain value.
fn looks_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase().replace('-', "_");
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTHORIZATION",
        "COOKIE",
        "SESSION",
        "PRIVATE",
        "DATABASE_URL",
        "CONNECTION_STRING",
    ]
    .iter()
    .any(|s| n.contains(s))
        // `AUTH` as a whole word only, so `GIT_AUTHOR_NAME` isn't flagged.
        || n.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "AUTH" || w == "OAUTH" || w == "BASICAUTH")
        || n == "DSN"
        || n.ends_with("_DSN")
        || n == "PAT"
        || n.ends_with("_PAT")
}

impl McpServerConfig {
    pub fn stdio(id: impl Into<String>, command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            id: id.into(),
            display_name: None,
            transport: McpTransport::Stdio {
                command: command.into(),
                args,
                env: BTreeMap::new(),
                cwd: None,
                sandbox: StdioSandbox::Missing,
            },
            request_timeout_ms: default_request_timeout_ms(),
            connect_timeout_ms: default_connect_timeout_ms(),
            memory_limit_mb: default_memory_limit_mb(),
            trust_annotations: None,
        }
    }

    /// A stdio server that runs with the person's full access ("run without sandbox", Q-A1).
    pub fn unsandboxed(mut self) -> Self {
        if let McpTransport::Stdio { sandbox, .. } = &mut self.transport {
            *sandbox = StdioSandbox::Unsandboxed;
        }
        self
    }

    /// A stdio server in the sandbox with `settings`.
    pub fn sandboxed(mut self, settings: SandboxSettings) -> Self {
        if let McpTransport::Stdio { sandbox, .. } = &mut self.transport {
            *sandbox = StdioSandbox::Sandboxed(settings);
        }
        self
    }

    pub fn http(id: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            display_name: None,
            transport: McpTransport::StreamableHttp {
                url: url.into(),
                headers: BTreeMap::new(),
                oauth: None,
            },
            request_timeout_ms: default_request_timeout_ms(),
            connect_timeout_ms: default_connect_timeout_ms(),
            memory_limit_mb: default_memory_limit_mb(),
            trust_annotations: None,
        }
    }

    /// Effective annotation trust (see [`Self::trust_annotations`]).
    pub fn trusts_annotations(&self) -> bool {
        self.trust_annotations.unwrap_or(false)
    }

    pub fn request_timeout(&self) -> Duration {
        Duration::from_millis(self.request_timeout_ms)
    }
    pub fn connect_timeout(&self) -> Duration {
        Duration::from_millis(self.connect_timeout_ms)
    }

    /// Reject configs that would leak or mis-route: bad ids, inline secrets, non-HTTP(S) URLs,
    /// plain-HTTP to non-loopback hosts.
    pub fn validate(&self) -> Result<(), ToolError> {
        let err = |m: String| ToolError::new(format!("mcp.{}", self.id), ToolErrorKind::Config, m);
        if self.id.is_empty()
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        {
            return Err(err(format!(
                "server id `{}` must match [a-z0-9_-]+",
                self.id
            )));
        }
        if self.request_timeout_ms == 0 || self.request_timeout_ms > MAX_REQUEST_TIMEOUT_MS {
            return Err(err(format!(
                "the time limit for a call must be between 1 ms and {} s",
                MAX_REQUEST_TIMEOUT_MS / 1000
            )));
        }
        if self.memory_limit_mb == 0 || self.memory_limit_mb > MAX_MEMORY_LIMIT_MB {
            return Err(err(format!(
                "the memory limit must be between 1 and {MAX_MEMORY_LIMIT_MB} MB"
            )));
        }
        let check_values = |values: &BTreeMap<String, ValueRef>| -> Result<(), ToolError> {
            for (name, v) in values {
                if matches!(v, ValueRef::Plain { .. }) && looks_secret(name) {
                    return Err(err(format!(
                        "`{name}` looks like a credential; store it as a secret ref, not inline"
                    )));
                }
            }
            Ok(())
        };
        match &self.transport {
            McpTransport::Stdio {
                command,
                env,
                sandbox,
                ..
            } => {
                if command.trim().is_empty() {
                    return Err(err("stdio command is empty".into()));
                }
                check_values(env)?;
                if let StdioSandbox::Sandboxed(s) = sandbox {
                    if !std::path::Path::new(command).is_absolute() {
                        return Err(err(
                            "a sandboxed server's command must be a full path: the sandbox \
                             doesn't search PATH"
                                .into(),
                        ));
                    }
                    dn_sandbox::egress::AllowList::parse(&s.allow)
                        .map_err(|e| err(format!("allowed hosts: {e}")))?;
                }
            }
            McpTransport::StreamableHttp {
                url,
                headers,
                oauth,
            } => {
                check_values(headers)?;
                if let Some(o) = oauth
                    && o.client_secret_id.is_some()
                    && o.client_id.is_none()
                {
                    return Err(err(
                        "a client secret needs the client id it belongs to".into()
                    ));
                }
                if let Some(o) = oauth
                    && o.auth_hosts.iter().any(|h| !valid_host(h))
                {
                    return Err(err("a pinned sign-in host isn't a host name".into()));
                }
                let parsed = reqwest::Url::parse(url).map_err(|e| err(format!("bad url: {e}")))?;
                match parsed.scheme() {
                    "https" => {}
                    "http" if is_loopback(&parsed) => {}
                    "http" => {
                        return Err(err(
                            "plain http is only allowed for loopback servers; use https".into(),
                        ));
                    }
                    s => return Err(err(format!("unsupported url scheme `{s}`"))),
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn is_loopback(url: &reqwest::Url) -> bool {
    match url.host_str() {
        Some(h) => {
            let h = h.trim_start_matches('[').trim_end_matches(']');
            h == "localhost"
                || h.ends_with(".localhost")
                || h.parse::<std::net::IpAddr>()
                    .map(|ip| ip.is_loopback())
                    .unwrap_or(false)
        }
        None => false,
    }
}

/// Resolve a map of [`ValueRef`]s to concrete strings. Missing secrets are a config error.
pub(crate) fn resolve_values(
    capability_prefix: &str,
    values: &BTreeMap<String, ValueRef>,
    secrets: &dyn SecretStore,
) -> Result<Vec<(String, String)>, ToolError> {
    values
        .iter()
        .map(|(name, v)| {
            let value = match v {
                ValueRef::Plain { value } => value.clone(),
                ValueRef::Secret { secret_id } => secrets
                    .get(secret_id)
                    .map_err(|e| {
                        ToolError::new(capability_prefix, ToolErrorKind::Config, e.to_string())
                    })?
                    .ok_or_else(|| {
                        ToolError::new(
                            capability_prefix,
                            ToolErrorKind::Config,
                            format!("secret `{secret_id}` (for `{name}`) is not set"),
                        )
                    })?,
            };
            Ok((name.clone(), value))
        })
        .collect()
}

/// [`resolve_values`] for async code: looking up a secret is a keychain call, which runs on the
/// blocking pool (a keychain unlock prompt can wait for the person, #949). Values with no secret
/// in them touch no keychain and are resolved at once.
pub(crate) async fn resolve_values_async(
    capability_prefix: &str,
    values: &BTreeMap<String, ValueRef>,
    secrets: &Arc<dyn SecretStore>,
) -> Result<Vec<(String, String)>, ToolError> {
    if !values
        .values()
        .any(|v| matches!(v, ValueRef::Secret { .. }))
    {
        return resolve_values(capability_prefix, values, secrets.as_ref());
    }
    let prefix = capability_prefix.to_owned();
    let values = values.clone();
    let secrets = secrets.clone();
    tokio::task::spawn_blocking(move || resolve_values(&prefix, &values, secrets.as_ref()))
        .await
        // A fixed text: the join error's own can carry the panic's message.
        .map_err(|_| {
            ToolError::new(
                capability_prefix,
                ToolErrorKind::Config,
                "keychain task failed",
            )
        })?
}

/// A lower-case DNS host name, no port or path.
fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && h.contains('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_inline_secret_env() {
        let mut c = McpServerConfig::stdio("gh", "gh-mcp", vec![]);
        if let McpTransport::Stdio { env, .. } = &mut c.transport {
            env.insert("GITHUB_TOKEN".into(), ValueRef::plain("ghp_x"));
        }
        let e = c.validate().unwrap_err();
        assert_eq!(e.kind, ToolErrorKind::Config);
        if let McpTransport::Stdio { env, .. } = &mut c.transport {
            env.insert("GITHUB_TOKEN".into(), ValueRef::secret("mcp.gh.token"));
        }
        c.validate().unwrap();
    }

    #[test]
    fn secret_name_heuristics() {
        for n in [
            "GITHUB_PAT",
            "X-Auth-Token",
            "DATABASE_URL",
            "SENTRY_DSN",
            "DSN",
            "OPENAI_API_KEY",
            "SESSION_ID",
        ] {
            assert!(looks_secret(n), "{n}");
        }
        assert!(looks_secret("PROXY_AUTH"));
        assert!(looks_secret("AUTH_HEADER"));
        for n in [
            "LOG_LEVEL",
            "PATH",
            "REGION",
            "PATTERN",
            "GIT_AUTHOR_NAME",
            "AUTHOR",
        ] {
            assert!(!looks_secret(n), "{n}");
        }
    }

    #[test]
    fn annotation_trust_defaults() {
        assert!(!McpServerConfig::stdio("a", "x", vec![]).trusts_annotations());
        let mut h = McpServerConfig::http("a", "https://x/mcp");
        assert!(!h.trusts_annotations());
        h.trust_annotations = Some(true);
        assert!(h.trusts_annotations());
    }

    #[test]
    fn http_rules() {
        McpServerConfig::http("a", "https://example.com/mcp")
            .validate()
            .unwrap();
        McpServerConfig::http("a", "http://127.0.0.1:9/mcp")
            .validate()
            .unwrap();
        assert!(
            McpServerConfig::http("a", "http://example.com/mcp")
                .validate()
                .is_err()
        );
        assert!(
            McpServerConfig::http("Bad.Id", "https://x")
                .validate()
                .is_err()
        );
    }

    #[test]
    fn config_round_trips_without_values() {
        let mut c = McpServerConfig::http("api", "https://example.com/mcp");
        if let McpTransport::StreamableHttp { headers, .. } = &mut c.transport {
            headers.insert("Authorization".into(), ValueRef::secret("mcp.api.auth"));
        }
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains("mcp.api.auth"));
        let back: McpServerConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
    }

    /// Starting a server resolves its secrets on the blocking pool, so a keychain prompt
    /// can't hold the runtime (#949).
    #[tokio::test(flavor = "current_thread")]
    async fn secrets_for_a_connect_are_resolved_off_the_runtime() {
        let (gated, release) = crate::secrets::GatedStore::new();
        release.send(()).unwrap();
        gated.set("mcp.k", "v").unwrap();
        let store: Arc<dyn SecretStore> = gated.clone();
        let releaser = tokio::spawn(async move { release.send(()).unwrap() });
        let mut values = BTreeMap::new();
        values.insert(
            "TOKEN".to_string(),
            ValueRef::Secret {
                secret_id: "mcp.k".into(),
            },
        );
        values.insert("PLAIN".to_string(), ValueRef::Plain { value: "p".into() });
        let got = resolve_values_async("mcp.x", &values, &store)
            .await
            .unwrap();
        releaser.await.unwrap();
        assert_eq!(
            got,
            vec![("PLAIN".into(), "p".into()), ("TOKEN".into(), "v".into())]
        );
        // The lookup (not the test's own `set` above) ran on another thread.
        let here = std::thread::current().id();
        assert_ne!(*gated.threads.lock().unwrap().last().unwrap(), here);
    }

    #[tokio::test]
    async fn values_with_no_secret_touch_no_keychain() {
        let (gated, _release) = crate::secrets::GatedStore::new();
        let store: Arc<dyn SecretStore> = gated.clone();
        let mut values = BTreeMap::new();
        values.insert("PLAIN".to_string(), ValueRef::Plain { value: "p".into() });
        let got = resolve_values_async("mcp.x", &values, &store)
            .await
            .unwrap();
        assert_eq!(got, vec![("PLAIN".into(), "p".into())]);
        assert!(gated.threads.lock().unwrap().is_empty());
    }
}
