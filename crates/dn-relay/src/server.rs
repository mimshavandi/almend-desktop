//! The Relay's HTTP API (ADR-0016 §2), over the rules in this crate. Run it behind a reverse
//! proxy that ends TLS (Caddy); it speaks plain HTTP on a loopback port.
//!
//! | Request | What it does | Signed by |
//! |---|---|---|
//! | `PUT /v1/mailboxes/{id}` | create: JSON `{kind, ttl, expires_at, ed25519, x25519}`; the signed body is [`create_body`] | the owner |
//! | `POST /v1/mailboxes/{id}/messages` | deliver: the body is the sealed message; restricted mailboxes also need `X-Relay-Grant` | the sender, if restricted |
//! | `GET /v1/mailboxes/{id}/messages?wait=N` | fetch (long poll, N ≤ 25 seconds) | the owner |
//! | `POST /v1/mailboxes/{id}/ack` | JSON `{ids: [..]}`; the signed body is the ids, 16 bytes each, joined | the owner |
//! | `GET /v1/mailboxes/{id}/stats` | message and byte counts, and whether it refuses deliveries | the owner |
//! | `DELETE /v1/mailboxes/{id}` | close and delete everything in it | the owner |
//!
//! `{id}` is the mailbox id in base64url. The signature goes in `X-Relay-Sig`
//! ([`SignedRequest::to_header`]). Requests and answers carry no cookies and no accounts. The
//! server logs nothing about requests.

use crate::guard::{Admitted, Guard};
use crate::limits::{Kind, Limits};
use crate::request::{DeliveryGrant, Op, SignedRequest};
use crate::store::{Caps, MessageId, NewMailbox, Sender, Store, create_body};
use crate::{RelayError, Result};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use dn_sync::PublicIdentity;
use dn_sync::b64;
use dn_sync::pairing::MailboxId;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_WAIT_SECS: u64 = 25;
/// A request body that isn't in by now is dropped.
const BODY_SECS: u64 = 10;
/// The JSON of a Create, and of an acknowledgement (1,000 ids).
const CREATE_JSON_MAX: usize = 4 * 1024;
const ACK_JSON_MAX: usize = 64 * 1024;
const POLL: Duration = Duration::from_millis(500);
const PURGE_EVERY: Duration = Duration::from_secs(60);

pub struct Config {
    pub db: PathBuf,
    pub listen: SocketAddr,
    pub limits: Limits,
    /// A request from this machine (the reverse proxy) names the sender in `X-Forwarded-For`.
    pub behind_proxy: bool,
}

impl Config {
    pub fn new(db: PathBuf, listen: SocketAddr, behind_proxy: bool) -> Self {
        Self {
            db,
            listen,
            limits: Limits::default(),
            behind_proxy,
        }
    }
}

struct Inner {
    conn: Connection,
    guard: Guard,
}

pub struct AppState {
    inner: Mutex<Inner>,
    limits: Limits,
    behind_proxy: bool,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl AppState {
    pub fn new(
        conn: Connection,
        limits: Limits,
        behind_proxy: bool,
        clock: Box<dyn Fn() -> u64 + Send + Sync>,
    ) -> Result<Arc<Self>> {
        let guard = Guard::new(&limits, clock())?;
        Ok(Arc::new(Self {
            inner: Mutex::new(Inner { conn, guard }),
            limits,
            behind_proxy,
            clock,
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Opens the database, serves until Ctrl-C or SIGTERM, and purges expired data each minute.
pub async fn run(config: Config) -> std::io::Result<()> {
    let to_io = |e: &dyn std::fmt::Display| std::io::Error::other(e.to_string());
    let mut conn = Connection::open(&config.db).map_err(|e| to_io(&e))?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| to_io(&e))?;
    dn_store::migrate::run_migrations(&mut conn, &[crate::migration_set()])
        .map_err(|e| to_io(&e))?;
    let state = AppState::new(conn, config.limits, config.behind_proxy, Box::new(unix_now))
        .map_err(|e| to_io(&e))?;
    let listener = tokio::net::TcpListener::bind(config.listen).await?;
    let purger = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(PURGE_EVERY);
        loop {
            tick.tick().await;
            let now = (purger.clock)();
            let g = purger.lock();
            let _ = Store::new(&g.conn, &purger.limits).purge(now);
        }
    });
    serve(listener, state, shutdown()).await
}

/// Ctrl-C, or SIGTERM from the service manager, so SQLite closes cleanly.
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

pub async fn serve(
    listener: tokio::net::TcpListener,
    state: Arc<AppState>,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(stop)
    .await
}

pub fn router(state: Arc<AppState>) -> Router {
    let limit = state.limits.restricted_message_bytes + 4096;
    Router::new()
        .route("/v1/mailboxes/{id}", put(create).delete(close))
        .route("/v1/mailboxes/{id}/messages", post(deliver).get(fetch))
        .route("/v1/mailboxes/{id}/ack", post(ack))
        .route("/v1/mailboxes/{id}/stats", axum::routing::get(stats))
        .layer(DefaultBodyLimit::max(limit))
        .with_state(state)
}

// ---- errors

struct Failure(RelayError);

impl From<RelayError> for Failure {
    fn from(e: RelayError) -> Self {
        Self(e)
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, text) = match &self.0 {
            RelayError::BadSignature
            | RelayError::BadTime
            | RelayError::Replay
            | RelayError::NoGrant
            | RelayError::BadGrant => (StatusCode::UNAUTHORIZED, self.0.to_string()),
            RelayError::NoMailbox => (StatusCode::NOT_FOUND, self.0.to_string()),
            RelayError::Exists => (StatusCode::CONFLICT, self.0.to_string()),
            RelayError::Closed => (StatusCode::GONE, self.0.to_string()),
            RelayError::Full => (StatusCode::INSUFFICIENT_STORAGE, self.0.to_string()),
            RelayError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, self.0.to_string()),
            RelayError::RateLimited => (StatusCode::TOO_MANY_REQUESTS, self.0.to_string()),
            RelayError::Invalid(_) => (StatusCode::BAD_REQUEST, self.0.to_string()),
            // The cause stays on the server.
            RelayError::Storage(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "The Relay had a problem. Try again later.".to_owned(),
            ),
        };
        (status, axum::Json(ErrorBody { error: text })).into_response()
    }
}

type Answer<T> = std::result::Result<T, Failure>;

// ---- helpers

fn mailbox(id: &str) -> Result<MailboxId> {
    MailboxId::from_b64(id).ok_or(RelayError::Invalid("the mailbox id is malformed"))
}

fn sig_header(h: &HeaderMap) -> Result<&str> {
    h.get("x-relay-sig")
        .and_then(|v| v.to_str().ok())
        .ok_or(RelayError::BadSignature)
}

fn sender_address(state: &AppState, peer: SocketAddr, h: &HeaderMap) -> IpAddr {
    let forwarded = h.get("x-forwarded-for").and_then(|v| v.to_str().ok());
    client_ip(state.behind_proxy, peer.ip(), forwarded)
}

/// Who sent the request: the connection's own address, or, from the reverse proxy on this
/// machine, the address it names in `X-Forwarded-For`.
fn client_ip(behind_proxy: bool, peer: IpAddr, forwarded: Option<&str>) -> IpAddr {
    // On a dual-stack listener an IPv4 client arrives as `::ffff:a.b.c.d`.
    let peer = peer.to_canonical();
    if behind_proxy && peer.is_loopback() {
        // Caddy sets this header itself; the last entry is the one the proxy saw.
        forwarded
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse::<IpAddr>().ok())
            .map_or(peer, |ip| ip.to_canonical())
    } else {
        peer
    }
}

/// Counts an owner's request against the sender's address, before anything of it is read
/// (ADR-0016 §5). The store takes this proof and nothing else makes one.
fn admit_owner(
    st: &AppState,
    peer: SocketAddr,
    h: &HeaderMap,
    id: MailboxId,
    create: bool,
) -> Result<Admitted> {
    let address = sender_address(st, peer, h);
    let now = (st.clock)();
    let mut g = st.lock();
    if create {
        g.guard.admit_create(address, id, now)
    } else {
        g.guard.admit(address, id, false, now)
    }
}

/// Reads a request body, up to `max` bytes and within [`BODY_SECS`]. Called only after the
/// request has been counted against its sender, so a trickle of slow bodies isn't free.
async fn read_body(body: Body, max: usize) -> Result<Bytes> {
    match tokio::time::timeout(
        Duration::from_secs(BODY_SECS),
        axum::body::to_bytes(body, max),
    )
    .await
    {
        Ok(Ok(b)) => Ok(b),
        Ok(Err(_)) => Err(RelayError::TooLarge),
        Err(_) => Err(RelayError::Invalid("the request took too long to arrive")),
    }
}

// ---- handlers

#[derive(Deserialize)]
struct CreateBody {
    kind: String,
    ttl: Option<u64>,
    expires_at: Option<u64>,
    #[serde(default)]
    max_message: Option<u64>,
    #[serde(default)]
    max_messages: Option<u64>,
    ed25519: String,
    x25519: String,
}

async fn create(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    h: HeaderMap,
    body: Body,
) -> Answer<StatusCode> {
    let id = mailbox(&id)?;
    let adm = admit_owner(&st, peer, &h, id, true)?;
    let b: CreateBody = serde_json::from_slice(&read_body(body, CREATE_JSON_MAX).await?)
        .map_err(|_| RelayError::Invalid("the request isn't valid JSON"))?;
    let kind = match b.kind.as_str() {
        "open" => Kind::Open,
        "one_message" => Kind::OneMessage,
        "restricted" => Kind::Restricted,
        _ => return Err(RelayError::Invalid("the mailbox kind is unknown").into()),
    };
    let key = |t: &str| {
        b64::decode_array::<32>(t).ok_or(RelayError::Invalid("a public key is malformed"))
    };
    let owner = PublicIdentity {
        ed25519: key(&b.ed25519)?,
        x25519: key(&b.x25519)?,
    };
    let new = NewMailbox {
        caps: Caps {
            max_message: b.max_message,
            max_messages: b.max_messages,
        },
        owner,
        kind,
        ttl: b.ttl,
        expires_at: b.expires_at,
    };
    let req = SignedRequest::from_header(Op::Create, id, sig_header(&h)?, &create_body(&new))?;
    let now = (st.clock)();
    let mut g = st.lock();
    let inner = &mut *g;
    let made = Store::new(&inner.conn, &st.limits).create_signed(
        &req,
        &new,
        now,
        adm,
        &mut inner.guard,
    )?;
    if made != id {
        return Err(RelayError::BadSignature.into());
    }
    Ok(StatusCode::CREATED)
}

async fn deliver(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    h: HeaderMap,
    body: Body,
) -> Answer<StatusCode> {
    let id = mailbox(&id)?;
    let address = sender_address(&st, peer, &h);
    let now = (st.clock)();
    // Count the sender, and learn how big a message this mailbox takes, before reading
    // any of the body.
    let (max, adm) = {
        let mut g = st.lock();
        let inner = &mut *g;
        let store = Store::new(&inner.conn, &st.limits);
        let open = store.is_open(&id, now)?;
        let adm = inner.guard.admit(address, id, open, now)?;
        let max = if open {
            st.limits.open_message_bytes
        } else {
            st.limits.restricted_message_bytes
        };
        (max, adm)
    };
    let body = read_body(body, max).await?;
    let grant = match h.get("x-relay-grant").and_then(|v| v.to_str().ok()) {
        Some(t) => Some(DeliveryGrant::from_text(t)?),
        None => None,
    };
    let req = match (&grant, h.get("x-relay-sig").and_then(|v| v.to_str().ok())) {
        (Some(_), Some(s)) => Some(SignedRequest::from_header(Op::Deliver, id, s, &body)?),
        _ => None,
    };
    let mut g = st.lock();
    let inner = &mut *g;
    let store = Store::new(&inner.conn, &st.limits);
    let sender = match (&grant, &req) {
        (Some(grant), Some(request)) => Sender::Granted { grant, request },
        _ => Sender::Anyone,
    };
    store.deliver(&id, &body, sender, now, adm, &mut inner.guard)?;
    Ok(StatusCode::CREATED)
}

#[derive(Serialize)]
struct MessageOut {
    id: String,
    body: String,
    arrived_at: u64,
}

#[derive(Serialize)]
struct Messages {
    messages: Vec<MessageOut>,
    /// More are waiting: acknowledge these and fetch again.
    more: bool,
}

/// The most message bytes one fetch answer holds, so a mailbox of any size can be read in
/// pages (the first message always comes, whatever its size).
pub const FETCH_BUDGET: usize = 4 * 1024 * 1024;

/// The messages that fit one answer, and whether any are left.
fn page(found: Vec<crate::store::Message>) -> (Vec<crate::store::Message>, bool) {
    let mut used = 0usize;
    let mut out = Vec::new();
    let mut rest = found.into_iter();
    let mut more = false;
    for m in rest.by_ref() {
        if !out.is_empty()
            && (used + m.body.len() > FETCH_BUDGET || out.len() >= crate::store::MAX_ACK_IDS)
        {
            more = true;
            break;
        }
        used += m.body.len();
        out.push(m);
    }
    (out, more)
}

#[derive(Deserialize)]
struct WaitQuery {
    wait: Option<u64>,
}

async fn fetch(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    Query(q): Query<WaitQuery>,
    h: HeaderMap,
) -> Answer<axum::Json<Messages>> {
    let id = mailbox(&id)?;
    let req = SignedRequest::from_header(Op::Fetch, id, sig_header(&h)?, b"")?;
    let wait = Duration::from_secs(q.wait.unwrap_or(0).min(MAX_WAIT_SECS));
    let started = tokio::time::Instant::now();
    let adm = admit_owner(&st, peer, &h, id, false)?;
    let ticket = {
        let now = (st.clock)();
        let mut g = st.lock();
        let inner = &mut *g;
        Store::new(&inner.conn, &st.limits).authorize_fetch(&req, now, adm, &mut inner.guard)?
    };
    loop {
        let now = (st.clock)();
        let found = {
            let g = st.lock();
            Store::new(&g.conn, &st.limits).fetch_ticket(&ticket, now)?
        };
        if !found.is_empty() || started.elapsed() >= wait {
            let (found, more) = page(found);
            return Ok(axum::Json(Messages {
                more,
                messages: found
                    .into_iter()
                    .map(|m| MessageOut {
                        id: b64::encode(&m.id),
                        body: b64::encode(&m.body),
                        arrived_at: m.arrived_at,
                    })
                    .collect(),
            }));
        }
        tokio::time::sleep(POLL).await;
    }
}

#[derive(Deserialize)]
struct AckBody {
    ids: Vec<String>,
}

#[derive(Serialize)]
struct Acked {
    deleted: usize,
}

async fn ack(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    h: HeaderMap,
    body: Body,
) -> Answer<axum::Json<Acked>> {
    let id = mailbox(&id)?;
    let adm = admit_owner(&st, peer, &h, id, false)?;
    let b: AckBody = serde_json::from_slice(&read_body(body, ACK_JSON_MAX).await?)
        .map_err(|_| RelayError::Invalid("the request isn't valid JSON"))?;
    let ids: Vec<MessageId> = b
        .ids
        .iter()
        .map(|t| b64::decode_array::<16>(t).ok_or(RelayError::Invalid("a message id is malformed")))
        .collect::<Result<_>>()?;
    let req = SignedRequest::from_header(Op::Ack, id, sig_header(&h)?, &ids.concat())?;
    let now = (st.clock)();
    let mut g = st.lock();
    let inner = &mut *g;
    let deleted =
        Store::new(&inner.conn, &st.limits).ack_signed(&req, &ids, now, adm, &mut inner.guard)?;
    Ok(axum::Json(Acked { deleted }))
}

#[derive(Serialize)]
struct StatsOut {
    messages: u64,
    bytes: u64,
    refusing: bool,
}

async fn stats(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    h: HeaderMap,
) -> Answer<axum::Json<StatsOut>> {
    let id = mailbox(&id)?;
    let req = SignedRequest::from_header(Op::Stats, id, sig_header(&h)?, b"")?;
    let adm = admit_owner(&st, peer, &h, id, false)?;
    let now = (st.clock)();
    let mut g = st.lock();
    let inner = &mut *g;
    let s = Store::new(&inner.conn, &st.limits).stats_signed(&req, now, adm, &mut inner.guard)?;
    Ok(axum::Json(StatsOut {
        messages: s.messages,
        bytes: s.bytes,
        refusing: s.refusing,
    }))
}

async fn close(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(id): Path<String>,
    h: HeaderMap,
) -> Answer<StatusCode> {
    let id = mailbox(&id)?;
    let req = SignedRequest::from_header(Op::Close, id, sig_header(&h)?, b"")?;
    let adm = admit_owner(&st, peer, &h, id, false)?;
    let now = (st.clock)();
    let mut g = st.lock();
    let inner = &mut *g;
    Store::new(&inner.conn, &st.limits).close_signed(&req, now, adm, &mut inner.guard)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_page_never_holds_more_messages_than_one_ack_takes() {
        let tiny: Vec<crate::store::Message> = (0..10_000u32)
            .map(|n| {
                let mut id = [0u8; 16];
                id[..4].copy_from_slice(&n.to_be_bytes());
                crate::store::Message {
                    id,
                    body: vec![1],
                    arrived_at: 0,
                }
            })
            .collect();
        let (first, more) = super::page(tiny);
        assert_eq!(first.len(), crate::store::MAX_ACK_IDS);
        assert!(more);
    }

    use super::*;

    fn ip(t: &str) -> IpAddr {
        t.parse().unwrap()
    }

    #[test]
    fn the_proxy_header_is_read_only_from_this_machine_in_either_notation() {
        for local in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
            assert_eq!(
                client_ip(true, ip(local), Some("1.1.1.1, 203.0.113.9")),
                ip("203.0.113.9"),
                "{local}"
            );
        }
        // From anywhere else it means nothing; and a mapped address in it is unmapped.
        assert_eq!(
            client_ip(true, ip("198.51.100.5"), Some("203.0.113.9")),
            ip("198.51.100.5")
        );
        assert_eq!(
            client_ip(true, ip("::1"), Some("::ffff:203.0.113.9")),
            ip("203.0.113.9")
        );
        assert_eq!(
            client_ip(false, ip("::1"), Some("203.0.113.9")),
            ip("::1"),
            "without a proxy the header is ignored"
        );
    }
}
