//! The egress proxy for sandboxed stdio MCP servers (ADR-0021 Amendment A3, #515).
//!
//! A sandboxed server has no direct network. It reaches the internet only through this
//! proxy, which the app runs on loopback (one per server), and only for the server's
//! allow-list:
//! - `CONNECT host:port` is the only request accepted, and the pair must be on the list:
//!   exact `host:port`, or `*.domain:port` when a vendor needs it. IP literals are never on
//!   the list;
//! - the proxy resolves the name itself and refuses loopback, private, link-local (the
//!   cloud metadata address included), carrier-grade NAT, unique-local and multicast
//!   addresses, so an allowed name can't lead into the home network (DNS rebinding);
//! - every refusal is counted and kept in a short log, so a pin that needs a new host is
//!   noticed in review rather than failing silently.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The longest request head the proxy reads (the `CONNECT` line and its headers).
const MAX_HEAD: usize = 8 * 1024;
/// How long a client has to send its request head, and the proxy to reach the host.
const TIMEOUT: Duration = Duration::from_secs(10);
/// How many refusals the log keeps.
const LOG_KEEP: usize = 100;

/// One entry of an allow-list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Host {
    Exact(String),
    /// `*.example.com`: any name under `example.com`, not `example.com` itself.
    Under(String),
}

/// The hosts a server may reach (`host:port` pairs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AllowList(Vec<(Host, u16)>);

/// Why an allow-list entry was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AllowError {
    #[error("`{0}` needs a port, like `api.example.com:443`")]
    NoPort(String),
    #[error("`{0}` is an address; the allow-list takes host names only")]
    Address(String),
    #[error("`{0}` isn't a host name this list accepts")]
    BadHost(String),
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.contains('.')
        && name.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

impl AllowList {
    /// Parses `host:port` entries (a leading `*.` for a vendor domain).
    pub fn parse(entries: &[String]) -> Result<Self, AllowError> {
        let mut v = Vec::new();
        for e in entries {
            let (host, port) = e
                .rsplit_once(':')
                .ok_or_else(|| AllowError::NoPort(e.clone()))?;
            let port: u16 = port
                .parse()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| AllowError::NoPort(e.clone()))?;
            let host = host.to_ascii_lowercase();
            if host.parse::<IpAddr>().is_ok() || host.starts_with('[') {
                return Err(AllowError::Address(e.clone()));
            }
            let entry = match host.strip_prefix("*.") {
                Some(rest) if valid_name(rest) => Host::Under(rest.to_owned()),
                None if valid_name(&host) => Host::Exact(host),
                _ => return Err(AllowError::BadHost(e.clone())),
            };
            v.push((entry, port));
        }
        Ok(Self(v))
    }

    /// Whether `host:port` is on the list (names compared without case).
    pub fn allows(&self, host: &str, port: u16) -> bool {
        let host = host.to_ascii_lowercase();
        let host = host.strip_suffix('.').unwrap_or(&host);
        if host.parse::<IpAddr>().is_ok() {
            return false;
        }
        self.0.iter().any(|(h, p)| {
            *p == port
                && match h {
                    Host::Exact(n) => n == host,
                    Host::Under(d) => host
                        .strip_suffix(d.as_str())
                        .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1),
                }
        })
    }
}

/// Whether the proxy may connect to `ip`: only public unicast addresses.
pub fn is_public(ip: IpAddr) -> bool {
    dn_netguard::check_public(ip).is_ok()
}

/// A refused connection, for the server's row and its log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The `host:port` asked for, or the method of a request that wasn't `CONNECT`.
    pub target: String,
    pub reason: &'static str,
}

/// Turns a host and port into addresses (the system resolver in the app).
pub type Resolver = Arc<
    dyn Fn(String, u16) -> Pin<Box<dyn Future<Output = io::Result<Vec<SocketAddr>>> + Send>>
        + Send
        + Sync,
>;

/// The system resolver.
pub fn system_resolver() -> Resolver {
    Arc::new(|host, port| {
        Box::pin(async move { Ok(tokio::net::lookup_host((host, port)).await?.collect()) })
    })
}

/// Which addresses the proxy may connect to ([`is_public`] in the app).
pub type AddressPolicy = fn(IpAddr) -> bool;

struct Shared {
    allow: AllowList,
    resolve: Resolver,
    may_connect: AddressPolicy,
    refused: AtomicU64,
    log: Mutex<VecDeque<Refusal>>,
}

impl Shared {
    fn refuse(&self, target: String, reason: &'static str) {
        self.refused.fetch_add(1, Ordering::Relaxed);
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        if log.len() == LOG_KEEP {
            log.pop_front();
        }
        log.push_back(Refusal { target, reason });
    }
}

/// A running proxy. Dropping it stops it, and open tunnels close.
pub struct EgressProxy {
    addr: SocketAddr,
    shared: Arc<Shared>,
    task: tokio::task::JoinHandle<()>,
    /// Listeners handed over from a server's network namespace (Linux, [`EgressProxy::attach`]).
    attached: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.task.abort();
        for t in self
            .attached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
        {
            t.abort();
        }
    }
}

/// Accepts on `listener` until aborted; every connection gets the same checks.
fn accept_loop(listener: TcpListener, s: Arc<Shared>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tunnels = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((conn, _)) = accepted else { continue };
                    tunnels.spawn(serve(conn, Arc::clone(&s)));
                }
                Some(_) = tunnels.join_next(), if !tunnels.is_empty() => {}
            }
        }
    })
}

impl EgressProxy {
    /// Starts a proxy on `127.0.0.1` (a free port) for `allow`, resolving with the system
    /// resolver and connecting to public addresses only.
    pub async fn start(allow: AllowList) -> io::Result<Self> {
        Self::start_with(allow, system_resolver(), is_public).await
    }

    /// [`EgressProxy::start`] with another resolver and address policy (tests).
    pub async fn start_with(
        allow: AllowList,
        resolve: Resolver,
        may_connect: AddressPolicy,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            allow,
            resolve,
            may_connect,
            refused: AtomicU64::new(0),
            log: Mutex::new(VecDeque::new()),
        });
        let task = accept_loop(listener, Arc::clone(&shared));
        Ok(Self {
            addr,
            shared,
            task,
            attached: Mutex::new(Vec::new()),
        })
    }

    /// Serves another listener with the same allow-list, address checks and refusal log: on
    /// Linux, the one a server's launcher bound inside the server's network namespace and
    /// handed over ([`crate::NetHandoff::receive`] checks it first). It's served until the
    /// proxy is dropped.
    pub fn attach(&self, listener: std::net::TcpListener) -> io::Result<()> {
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let t = accept_loop(listener, Arc::clone(&self.shared));
        self.attached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(t);
        Ok(())
    }

    /// Where the server connects (`HTTPS_PROXY=http://<addr>`).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// How many connections were refused.
    pub fn refused(&self) -> u64 {
        self.shared.refused.load(Ordering::Relaxed)
    }

    /// The latest refusals, oldest first.
    pub fn refusals(&self) -> Vec<Refusal> {
        let log = self.shared.log.lock().unwrap_or_else(|p| p.into_inner());
        log.iter().cloned().collect()
    }
}

async fn reply(conn: &mut TcpStream, status: &str) {
    let _ = conn
        .write_all(
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await;
}

/// The request head (up to the blank line) and any bytes after it.
async fn read_head(conn: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(end + 4);
            return String::from_utf8(buf).ok().map(|h| (h, rest));
        }
        if buf.len() >= MAX_HEAD {
            return None;
        }
        let n = conn.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

/// `CONNECT host:port HTTP/1.x` → (host, port).
fn connect_target(head: &str) -> Option<(String, u16)> {
    let line = head.lines().next()?;
    let mut parts = line.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "CONNECT" || !version.starts_with("HTTP/1.") || parts.next().is_some() {
        return None;
    }
    let (host, port) = target.rsplit_once(':')?;
    Some((host.to_owned(), port.parse().ok()?))
}

async fn serve(mut conn: TcpStream, s: Arc<Shared>) {
    let Ok(Some((head, early))) = tokio::time::timeout(TIMEOUT, read_head(&mut conn)).await else {
        s.refuse("(no request)".into(), "no complete request");
        return reply(&mut conn, "400 Bad Request").await;
    };
    let Some((host, port)) = connect_target(&head) else {
        // The method only: the rest of the line can hold a token in its query string.
        let method: String = head
            .split(' ')
            .next()
            .unwrap_or("")
            .chars()
            .filter(char::is_ascii_alphabetic)
            .take(16)
            .collect();
        s.refuse(format!("{method} request"), "only CONNECT is allowed");
        return reply(&mut conn, "405 Method Not Allowed").await;
    };
    let target = format!("{host}:{port}");
    if !s.allow.allows(&host, port) {
        s.refuse(target, "not on the allow-list");
        return reply(&mut conn, "403 Forbidden").await;
    }
    let addrs = match tokio::time::timeout(TIMEOUT, (s.resolve)(host.clone(), port)).await {
        Ok(Ok(a)) => a,
        _ => {
            s.refuse(target, "the name didn't resolve");
            return reply(&mut conn, "502 Bad Gateway").await;
        }
    };
    let allowed: Vec<SocketAddr> = addrs
        .into_iter()
        .filter(|a| (s.may_connect)(a.ip()))
        .collect();
    if allowed.is_empty() {
        s.refuse(target, "the name resolves to a private or local address");
        return reply(&mut conn, "403 Forbidden").await;
    }
    let mut upstream = None;
    for a in allowed {
        if let Ok(Ok(u)) = tokio::time::timeout(TIMEOUT, TcpStream::connect(a)).await {
            upstream = Some(u);
            break;
        }
    }
    let Some(mut upstream) = upstream else {
        s.refuse(target, "the host didn't answer");
        return reply(&mut conn, "502 Bad Gateway").await;
    };
    if conn
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    if !early.is_empty() && upstream.write_all(&early).await.is_err() {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut conn, &mut upstream).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(v: &[&str]) -> AllowList {
        AllowList::parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn the_allow_list_takes_names_and_ports_only() {
        let l = list(&["graph.microsoft.com:443", "*.googleapis.com:443"]);
        assert!(l.allows("graph.microsoft.com", 443));
        assert!(l.allows("GRAPH.microsoft.com.", 443));
        assert!(!l.allows("graph.microsoft.com", 80));
        assert!(!l.allows("evilgraph.microsoft.com", 443));
        assert!(l.allows("gmail.googleapis.com", 443));
        assert!(
            !l.allows("googleapis.com", 443),
            "`*.` doesn't cover the domain itself"
        );
        assert!(!l.allows("evilgoogleapis.com", 443));
        assert!(!l.allows("1.2.3.4", 443));
        for (bad, want) in [
            ("graph.microsoft.com", "port"),
            ("graph.microsoft.com:0", "port"),
            ("1.2.3.4:443", "address"),
            ("[::1]:443", "address"),
            ("localhost:443", "host"),
            ("*:443", "host"),
            ("a..b:443", "host"),
            ("*.com:443", "host"),
        ] {
            let e = AllowList::parse(&[bad.to_owned()]).unwrap_err().to_string();
            assert!(
                e.contains(want) || (want == "host" && e.contains("host name")),
                "{bad}: {e}"
            );
        }
    }

    #[test]
    fn only_public_addresses_are_reachable() {
        for ip in [
            "127.0.0.1",
            "10.0.0.5",
            "172.16.3.4",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
            "64:ff9b::a00:1",
            "198.18.0.1",
            "198.19.255.1",
            "fec0::1",
            "64:ff9b:1::a00:1",
            "2002:c0a8:101::1",
            "2001:0:4136:e378::1",
            "::192.168.1.1",
            "::10.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "140.82.112.3",
            "2606:4700::1111",
            "2001:4860:4860::8888",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    /// A resolver that maps every allowed name to `to`, and a policy that lets the tests reach
    /// a loopback echo server standing in for the internet.
    async fn proxy(allow: &[&str], to: SocketAddr, policy: AddressPolicy) -> EgressProxy {
        let resolve: Resolver = Arc::new(move |_, _| Box::pin(async move { Ok(vec![to]) }));
        EgressProxy::start_with(list(allow), resolve, policy)
            .await
            .unwrap()
    }

    async fn echo() -> SocketAddr {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                tokio::spawn(async move {
                    let (mut r, mut w) = c.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        addr
    }

    async fn ask(p: &EgressProxy, request: &str) -> (String, TcpStream) {
        let mut c = TcpStream::connect(p.addr()).await.unwrap();
        c.write_all(request.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 256];
        let n = c.read(&mut buf).await.unwrap();
        (String::from_utf8_lossy(&buf[..n]).into_owned(), c)
    }

    #[tokio::test]
    async fn an_allowed_host_is_tunnelled() {
        let to = echo().await;
        let p = proxy(&["api.example.com:443"], to, |_| true).await;
        let (status, mut c) = ask(
            &p,
            "CONNECT api.example.com:443 HTTP/1.1\r\nHost: x\r\n\r\n",
        )
        .await;
        assert!(status.starts_with("HTTP/1.1 200"), "{status}");
        c.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        c.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        assert_eq!(p.refused(), 0);
    }

    #[tokio::test]
    async fn everything_else_is_refused_and_logged() {
        let to = echo().await;
        let p = proxy(&["api.example.com:443"], to, |_| true).await;
        let (s, _) = ask(&p, "CONNECT other.example.com:443 HTTP/1.1\r\n\r\n").await;
        assert!(s.starts_with("HTTP/1.1 403"), "{s}");
        let (s, _) = ask(&p, "CONNECT api.example.com:80 HTTP/1.1\r\n\r\n").await;
        assert!(s.starts_with("HTTP/1.1 403"), "{s}");
        let (s, _) = ask(&p, "GET http://api.example.com/ HTTP/1.1\r\n\r\n").await;
        assert!(s.starts_with("HTTP/1.1 405"), "{s}");
        let (s, _) = ask(&p, "CONNECT 93.184.216.34:443 HTTP/1.1\r\n\r\n").await;
        assert!(s.starts_with("HTTP/1.1 403"), "{s}");
        assert_eq!(p.refused(), 4);
        let log = p.refusals();
        assert_eq!(log[0].target, "other.example.com:443");
        assert_eq!(log[0].reason, "not on the allow-list");
        assert_eq!(log[2].reason, "only CONNECT is allowed");
        assert_eq!(
            log[2].target, "GET request",
            "the method only, never the URL"
        );
        // An allowed name that resolves to a local address (DNS rebinding) is refused.
        let rebind = proxy(&["api.example.com:443"], to, is_public).await;
        let (s, _) = ask(&rebind, "CONNECT api.example.com:443 HTTP/1.1\r\n\r\n").await;
        assert!(s.starts_with("HTTP/1.1 403"), "{s}");
        assert_eq!(
            rebind.refusals()[0].reason,
            "the name resolves to a private or local address"
        );
    }
}
