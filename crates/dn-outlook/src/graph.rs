//! GET requests to Microsoft Graph. The address is fixed, ids are encoded one path segment
//! at a time, a next page is followed only on Graph's own address, answers are capped in
//! size, and throttling (429/503) waits for `Retry-After` a bounded number of times.

use crate::clean;
use dn_agent::BoxFuture;
use dn_tools::error::{ToolError, ToolErrorKind};
use dn_tools::{FixedAuthServer, OAuthManager};
use reqwest::{StatusCode, Url};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// Microsoft Graph v1.0.
pub const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";

const SOURCE: &str = "outlook";

/// Body as text, not HTML; times in UTC (the free-time calculation relies on it).
const PREFER: &str = "outlook.body-content-type=\"text\", outlook.timezone=\"UTC\"";

/// Gives a current access token for each request.
pub trait AccessToken: Send + Sync {
    fn token(&self) -> BoxFuture<'_, Result<String, ToolError>>;
}

/// The person's sign-in: tokens from the keychain, refreshed when they expire.
pub struct OAuthToken {
    pub oauth: OAuthManager,
    pub server: FixedAuthServer,
}

impl AccessToken for OAuthToken {
    fn token(&self) -> BoxFuture<'_, Result<String, ToolError>> {
        Box::pin(self.oauth.access_token_fixed(&self.server))
    }
}

#[derive(Debug, Clone)]
pub struct Limits {
    /// Largest answer read, in bytes.
    pub max_body_bytes: usize,
    /// Most pages followed for one list.
    pub max_pages: usize,
    /// Most waits on throttling before giving up.
    pub max_retries: u32,
    /// Longest `Retry-After` waited for; a longer one is an error at once.
    pub max_retry_wait: Duration,
    /// Per request.
    pub timeout: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_body_bytes: 2 * 1024 * 1024,
            max_pages: 5,
            max_retries: 2,
            max_retry_wait: Duration::from_secs(10),
            timeout: Duration::from_secs(30),
        }
    }
}

pub struct GraphClient {
    base: Url,
    http: reqwest::Client,
    token: Arc<dyn AccessToken>,
    limits: Limits,
}

fn error(kind: ToolErrorKind, msg: impl Into<String>) -> ToolError {
    ToolError::new(SOURCE, kind, msg)
}

/// `https`, or `http` to a loopback address (a local test server).
fn base_ok(u: &Url) -> bool {
    let host = u.host_str().unwrap_or("");
    let loopback = host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    (u.scheme() == "https" || (u.scheme() == "http" && loopback))
        && !host.is_empty()
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
}

impl GraphClient {
    /// The client for Microsoft Graph.
    pub fn new(token: Arc<dyn AccessToken>) -> Result<Self, ToolError> {
        Self::with_base(GRAPH_BASE, token, Limits::default())
    }

    /// Another address or other limits, for tests: plain http is taken for a loopback
    /// address. The app uses [`Self::new`].
    pub fn with_base(
        base: &str,
        token: Arc<dyn AccessToken>,
        limits: Limits,
    ) -> Result<Self, ToolError> {
        let base = Url::parse(base.trim_end_matches('/'))
            .map_err(|e| error(ToolErrorKind::Config, format!("graph address: {e}")))?;
        if !base_ok(&base) {
            return Err(error(
                ToolErrorKind::Config,
                "the Graph address must be https, with no query",
            ));
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(limits.timeout)
            .build()
            .map_err(|e| error(ToolErrorKind::Config, format!("http client: {e}")))?;
        Ok(Self {
            base,
            http,
            token,
            limits,
        })
    }

    /// `GET <base>/<segments…>?<query>`. Each segment is encoded on its own, so an id can't
    /// change the path.
    pub async fn get(&self, segments: &[&str], query: &[(&str, &str)]) -> Result<Value, ToolError> {
        self.fetch(self.url(segments, query)).await
    }

    /// The `value` items of a collection, following `@odata.nextLink` on Graph's own address
    /// up to `max_items` and the page limit.
    pub async fn list(
        &self,
        segments: &[&str],
        query: &[(&str, &str)],
        max_items: usize,
    ) -> Result<Vec<Value>, ToolError> {
        let mut url = self.url(segments, query);
        let mut items = Vec::new();
        for _ in 0..self.limits.max_pages {
            let page = self.fetch(url).await?;
            if let Some(v) = page.get("value").and_then(Value::as_array) {
                items.extend(v.iter().cloned());
            }
            if items.len() >= max_items {
                items.truncate(max_items);
                return Ok(items);
            }
            let Some(next) = page.get("@odata.nextLink").and_then(Value::as_str) else {
                return Ok(items);
            };
            url = Url::parse(next)
                .ok()
                .filter(|u| self.same_api(u))
                .ok_or_else(|| {
                    error(
                        ToolErrorKind::ToolFailed,
                        "graph: the next page isn't on Graph's address; stopped",
                    )
                })?;
        }
        Ok(items)
    }

    fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .expect("an http(s) base has a path")
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    fn same_api(&self, u: &Url) -> bool {
        u.origin() == self.base.origin()
            && u.path().starts_with(&format!("{}/", self.base.path()))
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none()
    }

    async fn fetch(&self, url: Url) -> Result<Value, ToolError> {
        let mut attempt = 0;
        loop {
            let token = self.token.token().await?;
            let resp = self
                .http
                .get(url.clone())
                .bearer_auth(token)
                .header("Prefer", PREFER)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|e| {
                    let kind = if e.is_timeout() {
                        ToolErrorKind::Timeout
                    } else {
                        ToolErrorKind::Connection
                    };
                    error(kind, format!("graph: {}", clean(&e.to_string())))
                })?;
            let status = resp.status();
            if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE
            {
                let wait = retry_after(resp.headers()).unwrap_or(Duration::from_secs(1));
                if attempt < self.limits.max_retries && wait <= self.limits.max_retry_wait {
                    attempt += 1;
                    tokio::time::sleep(wait).await;
                    continue;
                }
                return Err(error(
                    ToolErrorKind::Connection,
                    format!("graph: {status}, retry after {}s", wait.as_secs()),
                )
                .with_person_message(
                    "Outlook is limiting requests right now. Try again in a minute.",
                ));
            }
            let body = self.read_capped(resp).await?;
            if status.is_success() {
                return serde_json::from_slice(&body).map_err(|e| {
                    error(ToolErrorKind::ToolFailed, format!("graph: not JSON: {e}"))
                });
            }
            return Err(graph_error(status, &body));
        }
    }

    async fn read_capped(&self, mut resp: reqwest::Response) -> Result<Vec<u8>, ToolError> {
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            error(
                ToolErrorKind::Connection,
                format!("graph: {}", clean(&e.to_string())),
            )
        })? {
            if body.len() + chunk.len() > self.limits.max_body_bytes {
                return Err(error(
                    ToolErrorKind::ToolFailed,
                    format!(
                        "graph: answer larger than {} bytes",
                        self.limits.max_body_bytes
                    ),
                )
                .with_model_message("The answer was too large. Ask for fewer items."));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

/// Seconds in `Retry-After` (Graph sends seconds, not dates).
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

/// Graph's `{"error": {"code", "message"}}`, as a tool error.
fn graph_error(status: StatusCode, body: &[u8]) -> ToolError {
    let parsed: Option<Value> = serde_json::from_slice(body).ok();
    let field = |name: &str| {
        parsed
            .as_ref()
            .and_then(|v| v.get("error"))
            .and_then(|e| e.get(name))
            .and_then(Value::as_str)
            .map(clean)
            .unwrap_or_default()
    };
    let (code, message) = (field("code"), field("message"));
    let dev = format!("graph: {status} {code}: {message}");
    match status {
        StatusCode::UNAUTHORIZED => {
            error(ToolErrorKind::AuthRequired, dev).with_person_message("Sign in to Outlook again.")
        }
        StatusCode::FORBIDDEN => error(ToolErrorKind::ToolFailed, dev).with_person_message(
            "Outlook didn't allow this. Check that your app has Mail.Read and Calendars.Read.",
        ),
        StatusCode::NOT_FOUND => error(ToolErrorKind::ToolFailed, dev)
            .with_model_message("Not found: the id may be wrong, or the item was deleted."),
        StatusCode::BAD_REQUEST => error(ToolErrorKind::InvalidInput, dev)
            .with_model_message(format!("Outlook refused the request: {message}")),
        _ => error(ToolErrorKind::ToolFailed, dev),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed;
    impl AccessToken for Fixed {
        fn token(&self) -> BoxFuture<'_, Result<String, ToolError>> {
            Box::pin(async { Ok("t".into()) })
        }
    }

    #[test]
    fn ids_cant_change_the_path_and_next_pages_stay_on_graph() {
        let c = GraphClient::new(Arc::new(Fixed)).unwrap();
        let u = c.url(&["me", "messages", "a/../b?x=1#f"], &[("$select", "id")]);
        assert_eq!(
            u.as_str(),
            "https://graph.microsoft.com/v1.0/me/messages/a%2F..%2Fb%3Fx=1%23f?%24select=id"
        );
        let ok = |s: &str| c.same_api(&Url::parse(s).unwrap());
        assert!(ok("https://graph.microsoft.com/v1.0/me/messages?$skip=10"));
        assert!(!ok("https://evil.example/v1.0/me/messages"));
        assert!(!ok("http://graph.microsoft.com/v1.0/me/messages"));
        assert!(!ok("https://graph.microsoft.com/beta/me/messages"));
        assert!(!ok("https://graph.microsoft.com/v1.0evil/x"));
        assert!(!ok("https://user@graph.microsoft.com/v1.0/me"));
    }

    #[test]
    fn only_a_safe_base_is_taken() {
        let t: Arc<dyn AccessToken> = Arc::new(Fixed);
        for bad in [
            "http://graph.microsoft.com/v1.0",
            "https://graph.microsoft.com/v1.0?x=1",
            "https://u:p@graph.microsoft.com/v1.0",
            "ftp://graph.microsoft.com",
        ] {
            assert!(
                GraphClient::with_base(bad, t.clone(), Limits::default()).is_err(),
                "{bad}"
            );
        }
        assert!(GraphClient::with_base("http://127.0.0.1:9/v1.0", t, Limits::default()).is_ok());
    }
}
