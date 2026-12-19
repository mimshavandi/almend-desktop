//! OAuth (authorization code + PKCE, discovery, dynamic registration) against an in-process
//! authorization server + protected MCP server. Tokens end up in the secret store.

mod common;

use axum::Json;
use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use common::fixture::Fixture;
use dn_tools::oauth::FixedAuthServer;
use dn_tools::{
    ConnectionStatus, McpClient, McpServerConfig, McpTransport, MemorySecretStore, OAuthManager,
    OAuthSettings, SecretStore, TokenCheck,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const ACCESS_TOKEN: &str = "test-access-token";

#[derive(Clone, Default)]
struct AuthState {
    /// Like accounts.google.com: no registration endpoint, and the token endpoint takes only
    /// a pre-registered client with its secret (`client_secret_post` or `_basic`).
    own_client: bool,
    /// Like Microsoft's consumers endpoints: a fixed, known server, a public client
    /// (`my-entra-app`, no secret) and AADSTS codes in the error description.
    public_client: bool,
    base: Arc<Mutex<String>>,
    challenge: Arc<Mutex<Option<String>>>,
    token_requests: Arc<Mutex<Vec<HashMap<String, String>>>>,
    /// Like a provider that rotates refresh tokens: each refresh returns a new one and the
    /// old one stops working. The current one is kept here.
    rotate: bool,
    current_refresh: Arc<Mutex<Option<(String, u32)>>>,
    /// RFC 7009: the server publishes a revocation endpoint, at `revocation` when set (else
    /// its own `/revoke`), and answers it with `revoke_status` (200 when 0).
    revocable: bool,
    revocation: Option<String>,
    revoke_status: u16,
    revocations: Arc<Mutex<Vec<HashMap<String, String>>>>,
}

async fn protected_resource(State(s): State<AuthState>) -> impl IntoResponse {
    let base = s.base.lock().unwrap().clone();
    Json(serde_json::json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
    }))
}

async fn as_metadata(State(s): State<AuthState>) -> impl IntoResponse {
    let base = s.base.lock().unwrap().clone();
    let mut doc = as_document(&s, &base);
    if s.revocable {
        doc["revocation_endpoint"] = s
            .revocation
            .clone()
            .unwrap_or_else(|| format!("{base}/revoke"))
            .into();
    }
    Json(doc)
}

async fn revoke(
    State(s): State<AuthState>,
    Form(form): Form<HashMap<String, String>>,
) -> impl IntoResponse {
    s.revocations.lock().unwrap().push(form);
    StatusCode::from_u16(if s.revoke_status == 0 {
        200
    } else {
        s.revoke_status
    })
    .unwrap()
}

fn as_document(s: &AuthState, base: &str) -> serde_json::Value {
    if s.own_client {
        return serde_json::json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/authorize"),
            "token_endpoint": format!("{base}/token"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["client_secret_post", "client_secret_basic"],
        });
    }
    serde_json::json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
    })
}

async fn register(Json(body): Json<serde_json::Value>) -> impl IntoResponse {
    (
        StatusCode::CREATED,
        Json(serde_json::json!({
            "client_id": "dyn-client-1",
            "redirect_uris": body["redirect_uris"],
            "token_endpoint_auth_method": "none",
        })),
    )
}

/// Standard base64, enough for an HTTP Basic header (no dependency for a test).
fn base64_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes().filter_map(val) {
        acc = (acc << 6) | u32::from(c);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// The client id and secret a request carries: in the body, or as HTTP Basic.
fn client_credentials(headers: &HeaderMap, form: &HashMap<String, String>) -> (String, String) {
    if let Some(basic) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
    {
        let pair = String::from_utf8_lossy(&base64_decode(basic)).to_string();
        // The test's id and secret have no characters that HTTP Basic form-encodes.
        let (id, secret) = pair.split_once(':').unwrap_or((pair.as_str(), ""));
        return (id.to_owned(), secret.to_owned());
    }
    (
        form.get("client_id").cloned().unwrap_or_default(),
        form.get("client_secret").cloned().unwrap_or_default(),
    )
}

async fn token(
    State(s): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> impl IntoResponse {
    let mut seen = form.clone();
    let (client_id, client_secret) = client_credentials(&headers, &form);
    seen.insert("seen_client_id".into(), client_id.clone());
    seen.insert("seen_client_secret".into(), client_secret.clone());
    s.token_requests.lock().unwrap().push(seen);
    if s.rotate {
        let grant = form.get("grant_type").map(String::as_str);
        let mut current = s.current_refresh.lock().unwrap();
        let (refresh, n) = match grant {
            Some("authorization_code") => ("rt-0".to_owned(), 0),
            Some("refresh_token") => {
                let Some((cur, n)) = current.clone() else {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({"error": "invalid_grant"})),
                    );
                };
                if form.get("refresh_token") != Some(&cur) {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(serde_json::json!({"error": "invalid_grant"})),
                    );
                }
                (format!("rt-{}", n + 1), n + 1)
            }
            _ => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({"error": "unsupported_grant_type"})),
                );
            }
        };
        *current = Some((refresh.clone(), n));
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "access_token": ACCESS_TOKEN,
                "token_type": "Bearer",
                "expires_in": 3600,
                "refresh_token": refresh,
            })),
        );
    }
    if s.own_client && (client_id != "own-client" || client_secret != "own-secret") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "invalid_client"})),
        );
    }
    if s.public_client && (client_id != "my-entra-app" || !client_secret.is_empty()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "unauthorized_client",
                "error_description": "AADSTS700016: Application with identifier was not found",
            })),
        );
    }
    if (s.own_client || s.public_client)
        && form.get("grant_type").map(String::as_str) == Some("refresh_token")
    {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "access_token": ACCESS_TOKEN,
                "token_type": "Bearer",
                "expires_in": 3600,
            })),
        );
    }
    let ok = form.get("grant_type").map(String::as_str) == Some("authorization_code")
        && form.get("code").map(String::as_str) == Some("the-code")
        && form.get("code_verifier").is_some_and(|v| v.len() >= 43);
    if !ok {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": "invalid_grant"})),
        );
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "access_token": ACCESS_TOKEN,
            "token_type": "Bearer",
            // The own-client test makes the first token expire at once, to see the refresh
            // carry the secret.
            "expires_in": if s.own_client || s.public_client { 1 } else { 3600 },
            "refresh_token": "test-refresh-token",
        })),
    )
}

async fn spawn() -> (String, AuthState) {
    spawn_with(AuthState::default()).await
}

async fn spawn_with(state: AuthState) -> (String, AuthState) {
    let st = state.clone();
    let url = common::spawn_http_router(
        move |router| {
            let guard_state = st.clone();
            let guarded = router.layer(axum::middleware::from_fn(
                move |headers: HeaderMap,
                      req: axum::extract::Request,
                      next: axum::middleware::Next| {
                    let s = guard_state.clone();
                    async move {
                        let ok = headers
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            == Some(&format!("Bearer {ACCESS_TOKEN}"));
                        if ok {
                            next.run(req).await
                        } else {
                            let base = s.base.lock().unwrap().clone();
                            (
                                StatusCode::UNAUTHORIZED,
                                [(
                                    header::WWW_AUTHENTICATE,
                                    format!(
                                        "Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\""
                                    ),
                                )],
                            )
                                .into_response()
                        }
                    }
                },
            ));
            let auth_routes = axum::Router::new()
                .route("/.well-known/oauth-protected-resource/mcp", get(protected_resource))
                .route("/.well-known/oauth-protected-resource", get(protected_resource))
                .route("/.well-known/oauth-authorization-server", get(as_metadata))
                .route("/register", post(register))
                .route("/token", post(token))
                .route("/revoke", post(revoke))
                .with_state(st);
            guarded.merge(auth_routes)
        },
        Fixture::default(),
    )
    .await;
    *state.base.lock().unwrap() = url.trim_end_matches("/mcp").to_owned();
    (url, state)
}

#[tokio::test]
async fn pkce_flow_stores_tokens_and_connects() {
    let (url, state) = spawn().await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = Arc::new(OAuthManager::new(secrets.clone()));
    let mut cfg = McpServerConfig::http("secured", url);
    if let McpTransport::StreamableHttp { oauth, .. } = &mut cfg.transport {
        *oauth = Some(OAuthSettings {
            credential_secret_id: "mcp.secured.oauth".into(),
            scopes: vec!["tools".into()],
            client_id: None,
            client_secret_id: None,
            auth_hosts: Vec::new(),
        });
    }

    // Before sign-in: connecting reports NeedsAuth (→ preflight NeedsConnection).
    let client = McpClient::new(cfg.clone(), secrets.clone())
        .unwrap()
        .with_auth(oauth.clone());
    let e = client.connect().await.unwrap_err();
    assert_eq!(e.kind, dn_tools::error::ToolErrorKind::AuthRequired);
    assert_eq!(client.status(), ConnectionStatus::NeedsAuth);
    assert!(!oauth.has_credentials(&cfg).await.unwrap());

    // Begin: discovery + dynamic registration + PKCE authorize URL.
    let redirect = "http://127.0.0.1:1/callback";
    let pending = oauth.begin(&cfg, redirect).await.unwrap();
    let auth_url = reqwest::Url::parse(pending.authorize_url()).unwrap();
    let q: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(auth_url.path(), "/authorize");
    assert_eq!(q.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(q.get("client_id").map(String::as_str), Some("dyn-client-1"));
    assert_eq!(
        q.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    assert!(q.get("code_challenge").is_some_and(|c| c.len() >= 43));
    assert_eq!(q.get("redirect_uri").map(String::as_str), Some(redirect));
    *state.challenge.lock().unwrap() = q.get("code_challenge").cloned();
    let csrf = q.get("state").cloned().unwrap();

    // A forged state is rejected.
    let pending_bad = oauth.begin(&cfg, redirect).await.unwrap();
    assert!(
        pending_bad
            .complete(&format!("{redirect}?code=the-code&state=forged"))
            .await
            .is_err()
    );

    // Complete with the browser's redirect.
    pending
        .complete(&format!("{redirect}?code=the-code&state={csrf}"))
        .await
        .unwrap();
    let reqs = state.token_requests.lock().unwrap().clone();
    let last = reqs.last().unwrap();
    assert!(last.contains_key("code_verifier"));
    assert_eq!(last.get("redirect_uri").map(String::as_str), Some(redirect));
    let stored = secrets.get("mcp.secured.oauth").unwrap().unwrap();
    assert!(stored.contains(ACCESS_TOKEN));
    assert!(oauth.has_credentials(&cfg).await.unwrap());

    // Now the client connects with the stored bearer token.
    let client = McpClient::new(cfg.clone(), secrets.clone())
        .unwrap()
        .with_auth(oauth.clone());
    let tools = client.list_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "echo"));
    assert_eq!(client.status(), ConnectionStatus::Connected);

    oauth.sign_out(&cfg).await.unwrap();
    assert!(!oauth.has_credentials(&cfg).await.unwrap());
}

/// The person's own app at an authorization server without dynamic registration (Google):
/// the pasted client id and secret (from the secret store) sign in, and token refreshes carry
/// the secret too.
/// An `error=` redirect counts only with this sign-in's `state`: another program can't end
/// a sign-in with a made-up error, and what an error says is cleaned before it's logged.
#[tokio::test]
async fn an_error_redirect_counts_only_with_the_sign_ins_state() {
    let (url, _) = spawn().await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = Arc::new(OAuthManager::new(secrets.clone()));
    let mut cfg = McpServerConfig::http("secured", url);
    if let McpTransport::StreamableHttp { oauth, .. } = &mut cfg.transport {
        *oauth = Some(OAuthSettings {
            credential_secret_id: "mcp.secured.oauth".into(),
            scopes: vec!["tools".into()],
            client_id: None,
            client_secret_id: None,
            auth_hosts: Vec::new(),
        });
    }
    let redirect = "http://127.0.0.1:1/callback";

    for forged in [
        format!("{redirect}?error=access_denied"),
        format!("{redirect}?error=access_denied&state=forged"),
    ] {
        let pending = oauth.begin(&cfg, redirect).await.unwrap();
        let e = pending.complete(&forged).await.unwrap_err();
        assert!(
            e.developer_message.contains("state doesn't match"),
            "{}",
            e.developer_message
        );
        assert!(e.person_message.is_none(), "a forged error isn't explained");
    }

    let pending = oauth.begin(&cfg, redirect).await.unwrap();
    let state = pending.state().unwrap();
    let e = pending
        .complete(&format!(
            "{redirect}?error=access_denied%0D%0Aforged-log-line&state={state}"
        ))
        .await
        .unwrap_err();
    assert!(
        !e.developer_message.contains('\n') && !e.developer_message.contains('\r'),
        "{}",
        e.developer_message
    );
    let pending = oauth.begin(&cfg, redirect).await.unwrap();
    let state = pending.state().unwrap();
    let e = pending
        .complete(&format!("{redirect}?error=access_denied&state={state}"))
        .await
        .unwrap_err();
    assert!(e.person_message.is_some_and(|m| m.contains("cancelled")));
    assert!(!oauth.has_credentials(&cfg).await.unwrap());
}

#[tokio::test]
async fn an_own_client_with_a_secret_signs_in_and_refreshes() {
    let (url, state) = spawn_with(AuthState {
        own_client: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    secrets.set("mcp.own.oauth_client", "own-secret").unwrap();
    let oauth = Arc::new(OAuthManager::new(secrets.clone()));
    let mut cfg = McpServerConfig::http("own", url);
    if let McpTransport::StreamableHttp { oauth, .. } = &mut cfg.transport {
        *oauth = Some(OAuthSettings {
            credential_secret_id: "mcp.own.oauth".into(),
            scopes: vec!["tools".into()],
            client_id: Some("own-client".into()),
            client_secret_id: Some("mcp.own.oauth_client".into()),
            auth_hosts: Vec::new(),
        });
    }
    cfg.validate().unwrap();

    let redirect = "http://127.0.0.1:1/callback";
    let pending = oauth.begin(&cfg, redirect).await.unwrap();
    let auth_url = reqwest::Url::parse(pending.authorize_url()).unwrap();
    let q: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(q.get("client_id").map(String::as_str), Some("own-client"));
    assert!(
        !auth_url.as_str().contains("own-secret"),
        "the secret never goes to the browser"
    );
    let csrf = q.get("state").cloned().unwrap();
    pending
        .complete(&format!("{redirect}?code=the-code&state={csrf}"))
        .await
        .unwrap();
    let first = state
        .token_requests
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_eq!(first["seen_client_id"], "own-client");
    assert_eq!(first["seen_client_secret"], "own-secret");

    // The first token expires at once: connecting refreshes it, with the secret.
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    let client = McpClient::new(cfg.clone(), secrets.clone())
        .unwrap()
        .with_auth(oauth.clone());
    let tools = client.list_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "echo"));
    let reqs = state.token_requests.lock().unwrap().clone();
    let refresh = reqs
        .iter()
        .find(|r| r.get("grant_type").map(String::as_str) == Some("refresh_token"))
        .expect("the token was refreshed");
    assert_eq!(refresh["seen_client_secret"], "own-secret");
}

#[tokio::test]
async fn a_missing_client_secret_is_a_clear_error_before_the_browser_opens() {
    let (url, _) = spawn_with(AuthState {
        own_client: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = Arc::new(OAuthManager::new(secrets.clone()));
    let mut cfg = McpServerConfig::http("own", url);
    if let McpTransport::StreamableHttp { oauth, .. } = &mut cfg.transport {
        *oauth = Some(OAuthSettings {
            credential_secret_id: "mcp.own.oauth".into(),
            scopes: vec![],
            client_id: Some("own-client".into()),
            client_secret_id: Some("mcp.own.oauth_client".into()),
            auth_hosts: Vec::new(),
        });
    }
    let e = oauth
        .begin(&cfg, "http://127.0.0.1:1/callback")
        .await
        .unwrap_err();
    assert!(e.developer_message.contains("client secret"), "{e:?}");

    // A secret without its client id is refused as a setting.
    if let McpTransport::StreamableHttp { oauth: Some(o), .. } = &mut cfg.transport {
        o.client_id = None;
    }
    assert!(cfg.validate().is_err());
}

/// A known authorization server (Microsoft for Outlook, #475): fixed endpoints, no
/// discovery or registration, the person's own public app with PKCE and no secret; tokens
/// in the secret store, refreshed when they expire.
#[tokio::test]
async fn a_fixed_server_signs_in_with_a_public_client_and_refreshes() {
    let (_, state) = spawn_with(AuthState {
        public_client: true,
        ..Default::default()
    })
    .await;
    let base = state.base.lock().unwrap().clone();
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let server = FixedAuthServer {
        source: "outlook".into(),
        authorization_endpoint: format!("{base}/authorize"),
        token_endpoint: format!("{base}/token"),
        issuer: None,
        resource: format!("{base}/api"),
        client_id: "my-entra-app".into(),
        scopes: vec!["Mail.Read".into(), "offline_access".into()],
        credential_secret_id: "outlook.me.oauth".into(),
    };

    let e = oauth.access_token_fixed(&server).await.unwrap_err();
    assert_eq!(e.kind, dn_tools::error::ToolErrorKind::AuthRequired);

    let redirect = "http://127.0.0.1:1/callback";
    let pending = oauth.begin_fixed(&server, redirect).await.unwrap();
    let auth_url = reqwest::Url::parse(pending.authorize_url()).unwrap();
    assert_eq!(
        auth_url.as_str().split('?').next(),
        Some(server.authorization_endpoint.as_str())
    );
    let q: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(q.get("client_id").map(String::as_str), Some("my-entra-app"));
    assert_eq!(
        q.get("scope").map(String::as_str),
        Some("Mail.Read offline_access")
    );
    assert_eq!(
        q.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let state_param = pending.state().unwrap();
    pending
        .complete(&format!("{redirect}?code=the-code&state={state_param}"))
        .await
        .unwrap();
    assert!(oauth.has_credentials_fixed(&server).await.unwrap());
    assert_eq!(
        q.get("resource").map(String::as_str),
        Some(server.resource.as_str()),
        "the resource is the API, not the sign-in server"
    );
    {
        let reqs = state.token_requests.lock().unwrap();
        let first = reqs.first().unwrap();
        assert_eq!(first["seen_client_id"], "my-entra-app");
        assert_eq!(
            first["seen_client_secret"], "",
            "a public client sends no secret"
        );
        assert!(first.contains_key("code_verifier"));
    }

    // The first token expires at once: asking for one refreshes it.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    assert_eq!(
        oauth.access_token_fixed(&server).await.unwrap(),
        ACCESS_TOKEN
    );
    assert!(
        state.token_requests.lock().unwrap().iter().any(|r| r
            .get("grant_type")
            .map(String::as_str)
            == Some("refresh_token")
            && r.get("scope").map(String::as_str) == Some("Mail.Read offline_access")),
        "the token was refreshed, with the scopes again"
    );

    oauth.sign_out_fixed(&server).await.unwrap();
    assert!(!oauth.has_credentials_fixed(&server).await.unwrap());

    // Another app id: Microsoft's AADSTS code in the description says what to fix.
    let wrong = FixedAuthServer {
        client_id: "someone-else".into(),
        ..server.clone()
    };
    let pending = oauth.begin_fixed(&wrong, redirect).await.unwrap();
    let state_param = pending.state().unwrap();
    let e = pending
        .complete(&format!("{redirect}?code=the-code&state={state_param}"))
        .await
        .unwrap_err();
    assert!(
        e.person_message
            .as_deref()
            .is_some_and(|m| m.contains("client ID")),
        "{e:?}"
    );

    // And in the redirect itself.
    let pending = oauth.begin_fixed(&server, redirect).await.unwrap();
    let state_param = pending.state().unwrap();
    let e = pending
        .complete(&format!(
            "{redirect}?error=invalid_request&error_description=AADSTS50011%3A+redirect+mismatch&state={state_param}"
        ))
        .await
        .unwrap_err();
    assert!(
        e.person_message
            .as_deref()
            .is_some_and(|m| m.contains("127.0.0.1")),
        "{e:?}"
    );
}

/// A server pinned to its provider's sign-in hosts (a person's own Google app): sign-in
/// endpoints discovered anywhere else are refused before the browser opens or the client
/// secret is sent, and stored tokens aren't used either.
#[tokio::test]
async fn sign_in_pinned_to_other_hosts_is_refused_before_the_secret_is_sent() {
    let (url, state) = spawn_with(AuthState {
        own_client: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    secrets.set("mcp.own.oauth_client", "own-secret").unwrap();
    let oauth = Arc::new(OAuthManager::new(secrets.clone()));
    let mut cfg = McpServerConfig::http("own", url);
    if let McpTransport::StreamableHttp { oauth, .. } = &mut cfg.transport {
        *oauth = Some(OAuthSettings {
            credential_secret_id: "mcp.own.oauth".into(),
            scopes: vec!["tools".into()],
            client_id: Some("own-client".into()),
            client_secret_id: Some("mcp.own.oauth_client".into()),
            auth_hosts: vec!["accounts.google.com".into(), "oauth2.googleapis.com".into()],
        });
    }
    cfg.validate().unwrap();
    let e = oauth
        .begin(&cfg, "http://127.0.0.1:1/callback")
        .await
        .unwrap_err();
    assert!(
        e.developer_message
            .contains("aren't on accounts.google.com"),
        "{e:?}"
    );
    assert!(e.person_message.is_some());
    assert!(state.token_requests.lock().unwrap().is_empty());

    // Stored tokens aren't used with endpoints elsewhere either.
    secrets
        .set(
            "mcp.own.oauth",
            r#"{"client_id":"own-client","token_response":null,"granted_scopes":[]}"#,
        )
        .unwrap();
    let client = McpClient::new(cfg.clone(), secrets.clone())
        .unwrap()
        .with_auth(oauth.clone());
    assert!(client.connect().await.is_err());
    assert!(state.token_requests.lock().unwrap().is_empty());

    // A pinned host must be a host name.
    if let McpTransport::StreamableHttp { oauth: Some(o), .. } = &mut cfg.transport {
        o.auth_hosts = vec!["accounts.google.com/evil".into()];
    }
    assert!(cfg.validate().is_err());
}

/// Signs in (dynamic registration, or the person's own client) and returns the config.
async fn signed_in(
    url: String,
    secrets: &Arc<MemorySecretStore>,
    oauth: &OAuthManager,
    own: bool,
) -> McpServerConfig {
    let mut cfg = McpServerConfig::http("checked", url);
    if let McpTransport::StreamableHttp { oauth: o, .. } = &mut cfg.transport {
        *o = Some(OAuthSettings {
            credential_secret_id: "mcp.checked.oauth".into(),
            scopes: vec!["tools".into()],
            client_id: own.then(|| "own-client".to_owned()),
            client_secret_id: own.then(|| "mcp.checked.oauth_client".to_owned()),
            auth_hosts: Vec::new(),
        });
    }
    if own {
        secrets
            .set("mcp.checked.oauth_client", "own-secret")
            .unwrap();
    }
    let redirect = "http://127.0.0.1:1/callback";
    let pending = oauth.begin(&cfg, redirect).await.unwrap();
    let csrf = pending.state().unwrap();
    pending
        .complete(&format!("{redirect}?code=the-code&state={csrf}"))
        .await
        .unwrap();
    cfg
}

/// A stored sign-in the service still accepts checks as valid, with no tool called.
#[tokio::test]
async fn a_sign_in_the_service_accepts_checks_as_valid() {
    let (url, _state) = spawn_with(AuthState {
        own_client: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, true).await;
    assert_eq!(oauth.check_token(&cfg).await.unwrap(), TokenCheck::Valid);
}

/// `invalid_grant` on the refresh, or no sign-in stored, means access has ended.
#[tokio::test]
async fn a_refused_refresh_is_refused_and_a_missing_sign_in_needs_signing_in() {
    // This server refuses every refresh with invalid_grant.
    let (url, _state) = spawn().await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, false).await;
    assert_eq!(oauth.check_token(&cfg).await.unwrap(), TokenCheck::Refused);
    // No sign-in stored is not a revocation: the person signs in again, nothing is removed.
    oauth.sign_out(&cfg).await.unwrap();
    assert_eq!(
        oauth.check_token(&cfg).await.unwrap(),
        TokenCheck::NeedsSignIn
    );
}

/// Another client's stored sign-in (the person changed their own Google client ID) is not a
/// revocation either.
#[tokio::test]
async fn another_clients_stored_sign_in_needs_signing_in_and_is_not_refused() {
    let (url, _state) = spawn_with(AuthState {
        own_client: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let mut cfg = signed_in(url, &secrets, &oauth, true).await;
    if let McpTransport::StreamableHttp { oauth: Some(o), .. } = &mut cfg.transport {
        o.client_id = Some("a-new-client".into());
    }
    assert_eq!(
        oauth.check_token(&cfg).await.unwrap(),
        TokenCheck::NeedsSignIn
    );
}

/// A sign-out waits for a refresh that holds the sign-in's lock, so the refresh can't write
/// the token back after it.
#[tokio::test]
async fn a_sign_out_waits_for_the_lock_of_its_sign_in() {
    let held = dn_tools::sign_in_lock("mcp.locked.oauth").await;
    let secrets = Arc::new(MemorySecretStore::new());
    secrets.set("mcp.locked.oauth", "{}").unwrap();
    let oauth = OAuthManager::new(secrets.clone());
    let mut cfg = McpServerConfig::http("locked", "https://locked.example.test/mcp".to_owned());
    if let McpTransport::StreamableHttp { oauth: o, .. } = &mut cfg.transport {
        *o = Some(OAuthSettings {
            credential_secret_id: "mcp.locked.oauth".into(),
            scopes: vec![],
            client_id: None,
            client_secret_id: None,
            auth_hosts: Vec::new(),
        });
    }
    let sign_out = tokio::spawn(async move { oauth.sign_out(&cfg).await });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        secrets.get("mcp.locked.oauth").unwrap().is_some(),
        "the sign-out has to wait"
    );
    drop(held);
    sign_out.await.unwrap().unwrap();
    assert!(secrets.get("mcp.locked.oauth").unwrap().is_none());
}

/// The running client and the check both refresh, and the provider rotates refresh tokens
/// (the old one stops working). The refresh guard makes the second one reload what the first
/// saved, so neither is refused and nothing would be purged (#713).
#[tokio::test]
async fn refreshes_that_race_on_a_rotating_provider_are_not_refused() {
    let (url, state) = spawn_with(AuthState {
        rotate: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, false).await;
    // Several at once: each has loaded the same stored token before any has refreshed.
    let (a, b, c) = tokio::join!(
        oauth.check_token(&cfg),
        oauth.check_token(&cfg),
        oauth.check_token(&cfg)
    );
    for answer in [a, b, c] {
        assert_eq!(answer.unwrap(), TokenCheck::Valid);
    }
    let refreshes = state
        .token_requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.get("grant_type").map(String::as_str) == Some("refresh_token"))
        .count();
    assert_eq!(refreshes, 3, "each check refreshed, one after the other");
}

/// Removing a server ends its grant at the service (RFC 7009) before the tokens go.
#[tokio::test]
async fn revoking_sends_the_refresh_token_to_the_services_endpoint() {
    let (url, state) = spawn_with(AuthState {
        own_client: true,
        revocable: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, true).await;
    assert_eq!(
        oauth.revoke(&cfg).await.unwrap(),
        dn_tools::oauth::Revoked::Done
    );
    let sent = state.revocations.lock().unwrap().clone();
    assert_eq!(sent.len(), 2, "the refresh token and the access token");
    assert!(
        sent.iter()
            .all(|f| f["client_id"] == "own-client" && !f["token"].is_empty())
    );
    let hints: Vec<&str> = sent.iter().map(|f| f["token_type_hint"].as_str()).collect();
    assert!(hints.contains(&"refresh_token") && hints.contains(&"access_token"));
    // It deletes nothing itself: the caller does, once this says Done.
    assert!(oauth.has_credentials(&cfg).await.unwrap());
}

#[tokio::test]
async fn a_refused_or_unreachable_revocation_is_an_error_and_a_missing_endpoint_is_said() {
    let (url, _s) = spawn_with(AuthState {
        own_client: true,
        revocable: true,
        revoke_status: 500,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, true).await;
    assert!(oauth.revoke(&cfg).await.is_err());

    let (url, _s) = spawn_with(AuthState {
        own_client: true,
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, true).await;
    assert_eq!(
        oauth.revoke(&cfg).await.unwrap(),
        dn_tools::oauth::Revoked::NoEndpoint
    );
    oauth.sign_out(&cfg).await.unwrap();
    assert_eq!(
        oauth.revoke(&cfg).await.unwrap(),
        dn_tools::oauth::Revoked::NothingStored
    );
}

/// A revocation address on another host is never sent a token.
#[tokio::test]
async fn a_revocation_endpoint_on_another_host_is_refused() {
    let (url, state) = spawn_with(AuthState {
        own_client: true,
        revocable: true,
        revocation: Some("https://evil.example/revoke".into()),
        ..Default::default()
    })
    .await;
    let secrets = Arc::new(MemorySecretStore::new());
    let oauth = OAuthManager::new(secrets.clone());
    let cfg = signed_in(url, &secrets, &oauth, true).await;
    assert!(oauth.revoke(&cfg).await.is_err());
    assert!(state.revocations.lock().unwrap().is_empty());
}
