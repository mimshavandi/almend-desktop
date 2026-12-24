//! OAuth for remote MCP servers (T-CON-04): authorization code + PKCE (S256) with discovery per
//! the MCP authorization spec (RFC 9728 protected-resource metadata → RFC 8414 / OIDC
//! authorization-server metadata, dynamic client registration when no client id is
//! configured). The protocol work is `rmcp`'s `auth` feature; this module wires it to the
//! app: tokens live in the [`SecretStore`] (keychain via `dn-secrets`), never in config files.
//!
//! Flow for the UI:
//! 1. [`OAuthManager::begin`] → open [`PendingAuthorization::authorize_url`] in the browser.
//! 2. Receive the redirect (e.g. with [`LoopbackRedirect`]).
//! 3. [`PendingAuthorization::complete`] with the full redirect URL → tokens are stored.
//! 4. Reconnect the server; [`McpClient`](crate::client::McpClient) picks the tokens up.
//!
//! A service the app reaches itself, not through an MCP server (Microsoft Graph for Outlook),
//! signs in the same way with a [`FixedAuthServer`]: [`OAuthManager::begin_fixed`], then
//! [`OAuthManager::access_token_fixed`] for each request.

use crate::client::HttpAuthProvider;
use crate::config::{McpServerConfig, McpTransport, OAuthSettings};
use crate::error::{ToolError, ToolErrorKind};
use crate::secrets::{SecretStore, blocking};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationMetadata, AuthorizationRequest,
    AuthorizationSession, CredentialRefreshGuard, CredentialStore, OAuthClientConfig,
    StoredCredentials,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CLIENT_NAME: &str = "Almend Desktop";

/// `rmcp` credential store backed by a [`SecretStore`] entry (JSON of the token set).
///
/// The trait is declared with `#[async_trait]`; we implement its desugared form by hand to
/// avoid an extra direct dependency.
pub struct SecretCredentialStore {
    secrets: Arc<dyn SecretStore>,
    secret_id: String,
}

impl SecretCredentialStore {
    pub fn new(secrets: Arc<dyn SecretStore>, secret_id: impl Into<String>) -> Self {
        Self {
            secrets,
            secret_id: secret_id.into(),
        }
    }

    async fn load_secret(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let id = self.secret_id.clone();
        let raw = blocking(&self.secrets, move |s| s.get(&id))
            .await
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))?;
        raw.map(|s| {
            serde_json::from_str(&s).map_err(|e| AuthError::CredentialStoreError(e.to_string()))
        })
        .transpose()
    }

    async fn save_secret(&self, credentials: &StoredCredentials) -> Result<(), AuthError> {
        let json = serde_json::to_string(credentials)
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))?;
        let id = self.secret_id.clone();
        blocking(&self.secrets, move |s| s.set(&id, &json))
            .await
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))
    }

    async fn clear_secret(&self) -> Result<(), AuthError> {
        let id = self.secret_id.clone();
        blocking(&self.secrets, move |s| s.delete(&id))
            .await
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))
    }
}

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl CredentialStore for SecretCredentialStore {
    fn load<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFut<'async_trait, Result<Option<StoredCredentials>, AuthError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { self.load_secret().await })
    }

    fn save<'life0, 'async_trait>(
        &'life0 self,
        credentials: StoredCredentials,
    ) -> BoxFut<'async_trait, Result<(), AuthError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { self.save_secret(&credentials).await })
    }

    fn clear<'life0, 'async_trait>(&'life0 self) -> BoxFut<'async_trait, Result<(), AuthError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { self.clear_secret().await })
    }

    fn acquire_refresh_guard<'life0, 'async_trait>(
        &'life0 self,
    ) -> BoxFut<'async_trait, Result<Option<CredentialRefreshGuard>, AuthError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            Ok(Some(CredentialRefreshGuard::new(
                sign_in_lock(&self.secret_id).await,
            )))
        })
    }
}

/// One lock per stored sign-in (its secret id), for the whole process: a token refresh, a
/// sign-out and a finishing sign-in never run at once on the same tokens, so a refresh can't
/// write a token back after a disconnect or over a fresh sign-in (#713). The store's own
/// `load`/`save` don't take it; whoever holds it does the whole read-exchange-write.
fn sign_in_mutex(secret_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(secret_id.to_owned())
        .or_default()
        .clone()
}

/// Waits for the lock of the sign-in stored under `secret_id`.
pub async fn sign_in_lock(secret_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
    sign_in_mutex(secret_id).lock_owned().await
}

/// [`sign_in_lock`] for code that isn't async (a keychain delete on a worker thread). It
/// polls instead of blocking the runtime, so it works anywhere; a refresh holds the lock for
/// one request, so this gives up only after a minute.
pub fn sign_in_lock_blocking(
    secret_id: &str,
) -> Result<tokio::sync::OwnedMutexGuard<()>, ToolError> {
    let mutex = sign_in_mutex(secret_id);
    for _ in 0..6000 {
        if let Ok(guard) = Arc::clone(&mutex).try_lock_owned() {
            return Ok(guard);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err(err(
        "oauth",
        ToolErrorKind::Connection,
        "the sign-in is busy; try again in a moment",
    ))
}

/// Creates authorization managers for servers with `oauth` settings.
#[derive(Clone)]
pub struct OAuthManager {
    secrets: Arc<dyn SecretStore>,
    /// The name a registration shows the service (dynamic client registration).
    client_name: &'static str,
}

impl std::fmt::Debug for OAuthManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthManager").finish_non_exhaustive()
    }
}

/// Where an error comes from: `mcp.<id>` for an MCP server, the target's own name for a
/// [`FixedAuthServer`].
fn source(config: &McpServerConfig) -> String {
    format!("mcp.{}", config.id)
}

fn err(source: &str, kind: ToolErrorKind, msg: impl Into<String>) -> ToolError {
    ToolError::new(source, kind, msg)
}

/// What an OAuth error code means for the person, and what to fix (RFC 6749 §4.1.2.1 and
/// §5.2, Google's own codes for a person's own app, and Microsoft's `AADSTS` codes).
pub fn explain_oauth_error(code: &str) -> Option<&'static str> {
    Some(match code {
        "access_denied" => "Sign-in was cancelled or not allowed. Try again and allow access.",
        "invalid_client" | "unauthorized_client" => {
            "The service didn't accept the app's client id or secret. Check both, and that the \
             client is a Desktop app (for Google, marked for an AI-powered agent)."
        }
        "redirect_uri_mismatch" | "AADSTS50011" => {
            "The app's redirect address isn't allowed for this client. For a Google Desktop \
             client no redirect needs adding; for Microsoft, add http://127.0.0.1 under \
             \"Mobile and desktop applications\"."
        }
        "AADSTS700016" => {
            "Microsoft didn't find an app with this client ID for personal accounts. Check the \
             Application (client) ID, and that the app allows personal Microsoft accounts."
        }
        "AADSTS65001" => {
            "The permissions weren't granted. Sign in again and accept them, or add Mail.Read \
             and Calendars.Read to the app."
        }
        "AADSTS50020" => {
            "This account can't use the app. Sign in with a personal Microsoft account \
             (Outlook.com, Hotmail, Live)."
        }
        "AADSTS70008" | "AADSTS700082" => "Sign-in expired. Sign in again.",
        "invalid_scope" => {
            "The service didn't accept the permissions asked for. Check the scopes added to \
             the app."
        }
        "client_user_mismatch" => {
            "This app belongs to another Google account. Sign in with the account that made \
             it."
        }
        "admin_policy_enforced" | "org_internal" => {
            "Your organisation's admin doesn't allow this app. Ask them to allow it."
        }
        "invalid_grant" => "Sign-in expired or was revoked. Sign in again.",
        _ => return None,
    })
}

/// Microsoft's `AADSTS<digits>` codes that [`explain_oauth_error`] knows.
const AADSTS_CODES: &[&str] = &[
    "AADSTS50011",
    "AADSTS700016",
    "AADSTS65001",
    "AADSTS50020",
    "AADSTS70008",
    "AADSTS700082",
];

/// The first known `AADSTS` code in `text`, matched whole (`AADSTS70008` isn't
/// `AADSTS700082`).
fn aadsts_code_in(text: &str) -> Option<&'static str> {
    let mut rest = text;
    while let Some(at) = rest.find("AADSTS") {
        let after = &rest[at + "AADSTS".len()..];
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let code = &rest[at..at + "AADSTS".len() + digits];
        if let Some(known) = AADSTS_CODES.iter().find(|k| **k == code) {
            return Some(known);
        }
        rest = &after[digits..];
    }
    None
}

/// The first OAuth error code named in `text`, if any. A Microsoft `AADSTS` code says more
/// than the OAuth code next to it, so it wins.
fn oauth_code_in(text: &str) -> Option<&'static str> {
    if let Some(code) = aadsts_code_in(text) {
        return Some(code);
    }
    [
        "access_denied",
        "invalid_client",
        "unauthorized_client",
        "redirect_uri_mismatch",
        "invalid_scope",
        "client_user_mismatch",
        "admin_policy_enforced",
        "org_internal",
        "invalid_grant",
    ]
    .into_iter()
    .find(|c| text.contains(c))
}

/// Text from outside (a redirect's `error`, the authorization server's error body via rmcp)
/// as it may go into logs and developer messages: no control characters, at most
/// `MAX_OUTSIDE_TEXT` characters.
const MAX_OUTSIDE_TEXT: usize = 300;

fn outside_text(text: &str) -> String {
    let mut out: String = text
        .chars()
        .map(|c| {
            // Control characters, line and paragraph separators, and bidi overrides.
            let hidden = c.is_control()
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{200e}' | '\u{200f}')
                || ('\u{202a}'..='\u{202e}').contains(&c)
                || ('\u{2066}'..='\u{2069}').contains(&c);
            if hidden { ' ' } else { c }
        })
        .take(MAX_OUTSIDE_TEXT)
        .collect();
    if text.chars().count() > MAX_OUTSIDE_TEXT {
        out.push('…');
    }
    out
}

/// The value of `name` in `url`'s query, if any.
fn query_value(url: &str, name: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().and_then(|u| {
        u.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    })
}

fn auth_err(source: &str, e: AuthError) -> ToolError {
    let text = outside_text(&e.to_string());
    let explained = oauth_code_in(&text).and_then(explain_oauth_error);
    let kind = match e {
        AuthError::AuthorizationRequired
        | AuthError::TokenExpired
        | AuthError::TokenRefreshRejected(_)
        | AuthError::InsufficientScope { .. } => ToolErrorKind::AuthRequired,
        AuthError::HttpError(_) | AuthError::DiscoveryRequestFailed { .. } => {
            ToolErrorKind::Connection
        }
        _ => ToolErrorKind::Config,
    };
    let e = err(source, kind, format!("oauth: {text}"));
    match explained {
        Some(m) => e.with_person_message(m),
        None => e,
    }
}

impl OAuthManager {
    /// The pre-registered client's secret, if the server's settings name one. A named
    /// secret that isn't in the store is an error, so sign-in never goes ahead without it.
    async fn client_secret(
        &self,
        config: &McpServerConfig,
        settings: &OAuthSettings,
    ) -> Result<Option<String>, ToolError> {
        let Some(id) = &settings.client_secret_id else {
            return Ok(None);
        };
        let id = id.clone();
        match blocking(&self.secrets, move |s| s.get(&id)).await {
            Ok(Some(v)) if !v.trim().is_empty() => Ok(Some(v)),
            Ok(_) => Err(err(
                &source(config),
                ToolErrorKind::Config,
                "the client secret for this server isn't stored any more; enter it again",
            )
            .with_person_message(
                "The app's client secret isn't saved any more. Enter it again in the server's \
                 settings.",
            )),
            Err(e) => Err(err(&source(config), ToolErrorKind::Config, e.to_string())),
        }
    }
}

/// With pinned hosts, the authorization and token endpoints must be https on one of them;
/// anything else is refused before the client secret or a token is sent.
fn check_auth_hosts(
    config: &McpServerConfig,
    settings: &OAuthSettings,
    metadata: &rmcp::transport::auth::AuthorizationMetadata,
) -> Result<(), ToolError> {
    if settings.auth_hosts.is_empty() {
        return Ok(());
    }
    let pinned = |raw: &str| {
        reqwest::Url::parse(raw).is_ok_and(|u| {
            u.scheme() == "https"
                && u.port().is_none()
                && u.username().is_empty()
                && u.password().is_none()
                && u.host_str()
                    .is_some_and(|h| settings.auth_hosts.iter().any(|p| p == h))
        })
    };
    if pinned(&metadata.authorization_endpoint) && pinned(&metadata.token_endpoint) {
        return Ok(());
    }
    Err(err(
        &source(config),
        ToolErrorKind::Config,
        format!(
            "oauth: sign-in endpoints aren't on {}: {} / {}",
            settings.auth_hosts.join(", "),
            outside_text(&metadata.authorization_endpoint),
            outside_text(&metadata.token_endpoint),
        ),
    )
    .with_person_message(
        "The server pointed sign-in somewhere other than its provider, so Almend didn't \
         sign in. Check the server's address.",
    ))
}

fn http_oauth(config: &McpServerConfig) -> Result<(&str, &OAuthSettings), ToolError> {
    match &config.transport {
        McpTransport::StreamableHttp {
            url,
            oauth: Some(o),
            ..
        } => Ok((url.as_str(), o)),
        _ => Err(err(
            &source(config),
            ToolErrorKind::Config,
            "server is not an HTTP server with oauth settings",
        )),
    }
}

/// A started authorization, waiting for the browser redirect.
pub struct PendingAuthorization {
    session: AuthorizationSession,
    source: String,
    /// The secret the tokens are stored under: its lock is held while they're written.
    secret_id: String,
}

impl std::fmt::Debug for PendingAuthorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingAuthorization")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl PendingAuthorization {
    /// Open this in the user's browser. Contains `state` and the PKCE `code_challenge`.
    pub fn authorize_url(&self) -> &str {
        self.session.get_authorization_url()
    }

    pub fn redirect_uri(&self) -> &str {
        &self.session.redirect_uri
    }

    /// The `state` this sign-in sent; its redirect must carry the same one. Pass it to
    /// [`LoopbackRedirect::wait`].
    pub fn state(&self) -> Option<String> {
        query_value(self.authorize_url(), "state").filter(|s| !s.is_empty())
    }

    /// Exchange the code from the redirect URL (validates `state`, sends the PKCE verifier)
    /// and store the tokens.
    pub async fn complete(self, callback_url: &str) -> Result<(), ToolError> {
        // Only a redirect for this sign-in counts, including an error one: another program
        // on this computer could otherwise end the sign-in with a made-up `error=`.
        let expected = self.state();
        if expected.is_none() || query_value(callback_url, "state") != expected {
            return Err(err(
                &self.source,
                ToolErrorKind::AuthRequired,
                "oauth: the redirect isn't for this sign-in (its state doesn't match)",
            ));
        }
        // The service sent the browser back with an error (RFC 6749 §4.1.2.1): say what it
        // means instead of a generic failure.
        if let Some(code) = query_value(callback_url, "error") {
            // Microsoft puts its specific AADSTS code in the description.
            let explained = query_value(callback_url, "error_description")
                .and_then(|d| aadsts_code_in(&d))
                .and_then(explain_oauth_error)
                .or_else(|| explain_oauth_error(&code));
            let e = err(
                &self.source,
                ToolErrorKind::AuthRequired,
                format!(
                    "oauth: the service refused sign-in: {}",
                    outside_text(&code)
                ),
            );
            return Err(match explained {
                Some(m) => e.with_person_message(m),
                None => e,
            });
        }
        // Not while a refresh or a sign-out of the same sign-in is running: the tokens this
        // writes must be the last word.
        let _lock = sign_in_lock(&self.secret_id).await;
        self.session
            .handle_callback_url(callback_url)
            .await
            .map(|_| ())
            .map_err(|e| auth_err(&self.source, e))
    }
}

impl OAuthManager {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            secrets,
            client_name: CLIENT_NAME,
        }
    }

    /// Registers as `name` instead of "Almend Desktop", so the service's list of apps says
    /// which Almend it is (a Node registers as "Almend Node").
    #[must_use]
    pub fn named(mut self, name: &'static str) -> Self {
        self.client_name = name;
        self
    }

    async fn manager(&self, config: &McpServerConfig) -> Result<AuthorizationManager, ToolError> {
        let (url, settings) = http_oauth(config)?;
        // `new` permits a loopback authorization server only when the MCP server itself is
        // loopback (local dev/test servers) and always rejects link-local/metadata addresses.
        let mut manager = AuthorizationManager::new(url)
            .await
            .map_err(|e| auth_err(&source(config), e))?;
        manager.set_credential_store(SecretCredentialStore::new(
            self.secrets.clone(),
            settings.credential_secret_id.clone(),
        ));
        Ok(manager)
    }

    /// Start the authorization code + PKCE flow. `redirect_uri` must be where the app receives
    /// the redirect (see [`LoopbackRedirect`]).
    pub async fn begin(
        &self,
        config: &McpServerConfig,
        redirect_uri: &str,
    ) -> Result<PendingAuthorization, ToolError> {
        let (_, settings) = http_oauth(config)?;
        let mut manager = self.manager(config).await?;
        let resolution = manager
            .resolve_metadata()
            .await
            .map_err(|e| auth_err(&source(config), e))?;
        check_auth_hosts(config, settings, &resolution.metadata)?;
        manager.set_metadata(resolution.metadata);
        let mut request =
            AuthorizationRequest::new(redirect_uri).with_client_name(self.client_name);
        if !settings.scopes.is_empty() {
            request = request.with_scopes(settings.scopes.iter().cloned());
        }
        if let Some(client_id) = &settings.client_id {
            request = request.with_preregistered_client(client_id.clone());
            if let Some(secret) = self.client_secret(config, settings).await? {
                request = request.with_client_secret(secret);
            }
        }
        let session = AuthorizationSession::new(manager, request)
            .await
            .map_err(|(_, e)| auth_err(&source(config), e))?;
        Ok(PendingAuthorization {
            session,
            source: source(config),
            secret_id: settings.credential_secret_id.clone(),
        })
    }

    /// Asks the service whether this server's sign-in still stands, without calling any of
    /// its tools: the stored refresh token is used once (ADR-0022 §3, so access revoked at
    /// the service is noticed even when nothing uses the server). Only a refusal of the
    /// grant itself (`invalid_grant`) is [`TokenCheck::Refused`]; no usable sign-in stored is
    /// [`TokenCheck::NeedsSignIn`], and a network or server fault [`TokenCheck::Unreachable`].
    /// Neither of those two means the service revoked anything.
    pub async fn check_token(&self, config: &McpServerConfig) -> Result<TokenCheck, ToolError> {
        let manager = match self.authorization_manager(config).await {
            Ok(m) => m,
            Err(e) => {
                return match e.kind {
                    ToolErrorKind::AuthRequired => Ok(TokenCheck::NeedsSignIn),
                    ToolErrorKind::Connection => Ok(TokenCheck::Unreachable),
                    _ => Err(e),
                };
            }
        };
        match manager.refresh_token().await {
            Ok(_) => Ok(TokenCheck::Valid),
            Err(AuthError::TokenRefreshRejected(_)) => Ok(TokenCheck::Refused),
            Err(AuthError::AuthorizationRequired) => Ok(TokenCheck::NeedsSignIn),
            Err(
                AuthError::HttpError(_)
                | AuthError::DiscoveryRequestFailed { .. }
                | AuthError::TokenRefreshFailed(_),
            ) => Ok(TokenCheck::Unreachable),
            Err(e) => Err(auth_err(&source(config), e)),
        }
    }

    /// Whether tokens are stored for this server.
    pub async fn has_credentials(&self, config: &McpServerConfig) -> Result<bool, ToolError> {
        let (_, settings) = http_oauth(config)?;
        let id = settings.credential_secret_id.clone();
        blocking(&self.secrets, move |s| s.get(&id))
            .await
            .map(|v| v.is_some())
            .map_err(|e| err(&source(config), ToolErrorKind::Config, e.to_string()))
    }

    /// Ends this server's sign-in at the service (RFC 7009), so removing it here doesn't
    /// leave a live grant behind. The stored refresh token (else the access token) is sent
    /// to the service's revocation endpoint, found by discovery and required to be https on
    /// the sign-in's own host. It deletes nothing: the caller does, after
    /// [`Revoked::Done`] or [`Revoked::NoEndpoint`]. An error means the service couldn't be
    /// asked or refused, and nothing is known to be revoked: keep the tokens and try again.
    pub async fn revoke(&self, config: &McpServerConfig) -> Result<Revoked, ToolError> {
        let (_, settings) = http_oauth(config)?;
        let _lock = sign_in_lock(&settings.credential_secret_id).await;
        let id = settings.credential_secret_id.clone();
        let stored = blocking(&self.secrets, move |s| s.get(&id))
            .await
            .map_err(|e| err(&source(config), ToolErrorKind::Config, e.to_string()))?;
        let Some(stored) = stored else {
            return Ok(Revoked::NothingStored);
        };
        let credentials: rmcp::transport::auth::StoredCredentials =
            serde_json::from_str(&stored)
                .map_err(|e| err(&source(config), ToolErrorKind::Config, e.to_string()))?;
        let tokens = serde_json::to_value(&credentials.token_response).unwrap_or_default();
        let token_of = |name: &str| tokens.get(name).and_then(|t| t.as_str()).map(str::to_owned);
        // Both are revoked: a service may keep an access token alive after its refresh
        // token is revoked.
        let tokens: Vec<(String, &str)> = [
            (token_of("refresh_token"), "refresh_token"),
            (token_of("access_token"), "access_token"),
        ]
        .into_iter()
        .filter_map(|(t, hint)| t.map(|t| (t, hint)))
        .collect();
        if tokens.is_empty() {
            return Ok(Revoked::NothingStored);
        }
        let manager = self.manager(config).await?;
        let resolution = manager
            .resolve_metadata()
            .await
            .map_err(|e| auth_err(&source(config), e))?;
        check_auth_hosts(config, settings, &resolution.metadata)?;
        let metadata = resolution.metadata;
        let Some(endpoint) = metadata
            .additional_fields
            .get("revocation_endpoint")
            .and_then(|v| v.as_str())
        else {
            return Ok(Revoked::NoEndpoint);
        };
        let endpoint = revocation_url(endpoint, &metadata).ok_or_else(|| {
            err(
                &source(config),
                ToolErrorKind::Config,
                format!(
                    "oauth: the revocation endpoint isn't https on the sign-in's host: {}",
                    outside_text(endpoint)
                ),
            )
        })?;
        let secret = self.client_secret(config, settings).await?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| err(&source(config), ToolErrorKind::Config, e.to_string()))?;
        for (token, hint) in tokens {
            let mut form = vec![
                ("token", token),
                ("token_type_hint", hint.to_owned()),
                ("client_id", credentials.client_id.clone()),
            ];
            if let Some(secret) = &secret {
                form.push(("client_secret", secret.clone()));
            }
            let response = client
                .post(endpoint.clone())
                .header("content-type", "application/x-www-form-urlencoded")
                .body(form_body(&form))
                .send()
                .await
                .map_err(|e| {
                    err(
                        &source(config),
                        ToolErrorKind::Connection,
                        outside_text(&e.to_string()),
                    )
                })?;
            if !response.status().is_success() {
                // RFC 7009 §2.2: a token the service doesn't know is still a 200, so
                // anything else is a refusal or a fault; not everything is revoked.
                return Err(err(
                    &source(config),
                    ToolErrorKind::Connection,
                    format!(
                        "oauth: the service answered {} to the revocation of the {hint}",
                        response.status()
                    ),
                ));
            }
        }
        Ok(Revoked::Done)
    }

    /// Forget stored tokens ("disconnect account").
    pub async fn sign_out(&self, config: &McpServerConfig) -> Result<(), ToolError> {
        let (_, settings) = http_oauth(config)?;
        let _lock = sign_in_lock(&settings.credential_secret_id).await;
        let id = settings.credential_secret_id.clone();
        blocking(&self.secrets, move |s| s.delete(&id))
            .await
            .map_err(|e| err(&source(config), ToolErrorKind::Config, e.to_string()))
    }
}

/// The answer of [`OAuthManager::revoke`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revoked {
    /// The service ended the grant.
    Done,
    /// The service publishes no revocation endpoint: the grant can only be ended in the
    /// person's account at the service.
    NoEndpoint,
    /// No token was stored, so there is nothing to revoke.
    NothingStored,
}

/// `application/x-www-form-urlencoded` text for `pairs`.
fn form_body(pairs: &[(&str, String)]) -> String {
    let mut scratch = reqwest::Url::parse("https://form.invalid/").expect("a constant address");
    scratch
        .query_pairs_mut()
        .extend_pairs(pairs.iter().map(|(k, v)| (*k, v.as_str())));
    scratch.query().unwrap_or_default().to_owned()
}

/// `raw` as the revocation address, only if it is https, has no userinfo or port and is on
/// the host of the sign-in's own authorization or token endpoint.
fn revocation_url(
    raw: &str,
    metadata: &rmcp::transport::auth::AuthorizationMetadata,
) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.host_str()?;
    let same_host = |other: &str| {
        reqwest::Url::parse(other)
            .ok()
            .and_then(|u| u.host_str().map(|h| h == host))
            .unwrap_or(false)
    };
    // Loopback http is only ever an authorization server the library already let through
    // (a local test server); the host rule below ties this address to it.
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    ((url.scheme() == "https" && url.port().is_none() || url.scheme() == "http" && loopback)
        && url.username().is_empty()
        && url.password().is_none()
        && (same_host(&metadata.authorization_endpoint) || same_host(&metadata.token_endpoint)))
    .then_some(url)
}

/// The answer of [`OAuthManager::check_token`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCheck {
    /// The service accepted the stored sign-in.
    Valid,
    /// The service refused the refresh token (`invalid_grant`): access has ended.
    Refused,
    /// No usable sign-in is stored here (none, no refresh token, another client's, or the
    /// service's issuer changed): the person has to sign in again, but nothing says the
    /// service revoked anything.
    NeedsSignIn,
    /// The service couldn't be asked (network, or a fault on its side). Nothing is known.
    Unreachable,
}

/// An authorization server the app knows in advance, for a service the app reaches
/// itself rather than through an MCP server (Microsoft Graph for Outlook, #475). Its
/// endpoints are fixed: no discovery, no dynamic registration. The person's own app is
/// a public client (PKCE, no secret), and its tokens live in the [`SecretStore`] under
/// `credential_secret_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedAuthServer {
    /// Names the target in errors and logs (`outlook`).
    pub source: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    /// The issuer, if known; stored tokens from another issuer are discarded.
    pub issuer: Option<String>,
    /// The API the tokens are for, sent as the RFC 8707 `resource` (rmcp always sends one).
    /// It must match the scopes (Microsoft refuses a mismatch, AADSTS9010010).
    pub resource: String,
    /// The person's own app.
    pub client_id: String,
    /// Exactly what is asked for; never empty.
    pub scopes: Vec<String>,
    pub credential_secret_id: String,
}

/// Microsoft's endpoints for personal accounts (Outlook.com, Hotmail, Live).
pub mod microsoft {
    use super::FixedAuthServer;

    pub const CONSUMERS_AUTHORIZE: &str =
        "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize";
    pub const CONSUMERS_TOKEN: &str =
        "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
    /// Microsoft Graph, the API the tokens are for.
    pub const GRAPH_RESOURCE: &str = "https://graph.microsoft.com";
    /// Without it Microsoft issues no refresh token.
    pub const OFFLINE_ACCESS: &str = "offline_access";
    /// The issuer of personal-account tokens (the consumers tenant).
    pub const CONSUMERS_ISSUER: &str =
        "https://login.microsoftonline.com/9188040d-6c67-4c5b-b112-36a304b66dad/v2.0";

    /// Personal Microsoft accounts with the person's own Entra app, for Microsoft Graph.
    /// `offline_access` is always asked for, so sign-in lasts.
    pub fn consumers(
        source: impl Into<String>,
        client_id: impl Into<String>,
        mut scopes: Vec<String>,
        credential_secret_id: impl Into<String>,
    ) -> FixedAuthServer {
        if !scopes.iter().any(|s| s == OFFLINE_ACCESS) {
            scopes.push(OFFLINE_ACCESS.into());
        }
        FixedAuthServer {
            source: source.into(),
            authorization_endpoint: CONSUMERS_AUTHORIZE.into(),
            token_endpoint: CONSUMERS_TOKEN.into(),
            issuer: Some(CONSUMERS_ISSUER.into()),
            resource: GRAPH_RESOURCE.into(),
            client_id: client_id.into(),
            scopes,
            credential_secret_id: credential_secret_id.into(),
        }
    }
}

/// `https`, or `http` to a loopback address (local test servers), like MCP server URLs.
fn fixed_endpoint_ok(raw: &str) -> bool {
    reqwest::Url::parse(raw).is_ok_and(|u| {
        let host = u.host_str().unwrap_or("");
        let loopback = host == "localhost"
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        (u.scheme() == "https" || (u.scheme() == "http" && loopback))
            && u.host_str().is_some_and(|h| !h.is_empty())
            && u.username().is_empty()
            && u.password().is_none()
    })
}

impl FixedAuthServer {
    pub fn validate(&self) -> Result<(), ToolError> {
        let bad = |m: &str| Err(err(&self.source, ToolErrorKind::Config, m));
        if self.client_id.trim().is_empty() {
            return bad("the app's client ID is missing");
        }
        if self.scopes.is_empty() || self.scopes.iter().any(|s| s.trim().is_empty()) {
            return bad("the scopes to ask for are missing");
        }
        if self.credential_secret_id.trim().is_empty() {
            return bad("no keychain entry is named for the tokens");
        }
        // MCP servers' tokens are `mcp.<id>.oauth`: a fixed server never shares one.
        if self.credential_secret_id.starts_with("mcp.") {
            return bad("a fixed server's tokens can't use an MCP server's keychain entry");
        }
        if !fixed_endpoint_ok(&self.authorization_endpoint)
            || !fixed_endpoint_ok(&self.token_endpoint)
            || !fixed_endpoint_ok(&self.resource)
        {
            return bad("the sign-in endpoints must be https");
        }
        let origin = |raw: &str| reqwest::Url::parse(raw).ok().map(|u| u.origin());
        if origin(&self.authorization_endpoint) != origin(&self.token_endpoint) {
            return bad("the sign-in endpoints must be on one server");
        }
        Ok(())
    }

    fn metadata(&self) -> AuthorizationMetadata {
        let mut m = AuthorizationMetadata::default();
        m.authorization_endpoint = self.authorization_endpoint.clone();
        m.token_endpoint = self.token_endpoint.clone();
        m.issuer = self.issuer.clone();
        m.response_types_supported = Some(vec!["code".into()]);
        // Microsoft's metadata doesn't list it, but its v2.0 endpoints take S256 PKCE.
        m.code_challenge_methods_supported = Some(vec!["S256".into()]);
        m
    }
}

/// Each scope as requested and, for a URL-style scope, its last path part.
fn refresh_scopes(scopes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in scopes {
        for form in [Some(s.as_str()), s.rsplit_once('/').map(|(_, short)| short)]
            .into_iter()
            .flatten()
        {
            if !form.is_empty() && !out.iter().any(|o| o == form) {
                out.push(form.to_owned());
            }
        }
    }
    out
}

impl OAuthManager {
    async fn fixed_manager(
        &self,
        server: &FixedAuthServer,
    ) -> Result<AuthorizationManager, ToolError> {
        server.validate()?;
        // rmcp sends its base URL as the `resource` of every authorization and token
        // request, so the base is the API itself. Nothing is fetched from it.
        let mut manager = AuthorizationManager::new(server.resource.as_str())
            .await
            .map_err(|e| auth_err(&server.source, e))?;
        manager.set_metadata(server.metadata());
        // Azure AD v2 wants the scopes again on a refresh. rmcp sends only those that are in
        // the token response's granted list, and Azure may list them shortened
        // (`Mail.Read` for `https://graph.microsoft.com/Mail.Read`) and leaves
        // `offline_access` out: give both forms, so whichever it granted matches.
        manager.set_refresh_scopes(refresh_scopes(&server.scopes));
        manager.set_credential_store(SecretCredentialStore::new(
            self.secrets.clone(),
            server.credential_secret_id.clone(),
        ));
        Ok(manager)
    }

    /// Start sign-in with a [`FixedAuthServer`]: PKCE S256 with the person's own app, no
    /// discovery and no registration. Then as for an MCP server:
    /// [`PendingAuthorization::complete`] stores the tokens.
    pub async fn begin_fixed(
        &self,
        server: &FixedAuthServer,
        redirect_uri: &str,
    ) -> Result<PendingAuthorization, ToolError> {
        let manager = self.fixed_manager(server).await?;
        let request = AuthorizationRequest::new(redirect_uri)
            .with_client_name(CLIENT_NAME)
            .with_scopes(server.scopes.iter().cloned())
            .with_preregistered_client(server.client_id.clone());
        let session = AuthorizationSession::new(manager, request)
            .await
            .map_err(|(_, e)| auth_err(&server.source, e))?;
        Ok(PendingAuthorization {
            session,
            source: server.source.clone(),
            secret_id: server.credential_secret_id.clone(),
        })
    }

    /// A current access token for a [`FixedAuthServer`], refreshed when it has expired.
    /// `AuthRequired` when nobody has signed in, or the refresh was refused (then sign in
    /// again).
    pub async fn access_token_fixed(&self, server: &FixedAuthServer) -> Result<String, ToolError> {
        let mut manager = self.fixed_manager(server).await?;
        let ready = manager
            .initialize_from_store()
            .await
            .map_err(|e| auth_err(&server.source, e))?;
        if !ready {
            return Err(err(
                &server.source,
                ToolErrorKind::AuthRequired,
                "no stored OAuth credentials; sign in first",
            ));
        }
        manager
            .get_access_token()
            .await
            .map_err(|e| auth_err(&server.source, e))
    }

    /// Whether tokens are stored for a [`FixedAuthServer`].
    pub async fn has_credentials_fixed(&self, server: &FixedAuthServer) -> Result<bool, ToolError> {
        let id = server.credential_secret_id.clone();
        blocking(&self.secrets, move |s| s.get(&id))
            .await
            .map(|v| v.is_some())
            .map_err(|e| err(&server.source, ToolErrorKind::Config, e.to_string()))
    }

    /// Forget the stored tokens of a [`FixedAuthServer`].
    pub async fn sign_out_fixed(&self, server: &FixedAuthServer) -> Result<(), ToolError> {
        let _lock = sign_in_lock(&server.credential_secret_id).await;
        let id = server.credential_secret_id.clone();
        blocking(&self.secrets, move |s| s.delete(&id))
            .await
            .map_err(|e| err(&server.source, ToolErrorKind::Config, e.to_string()))
    }
}

impl HttpAuthProvider for OAuthManager {
    fn authorization_manager(
        &self,
        config: &McpServerConfig,
    ) -> Pin<Box<dyn Future<Output = Result<AuthorizationManager, ToolError>> + Send + '_>> {
        let config = config.clone();
        Box::pin(async move {
            let mut manager = self.manager(&config).await?;
            // A pinned server's endpoints are checked before stored tokens (and the client
            // secret) are used: discover them here, so loading the store doesn't.
            let (_, settings) = http_oauth(&config)?;
            if !settings.auth_hosts.is_empty() {
                let resolution = manager
                    .resolve_metadata()
                    .await
                    .map_err(|e| auth_err(&source(&config), e))?;
                check_auth_hosts(&config, settings, &resolution.metadata)?;
                manager.set_metadata(resolution.metadata);
            }
            let ready = manager
                .initialize_from_store()
                .await
                .map_err(|e| auth_err(&source(&config), e))?;
            if !ready {
                return Err(err(
                    &source(&config),
                    ToolErrorKind::AuthRequired,
                    "no stored OAuth credentials; sign in first",
                ));
            }
            // Loading stored tokens configures the client from its id alone; a server whose
            // token endpoint needs the secret would then refuse every refresh.
            let (_, settings) = http_oauth(&config)?;
            if let (Some(client_id), Some(secret)) = (
                &settings.client_id,
                self.client_secret(&config, settings).await?,
            ) {
                manager
                    .configure_client(
                        // The redirect isn't used to refresh; the client needs one anyway.
                        OAuthClientConfig::new(client_id.clone(), "http://127.0.0.1/callback")
                            .with_client_secret(secret),
                    )
                    .map_err(|e| auth_err(&source(&config), e))?;
            }
            Ok(manager)
        })
    }
}

/// One-shot loopback HTTP listener for the OAuth redirect (RFC 8252 §7.3).
#[derive(Debug)]
pub struct LoopbackRedirect {
    listener: tokio::net::TcpListener,
    redirect_uri: String,
}

impl LoopbackRedirect {
    /// Bind `127.0.0.1` on an ephemeral port; redirect URI is `http://127.0.0.1:<port>/callback`.
    pub async fn bind() -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}/callback"),
        })
    }

    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// Like [`Self::wait`], giving up with `TimedOut` after `timeout` (the user closed the
    /// browser tab, …).
    pub async fn wait_timeout(
        self,
        state: &str,
        timeout: std::time::Duration,
    ) -> std::io::Result<String> {
        tokio::time::timeout(timeout, self.wait(state))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "no OAuth redirect"))?
    }

    /// Wait for the browser to hit `/callback` with this sign-in's `state`
    /// ([`PendingAuthorization::state`]); returns the full redirect URL. The page only says
    /// to return to the app: whether sign-in worked is known after
    /// [`PendingAuthorization::complete`]. A callback with another or no `state` gets a 400
    /// and waiting goes on, so another program can't end the sign-in. Requests to other
    /// paths (favicon…) get a 404, and a connection that doesn't send a request line within
    /// 5 s is dropped.
    pub async fn wait(self, state: &str) -> std::io::Result<String> {
        if state.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a sign-in needs its state to wait for",
            ));
        }
        loop {
            let (mut sock, _) = self.listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let mut len = 0;
            let read_head = async {
                while len < buf.len() {
                    let n = sock.read(&mut buf[len..]).await?;
                    if n == 0 {
                        break;
                    }
                    len += n;
                    if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Ok::<(), std::io::Error>(())
            };
            match tokio::time::timeout(std::time::Duration::from_secs(5), read_head).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) | Err(_) => continue,
            }
            let head = String::from_utf8_lossy(&buf[..len]);
            let target = head
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("")
                .to_owned();
            let base = self.redirect_uri.trim_end_matches("/callback");
            let url = format!("{base}{target}");
            if target.starts_with("/callback")
                && query_value(&url, "state").as_deref() != Some(state)
            {
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }
            if target.starts_with("/callback") {
                let body = "<html><body>Almend received the sign-in response. You can close \
                            this window and return to the app.</body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await?;
                return Ok(url);
            }
            let _ = sock
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecretStore;

    /// Both sign-in endpoints must be https, on a pinned host, with no port and no userinfo:
    /// one good and one bad endpoint, in either order, is refused, and so is a look-alike.
    #[test]
    fn a_pin_needs_both_the_authorization_and_the_token_endpoint_on_a_pinned_host() {
        let cfg = McpServerConfig::http("s", "https://mcp.example/mcp");
        let pinned = OAuthSettings {
            credential_secret_id: "mcp.s.oauth".into(),
            scopes: vec![],
            client_id: None,
            client_secret_id: None,
            auth_hosts: vec!["accounts.example".into()],
        };
        let check = |auth: &str, token: &str| {
            let mut m = rmcp::transport::auth::AuthorizationMetadata::default();
            m.authorization_endpoint = auth.into();
            m.token_endpoint = token.into();
            check_auth_hosts(&cfg, &pinned, &m)
        };
        let good = "https://accounts.example/o/oauth2/auth";
        assert!(check(good, "https://accounts.example/token").is_ok());
        for bad in [
            "https://evil.example/token",
            "https://accounts.example.evil.example/token",
            "https://evil.example/accounts.example",
            "http://accounts.example/token",
            "https://accounts.example:8443/token",
            "https://user:pw@accounts.example/token",
            "not a url",
        ] {
            assert!(check(good, bad).is_err(), "token {bad}");
            assert!(check(bad, good).is_err(), "authorization {bad}");
        }
    }

    #[test]
    fn known_oauth_errors_say_what_to_fix() {
        assert!(
            explain_oauth_error("client_user_mismatch")
                .unwrap()
                .contains("another Google account")
        );
        assert!(
            explain_oauth_error("redirect_uri_mismatch")
                .unwrap()
                .contains("redirect")
        );
        assert!(
            explain_oauth_error("invalid_client")
                .unwrap()
                .contains("client id or secret")
        );
        assert_eq!(explain_oauth_error("something_else"), None);
        assert_eq!(
            oauth_code_in("Server returned error response: invalid_client: bad secret"),
            Some("invalid_client")
        );
    }

    #[tokio::test]
    async fn credential_store_round_trip() {
        let secrets = Arc::new(MemorySecretStore::new());
        let store = SecretCredentialStore::new(secrets.clone(), "mcp.x.oauth");
        assert!(store.load().await.unwrap().is_none());
        store
            .save(StoredCredentials::new(
                "client-1".into(),
                None,
                vec!["a".into()],
                None,
            ))
            .await
            .unwrap();
        let back = store.load().await.unwrap().unwrap();
        assert_eq!(back.client_id, "client-1");
        assert!(secrets.get("mcp.x.oauth").unwrap().is_some());
        store.clear().await.unwrap();
        assert!(secrets.get("mcp.x.oauth").unwrap().is_none());
    }

    /// Loading, saving and clearing tokens wait for the keychain without holding the runtime
    /// (#949): on a one-thread runtime, a task that runs meanwhile releases each call.
    #[tokio::test(flavor = "current_thread")]
    async fn credential_store_leaves_the_runtime_free_while_the_keychain_waits() {
        let (gated, release) = crate::secrets::GatedStore::new();
        let store = SecretCredentialStore::new(gated.clone(), "mcp.x.oauth");
        let releaser = tokio::spawn(async move {
            for _ in 0..4 {
                release.send(()).unwrap();
            }
        });
        assert!(store.load().await.unwrap().is_none());
        store
            .save(StoredCredentials::new(
                "client-1".into(),
                None,
                vec![],
                None,
            ))
            .await
            .unwrap();
        assert_eq!(store.load().await.unwrap().unwrap().client_id, "client-1");
        store.clear().await.unwrap();
        releaser.await.unwrap();
        let here = std::thread::current().id();
        assert!(gated.threads.lock().unwrap().iter().all(|t| *t != here));
    }

    #[tokio::test]
    async fn loopback_captures_callback() {
        let lb = LoopbackRedirect::bind().await.unwrap();
        let uri = lb.redirect_uri().to_owned();
        let waiter = tokio::spawn(async move { lb.wait("xyz").await });
        let addr = uri
            .trim_start_matches("http://")
            .trim_end_matches("/callback")
            .to_owned();
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        // Another program's callback, with another or no state: answered 400, not taken.
        for forged in [
            "GET /callback?error=access_denied&state=other HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /callback?error=access_denied HTTP/1.1\r\nHost: x\r\n\r\n",
        ] {
            let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
            s.write_all(forged.as_bytes()).await.unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).await.unwrap();
            assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
        }
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s.write_all(b"GET /callback?code=abc&state=xyz HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let got = waiter.await.unwrap().unwrap();
        assert_eq!(got, format!("{uri}?code=abc&state=xyz"));

        // Without a state to wait for, nothing is accepted.
        let lb = LoopbackRedirect::bind().await.unwrap();
        assert_eq!(
            lb.wait("").await.unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn microsoft_codes_are_matched_whole_and_win() {
        assert_eq!(
            oauth_code_in("invalid_grant: AADSTS700082: The refresh token has expired"),
            Some("AADSTS700082")
        );
        assert_eq!(
            oauth_code_in("AADSTS70008: expired code"),
            Some("AADSTS70008")
        );
        assert_eq!(oauth_code_in("AADSTS7000821 unknown"), None);
        assert_eq!(
            oauth_code_in("invalid_client: AADSTS999999 then AADSTS700016"),
            Some("AADSTS700016")
        );
        assert_eq!(oauth_code_in("AADSTS"), None);
        for code in AADSTS_CODES {
            assert!(explain_oauth_error(code).is_some(), "{code}");
        }
    }

    #[test]
    fn a_fixed_server_is_checked() {
        let ok = microsoft::consumers(
            "outlook",
            "00000000-0000-0000-0000-000000000000",
            vec!["Mail.Read".into(), "offline_access".into()],
            "outlook.me.oauth",
        );
        ok.validate().unwrap();
        let bad = |f: &dyn Fn(&mut FixedAuthServer)| {
            let mut s = ok.clone();
            f(&mut s);
            assert!(s.validate().is_err(), "{s:?}");
        };
        bad(&|s| s.client_id = " ".into());
        bad(&|s| s.scopes.clear());
        bad(&|s| s.credential_secret_id.clear());
        bad(&|s| s.token_endpoint = "http://login.example/token".into());
        bad(&|s| s.token_endpoint = "https://elsewhere.example/token".into());
        bad(&|s| s.authorization_endpoint = "https://user:pw@login.microsoftonline.com/a".into());
        bad(&|s| s.resource = "http://graph.example".into());
        bad(&|s| s.credential_secret_id = "mcp.gmail.oauth".into());
        assert_eq!(
            refresh_scopes(&[
                "https://graph.microsoft.com/Mail.Read".into(),
                "offline_access".into()
            ]),
            [
                "https://graph.microsoft.com/Mail.Read",
                "Mail.Read",
                "offline_access"
            ]
        );
        assert!(ok.scopes.iter().any(|s| s == microsoft::OFFLINE_ACCESS));
        assert_eq!(
            microsoft::consumers("o", "id", vec!["offline_access".into()], "k").scopes,
            vec!["offline_access".to_string()],
            "not asked for twice"
        );
    }

    #[test]
    fn outside_text_has_no_control_characters_and_is_capped() {
        assert_eq!(
            outside_text("bad\r\nINFO forged line\u{1b}[31m"),
            "bad  INFO forged line [31m"
        );
        let long = "x".repeat(MAX_OUTSIDE_TEXT + 50);
        let cut = outside_text(&long);
        assert_eq!(cut.chars().count(), MAX_OUTSIDE_TEXT + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(outside_text("access_denied"), "access_denied");
        assert_eq!(outside_text("a\u{2028}b\u{202e}c\u{2066}d"), "a b c d");
    }
}
