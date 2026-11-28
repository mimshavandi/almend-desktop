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

use crate::client::HttpAuthProvider;
use crate::config::{McpServerConfig, McpTransport, OAuthSettings};
use crate::error::{ToolError, ToolErrorKind};
use crate::secrets::SecretStore;
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession, CredentialStore,
    OAuthClientConfig, StoredCredentials,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CLIENT_NAME: &str = "Demios Desktop";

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

    fn load_sync(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let raw = self
            .secrets
            .get(&self.secret_id)
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))?;
        raw.map(|s| {
            serde_json::from_str(&s).map_err(|e| AuthError::CredentialStoreError(e.to_string()))
        })
        .transpose()
    }

    fn save_sync(&self, credentials: &StoredCredentials) -> Result<(), AuthError> {
        let s = serde_json::to_string(credentials)
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))?;
        self.secrets
            .set(&self.secret_id, &s)
            .map_err(|e| AuthError::CredentialStoreError(e.to_string()))
    }

    fn clear_sync(&self) -> Result<(), AuthError> {
        self.secrets
            .delete(&self.secret_id)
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
        Box::pin(async move { self.load_sync() })
    }

    fn save<'life0, 'async_trait>(
        &'life0 self,
        credentials: StoredCredentials,
    ) -> BoxFut<'async_trait, Result<(), AuthError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { self.save_sync(&credentials) })
    }

    fn clear<'life0, 'async_trait>(&'life0 self) -> BoxFut<'async_trait, Result<(), AuthError>>
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move { self.clear_sync() })
    }
}

/// Creates authorization managers for servers with `oauth` settings.
#[derive(Clone)]
pub struct OAuthManager {
    secrets: Arc<dyn SecretStore>,
}

impl std::fmt::Debug for OAuthManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthManager").finish_non_exhaustive()
    }
}

fn err(config: &McpServerConfig, kind: ToolErrorKind, msg: impl Into<String>) -> ToolError {
    ToolError::new(format!("mcp.{}", config.id), kind, msg)
}

/// What an OAuth error code means for the person, and what to fix (RFC 6749 §4.1.2.1 and
/// §5.2, and Google's own codes for a person's own app).
pub fn explain_oauth_error(code: &str) -> Option<&'static str> {
    Some(match code {
        "access_denied" => "Sign-in was cancelled or not allowed. Try again and allow access.",
        "invalid_client" | "unauthorized_client" => {
            "The service didn't accept the app's client id or secret. Check both, and that the \
             client is a Desktop app (for Google, marked for an AI-powered agent)."
        }
        "redirect_uri_mismatch" => {
            "The app's redirect address isn't allowed for this client. For a Desktop client \
             no redirect needs adding; for Microsoft, add http://localhost under \
             \"Mobile and desktop applications\"."
        }
        "invalid_scope" => {
            "The service didn't accept the permissions asked for. Check the scopes added to \
             the app."
        }
        "client_user_mismatch" => {
            "This client belongs to another Google account. A Personal-mode client only \
             works for the account that made it."
        }
        "admin_policy_enforced" | "org_internal" => {
            "Your organisation's admin doesn't allow this app. Ask them to allow it."
        }
        "invalid_grant" => "Sign-in expired or was revoked. Sign in again.",
        _ => return None,
    })
}

/// The first OAuth error code named in `text`, if any.
fn oauth_code_in(text: &str) -> Option<&'static str> {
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

fn auth_err(config: &McpServerConfig, e: AuthError) -> ToolError {
    let text = e.to_string();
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
    let e = err(config, kind, format!("oauth: {text}"));
    match explained {
        Some(m) => e.with_person_message(m),
        None => e,
    }
}

impl OAuthManager {
    /// The pre-registered client's secret, if the server's settings name one. A named
    /// secret that isn't in the store is an error, so sign-in never goes ahead without it.
    fn client_secret(
        &self,
        config: &McpServerConfig,
        settings: &OAuthSettings,
    ) -> Result<Option<String>, ToolError> {
        let Some(id) = &settings.client_secret_id else {
            return Ok(None);
        };
        match self.secrets.get(id) {
            Ok(Some(v)) if !v.trim().is_empty() => Ok(Some(v)),
            Ok(_) => Err(err(
                config,
                ToolErrorKind::Config,
                "the client secret for this server isn't stored any more; enter it again",
            )
            .with_person_message(
                "The app's client secret isn't saved any more. Enter it again in the server's \
                 settings.",
            )),
            Err(e) => Err(err(config, ToolErrorKind::Config, e.to_string())),
        }
    }
}

fn http_oauth(config: &McpServerConfig) -> Result<(&str, &OAuthSettings), ToolError> {
    match &config.transport {
        McpTransport::StreamableHttp {
            url,
            oauth: Some(o),
            ..
        } => Ok((url.as_str(), o)),
        _ => Err(err(
            config,
            ToolErrorKind::Config,
            "server is not an HTTP server with oauth settings",
        )),
    }
}

/// A started authorization, waiting for the browser redirect.
pub struct PendingAuthorization {
    session: AuthorizationSession,
    config: McpServerConfig,
}

impl std::fmt::Debug for PendingAuthorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingAuthorization")
            .field("server_id", &self.config.id)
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

    /// Exchange the code from the redirect URL (validates `state`, sends the PKCE verifier)
    /// and store the tokens.
    pub async fn complete(self, callback_url: &str) -> Result<(), ToolError> {
        // The service sent the browser back with an error (RFC 6749 §4.1.2.1): say what it
        // means instead of a generic failure.
        if let Some(code) = reqwest::Url::parse(callback_url).ok().and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "error")
                .map(|(_, v)| v.into_owned())
        }) {
            let e = err(
                &self.config,
                ToolErrorKind::AuthRequired,
                format!("oauth: the service refused sign-in: {code}"),
            );
            return Err(match explain_oauth_error(&code) {
                Some(m) => e.with_person_message(m),
                None => e,
            });
        }
        self.session
            .handle_callback_url(callback_url)
            .await
            .map(|_| ())
            .map_err(|e| auth_err(&self.config, e))
    }
}

impl OAuthManager {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self { secrets }
    }

    async fn manager(&self, config: &McpServerConfig) -> Result<AuthorizationManager, ToolError> {
        let (url, settings) = http_oauth(config)?;
        // `new` permits a loopback authorization server only when the MCP server itself is
        // loopback (local dev/test servers) and always rejects link-local/metadata addresses.
        let mut manager = AuthorizationManager::new(url)
            .await
            .map_err(|e| auth_err(config, e))?;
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
            .map_err(|e| auth_err(config, e))?;
        manager.set_metadata(resolution.metadata);
        let mut request = AuthorizationRequest::new(redirect_uri).with_client_name(CLIENT_NAME);
        if !settings.scopes.is_empty() {
            request = request.with_scopes(settings.scopes.iter().cloned());
        }
        if let Some(client_id) = &settings.client_id {
            request = request.with_preregistered_client(client_id.clone());
            if let Some(secret) = self.client_secret(config, settings)? {
                request = request.with_client_secret(secret);
            }
        }
        let session = AuthorizationSession::new(manager, request)
            .await
            .map_err(|(_, e)| auth_err(config, e))?;
        Ok(PendingAuthorization {
            session,
            config: config.clone(),
        })
    }

    /// Whether tokens are stored for this server.
    pub fn has_credentials(&self, config: &McpServerConfig) -> Result<bool, ToolError> {
        let (_, settings) = http_oauth(config)?;
        self.secrets
            .get(&settings.credential_secret_id)
            .map(|v| v.is_some())
            .map_err(|e| err(config, ToolErrorKind::Config, e.to_string()))
    }

    /// Forget stored tokens ("disconnect account").
    pub fn sign_out(&self, config: &McpServerConfig) -> Result<(), ToolError> {
        let (_, settings) = http_oauth(config)?;
        self.secrets
            .delete(&settings.credential_secret_id)
            .map_err(|e| err(config, ToolErrorKind::Config, e.to_string()))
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
            let ready = manager
                .initialize_from_store()
                .await
                .map_err(|e| auth_err(&config, e))?;
            if !ready {
                return Err(err(
                    &config,
                    ToolErrorKind::AuthRequired,
                    "no stored OAuth credentials; sign in first",
                ));
            }
            // Loading stored tokens configures the client from its id alone; a server whose
            // token endpoint needs the secret would then refuse every refresh.
            let (_, settings) = http_oauth(&config)?;
            if let (Some(client_id), Some(secret)) =
                (&settings.client_id, self.client_secret(&config, settings)?)
            {
                manager
                    .configure_client(
                        // The redirect isn't used to refresh; the client needs one anyway.
                        OAuthClientConfig::new(client_id.clone(), "http://127.0.0.1/callback")
                            .with_client_secret(secret),
                    )
                    .map_err(|e| auth_err(&config, e))?;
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
    pub async fn wait_timeout(self, timeout: std::time::Duration) -> std::io::Result<String> {
        tokio::time::timeout(timeout, self.wait())
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "no OAuth redirect"))?
    }

    /// Wait for the browser to hit `/callback`; returns the full redirect URL. The page only
    /// says to return to the app: whether sign-in worked is known after
    /// [`PendingAuthorization::complete`]. Requests to other paths (favicon…) get a 404, and a
    /// connection that doesn't send a request line within 5 s is dropped.
    pub async fn wait(self) -> std::io::Result<String> {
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
            if target.starts_with("/callback") {
                let body = "<html><body>Demios received the sign-in response. You can close \
                            this window and return to the app.</body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await?;
                let base = self.redirect_uri.trim_end_matches("/callback");
                return Ok(format!("{base}{target}"));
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

    #[tokio::test]
    async fn loopback_captures_callback() {
        let lb = LoopbackRedirect::bind().await.unwrap();
        let uri = lb.redirect_uri().to_owned();
        let waiter = tokio::spawn(lb.wait());
        let addr = uri
            .trim_start_matches("http://")
            .trim_end_matches("/callback")
            .to_owned();
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        s.write_all(b"GET /callback?code=abc&state=xyz HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let got = waiter.await.unwrap().unwrap();
        assert_eq!(got, format!("{uri}?code=abc&state=xyz"));
    }
}
