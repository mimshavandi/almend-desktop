//! `window.almend.fetch` (ADR-0024 §4.4, Amendment E): an artifact's request to a site the person
//! allowed. Every request goes through its own egress proxy, which resolves the name once and
//! connects only to a public address, so a name pointed at this computer or the local network
//! (DNS rebinding included) is refused after DNS. No cookies, no system proxy, no credentials of
//! the app, and no `Authorization` or `Cookie` header from the page. Redirects are followed by
//! hand: every hop must be https and on the artifact's list.

use base64::Engine;
use dn_artifacts::sites::normalize;
use dn_sandbox::egress::{AllowList, EgressProxy, Resolver, is_public, system_resolver};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::time::Duration;
use url::Url;

/// The largest request body, in bytes.
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
/// The largest response body, in bytes.
pub const MAX_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
/// Redirects followed before the request fails.
pub const MAX_REDIRECTS: usize = 5;
/// The whole request, redirects included.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// Making the connection, inside [`TIMEOUT`].
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a request failed. `code` and `message` are what the artifact's code gets: the message
/// names the site (a valid host name) and never anything else the page sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetError {
    pub code: &'static str,
    pub message: String,
}

fn err(code: &'static str, message: impl Into<String>) -> NetError {
    NetError {
        code,
        message: message.into(),
    }
}

/// A checked request.
#[derive(Debug)]
pub struct Request {
    pub url: Url,
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

/// Headers the page may not set: the browser's or the host's own, and anything that carries a
/// credential of the person or the app.
fn forbidden_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(
        n.as_str(),
        "host"
            | "cookie"
            | "cookie2"
            | "set-cookie"
            | "authorization"
            | "origin"
            | "referer"
            | "user-agent"
            | "content-length"
            | "connection"
            | "keep-alive"
            | "transfer-encoding"
            | "upgrade"
            | "te"
            | "trailer"
            | "expect"
            | "dnt"
            | "via"
            | "forwarded"
            | "date"
    ) || n.starts_with("proxy-")
        || n.starts_with("sec-")
        || n.starts_with("x-forwarded-")
}

/// Turns the artifact's arguments into a request: `{ url, method?, headers?, body?, bodyBase64? }`.
pub fn parse_request(params: &Value) -> Result<Request, NetError> {
    let raw = params
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| err("invalid", "`url` must be a string"))?;
    let url = Url::parse(raw).map_err(|_| err("invalid", "`url` isn't a web address"))?;
    check_target(&url)?;
    let method = match params
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
    {
        m if m.eq_ignore_ascii_case("GET") => Method::GET,
        m if m.eq_ignore_ascii_case("HEAD") => Method::HEAD,
        m if m.eq_ignore_ascii_case("POST") => Method::POST,
        m if m.eq_ignore_ascii_case("PUT") => Method::PUT,
        m if m.eq_ignore_ascii_case("PATCH") => Method::PATCH,
        m if m.eq_ignore_ascii_case("DELETE") => Method::DELETE,
        _ => return Err(err("invalid", "That method isn't allowed")),
    };
    let mut headers = HeaderMap::new();
    if let Some(h) = params.get("headers") {
        let h = h
            .as_object()
            .ok_or_else(|| err("invalid", "`headers` must be an object"))?;
        for (k, v) in h {
            if forbidden_header(k) {
                continue; // dropped, never forwarded
            }
            let v = v
                .as_str()
                .ok_or_else(|| err("invalid", "A header value must be a string"))?;
            let name = HeaderName::from_bytes(k.as_bytes())
                .map_err(|_| err("invalid", "A header name isn't valid"))?;
            let value = HeaderValue::from_str(v)
                .map_err(|_| err("invalid", "A header value isn't valid"))?;
            headers.append(name, value);
        }
    }
    let body = match (params.get("body"), params.get("bodyBase64")) {
        (Some(_), Some(_)) => return Err(err("invalid", "Give `body` or `bodyBase64`, not both")),
        (Some(b), None) => b
            .as_str()
            .ok_or_else(|| err("invalid", "`body` must be a string"))?
            .as_bytes()
            .to_vec(),
        (None, Some(b)) => base64::engine::general_purpose::STANDARD
            .decode(
                b.as_str()
                    .ok_or_else(|| err("invalid", "`bodyBase64` must be a string"))?,
            )
            .map_err(|_| err("invalid", "`bodyBase64` isn't Base64"))?,
        (None, None) => Vec::new(),
    };
    if body.len() > MAX_REQUEST_BYTES {
        return Err(err("too_large", "The request body is too large"));
    }
    if !body.is_empty() && matches!(method, Method::GET | Method::HEAD) {
        return Err(err("invalid", "A GET or HEAD request has no body"));
    }
    Ok(Request {
        url,
        method,
        headers,
        body,
    })
}

/// The host of an address that is https, on the default port, with no user name, and a name
/// (never an address) that isn't on this computer's network. Returns it in ASCII.
fn check_target(url: &Url) -> Result<String, NetError> {
    if url.scheme() != "https" {
        return Err(err("invalid", "Only https addresses can be reached"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(err(
            "invalid",
            "An address with a user name can't be reached",
        ));
    }
    if url.port().is_some_and(|p| p != 443) {
        return Err(err("invalid", "Only the default https port can be reached"));
    }
    let host = url
        .host_str()
        .ok_or_else(|| err("invalid", "`url` has no site"))?;
    normalize(host).map(|s| s.host).map_err(|_| {
        err(
            "site_not_allowed",
            "Almend can't reach addresses on this computer or your network",
        )
    })
}

/// What goes back to the artifact: the status, a few headers, and the body in Base64.
fn answer(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> Value {
    let mut h = serde_json::Map::new();
    for name in [
        "content-type",
        "content-language",
        "etag",
        "last-modified",
        "cache-control",
        "retry-after",
        "location",
    ] {
        if let Some(v) = headers.get(name).and_then(|v| v.to_str().ok()) {
            h.insert(name.into(), Value::String(v.into()));
        }
    }
    json!({
        "status": status.as_u16(),
        "headers": h,
        "bodyBase64": base64::engine::general_purpose::STANDARD.encode(body),
    })
}

/// Moves `req` to the redirect's target. Headers meant for one site never go to another, and a
/// body is never sent to a site the person did not choose for this request: a 307/308 with a
/// body to another host is refused rather than re-sent.
fn follow(req: &mut Request, status: StatusCode, next: Url) -> Result<(), NetError> {
    let moves_host = next.host_str() != req.url.host_str();
    let keeps_body = !matches!(
        status,
        StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND | StatusCode::SEE_OTHER
    ) || req.method == Method::HEAD;
    if moves_host && keeps_body && !req.body.is_empty() {
        return Err(err(
            "network",
            "A redirect would send the request body to another site",
        ));
    }
    if moves_host {
        req.headers.clear();
    }
    req.url = next;
    if !keeps_body {
        req.method = Method::GET;
        req.body.clear();
    }
    Ok(())
}

/// How a request reaches the network: the resolver and the address policy. The app's own are
/// [`system_resolver`] and [`is_public`]; tests give others.
#[derive(Clone)]
pub struct Net {
    resolve: Resolver,
    may_connect: fn(IpAddr) -> bool,
}

impl Net {
    pub fn system() -> Self {
        Self {
            resolve: system_resolver(),
            may_connect: is_public,
        }
    }

    #[cfg(test)]
    fn with(resolve: Resolver, may_connect: fn(IpAddr) -> bool) -> Self {
        Self {
            resolve,
            may_connect,
        }
    }

    /// Runs `req`. `on_list` says whether a host (ASCII) is on the artifact's list *right now*;
    /// it is asked for the first request and for every redirect hop.
    pub async fn fetch(
        &self,
        mut req: Request,
        on_list: &(dyn Fn(&str) -> bool + Send + Sync),
    ) -> Result<Value, NetError> {
        let started = tokio::time::Instant::now();
        for hop in 0..=MAX_REDIRECTS {
            let host = check_target(&req.url)?;
            if !on_list(&host) {
                return Err(err(
                    "site_not_allowed",
                    format!("This site isn't allowed for this artifact: {host}"),
                ));
            }
            let left = TIMEOUT
                .checked_sub(started.elapsed())
                .ok_or_else(|| err("timeout", "The site took too long to answer"))?;
            let allow = AllowList::parse(&[format!("{host}:443")])
                .map_err(|_| err("invalid", "`url` isn't a site name"))?;
            let proxy = EgressProxy::start_with(allow, self.resolve.clone(), self.may_connect)
                .await
                .map_err(|_| err("failed", "Couldn't start the request"))?;
            // No cookie jar (the feature is off), no system proxy, no pooled connection, no
            // automatic redirect: this client lives for one hop of one request.
            let client = reqwest::Client::builder()
                .no_proxy()
                .proxy(
                    reqwest::Proxy::all(format!("http://{}", proxy.addr()))
                        .map_err(|_| err("failed", "Couldn't start the request"))?,
                )
                .redirect(reqwest::redirect::Policy::none())
                .https_only(true)
                .referer(false)
                .pool_max_idle_per_host(0)
                .user_agent("Almend")
                .connect_timeout(left.min(CONNECT_TIMEOUT))
                .timeout(left)
                .build()
                .map_err(|_| err("failed", "Couldn't start the request"))?;
            let mut r = client
                .request(req.method.clone(), req.url.clone())
                .headers(req.headers.clone());
            if !req.body.is_empty() {
                r = r.body(req.body.clone());
            }
            let mut resp = match r.send().await {
                Ok(r) => r,
                Err(e) => {
                    return Err(if proxy.refused() > 0 {
                        err(
                            "site_not_allowed",
                            format!("Almend didn't connect to {host}: it isn't a public address"),
                        )
                    } else if e.is_timeout() {
                        err("timeout", "The site took too long to answer")
                    } else {
                        err("network", format!("Couldn't reach {host}"))
                    });
                }
            };
            let status = resp.status();
            if status.is_redirection() && status != StatusCode::NOT_MODIFIED {
                let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                else {
                    return Err(err(
                        "network",
                        format!("{host} sent a redirect with no place to go"),
                    ));
                };
                if hop == MAX_REDIRECTS {
                    return Err(err("network", "Too many redirects"));
                }
                let next = req.url.join(loc).map_err(|_| {
                    err("network", "A redirect led somewhere that isn't an address")
                })?;
                follow(&mut req, status, next)?;
                continue;
            }
            if resp
                .content_length()
                .is_some_and(|n| n > MAX_RESPONSE_BYTES as u64)
            {
                return Err(err("too_large", "The answer is too large"));
            }
            let mut body = Vec::new();
            while let Some(chunk) = resp
                .chunk()
                .await
                .map_err(|_| err("network", format!("Couldn't read the answer from {host}")))?
            {
                if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                    return Err(err("too_large", "The answer is too large"));
                }
                body.extend_from_slice(&chunk);
            }
            return Ok(answer(status, resp.headers(), &body));
        }
        Err(err("network", "Too many redirects"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn req(p: Value) -> Result<Request, NetError> {
        parse_request(&p)
    }

    #[test]
    fn only_https_on_the_default_port_to_a_name_is_a_request() {
        assert!(req(json!({"url": "https://api.example.com/v1?x=1"})).is_ok());
        assert!(req(json!({"url": "https://api.example.com:443/"})).is_ok());
        for u in [
            "http://api.example.com/",
            "https://api.example.com:8443/",
            "https://user:pw@api.example.com/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://192.168.1.5/",
            "https://printer.local/",
            "https://2130706433/",
            "ftp://api.example.com/",
            "file:///etc/passwd",
            "data:text/plain,hi",
            "not a url",
        ] {
            assert!(req(json!({"url": u})).is_err(), "{u}");
        }
        assert!(req(json!({})).is_err());
    }

    #[test]
    fn the_page_cannot_send_a_credential_or_the_hosts_own_headers() {
        let r = req(json!({"url": "https://a.example.com/", "headers": {
            "Authorization": "Bearer x", "Cookie": "a=b", "cookie": "a=b", "Proxy-Authorization": "x", "Host": "evil",
            "Origin": "x", "Referer": "x", "Sec-Fetch-Mode": "x", "X-Forwarded-For": "x", "Content-Length": "9",
            "Accept": "application/json", "X-Api-Key": "k"}}))
        .unwrap();
        let names: Vec<_> = r.headers.keys().map(|k| k.as_str().to_owned()).collect();
        assert_eq!(names, ["accept", "x-api-key"]);
    }

    #[test]
    fn methods_bodies_and_sizes_are_checked() {
        assert!(req(json!({"url": "https://a.example.com/", "method": "TRACE"})).is_err());
        assert!(req(json!({"url": "https://a.example.com/", "method": "CONNECT"})).is_err());
        assert!(
            req(json!({"url": "https://a.example.com/", "body": "x"})).is_err(),
            "GET with a body"
        );
        assert!(req(json!({"url": "https://a.example.com/", "method": "POST", "body": "x", "bodyBase64": "eA=="})).is_err());
        assert_eq!(
            req(json!({"url": "https://a.example.com/", "method": "post", "bodyBase64": "eA=="}))
                .unwrap()
                .body,
            b"x"
        );
        let big = "x".repeat(MAX_REQUEST_BYTES + 1);
        assert_eq!(
            req(json!({"url": "https://a.example.com/", "method": "POST", "body": big}))
                .unwrap_err()
                .code,
            "too_large"
        );
    }

    fn resolves_to(ip: &'static str) -> Resolver {
        Arc::new(move |_, port| {
            Box::pin(async move { Ok(vec![std::net::SocketAddr::new(ip.parse().unwrap(), port)]) })
        })
    }

    fn ok_for_nothing_private(ip: IpAddr) -> bool {
        is_public(ip)
    }

    /// A name on the list that resolves to a loopback, private or link-local address is refused
    /// after DNS: the proxy never connects, so DNS rebinding reaches nothing.
    #[tokio::test]
    async fn a_name_that_resolves_to_a_private_address_is_refused_after_dns() {
        for ip in [
            "127.0.0.1",
            "10.0.0.5",
            "192.168.1.9",
            "169.254.169.254",
            "::1",
            "fd00::1",
            "0.0.0.0",
        ] {
            let net = Net::with(resolves_to(ip), ok_for_nothing_private);
            let e = net
                .fetch(
                    req(json!({"url": "https://api.example.com/"})).unwrap(),
                    &|h| h == "api.example.com",
                )
                .await
                .unwrap_err();
            assert_eq!(e.code, "site_not_allowed", "{ip}: {}", e.message);
            assert!(e.message.contains("public address"), "{ip}: {}", e.message);
        }
    }

    #[tokio::test]
    async fn a_site_off_the_list_is_refused_before_any_connection() {
        let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let h = Arc::clone(&hit);
        let resolve: Resolver = Arc::new(move |_, _| {
            h.store(true, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Ok(vec![]) })
        });
        let net = Net::with(resolve, is_public);
        let e = net
            .fetch(
                req(json!({"url": "https://other.example.com/"})).unwrap(),
                &|h| h == "api.example.com",
            )
            .await
            .unwrap_err();
        assert_eq!(e.code, "site_not_allowed");
        assert_eq!(
            e.message,
            "This site isn't allowed for this artifact: other.example.com"
        );
        assert!(
            !hit.load(std::sync::atomic::Ordering::SeqCst),
            "not even resolved"
        );
    }

    #[test]
    fn a_redirect_to_another_site_never_carries_the_body_or_headers() {
        let post = || {
            req(
                json!({"url": "https://a.example.com/", "method": "POST", "body": "secret",
                "headers": {"X-Api-Key": "k"}}),
            )
            .unwrap()
        };
        let other = Url::parse("https://b.example.com/x").unwrap();
        let same = Url::parse("https://a.example.com/y").unwrap();
        // 307/308 to another host: refused, nothing re-sent.
        for s in [
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::PERMANENT_REDIRECT,
        ] {
            assert_eq!(
                follow(&mut post(), s, other.clone()).unwrap_err().code,
                "network"
            );
        }
        // 301/302/303 become a GET without the body, headers dropped for the other host.
        let mut r = post();
        follow(&mut r, StatusCode::SEE_OTHER, other).unwrap();
        assert_eq!(
            (r.method.clone(), r.body.len(), r.headers.len()),
            (Method::GET, 0, 0)
        );
        // Same host, 307: the request is kept whole.
        let mut r = post();
        follow(&mut r, StatusCode::TEMPORARY_REDIRECT, same).unwrap();
        assert_eq!(
            (r.method.clone(), r.body.len(), r.headers.len()),
            (Method::POST, 6, 1)
        );
    }

    #[test]
    fn what_goes_back_is_status_a_few_headers_and_the_body() {
        let mut h = HeaderMap::new();
        h.insert("content-type", "text/plain".parse().unwrap());
        h.insert("set-cookie", "a=b".parse().unwrap());
        let v = answer(StatusCode::OK, &h, b"hi");
        assert_eq!(v["status"], 200);
        assert_eq!(v["headers"], json!({"content-type": "text/plain"}));
        assert_eq!(v["bodyBase64"], "aGk=");
    }
}
