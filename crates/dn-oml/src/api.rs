//! The transport-agnostic API core (OML §4): one HTTP/1.1 exchange in, as method, target,
//! headers and body plus the calling app's authenticated endpoint id; one [`Outcome`] out.
//! The iroh transport (later) and the conformance suite's loopback binding (later, test mode
//! only) both call [`Host::handle`].
//!
//! - Every request starts with the app's grant (OML §2.6): no grant, and the connection is
//!   closed without an answer; an ended grant gets `grant_revoked`, then the connection is
//!   closed.
//! - Served here, needing no inference: `GET /oml/v0/host`, `/oml/v0/grant`,
//!   `/oml/v0/capabilities` and `/v1/models`. They take no query parameters and no body
//!   fields; any is `unsupported_parameter` (OML §4.1).
//! - Every other path of the specification answers a typed "not implemented yet"
//!   ([`ApiError::not_implemented`]) that says what it waits for: the inference queue
//!   (ADR-0032), pairing over the transport, or the consent screen. Nothing is faked.

use crate::error::{ApiError, ErrorType};
use crate::matching::{Fit, FitEstimator, FitRating, HostModel, RunsOn};
use crate::store::{self, Activity, EndpointId, Grant, GrantCapability, Lookup};
use rusqlite::Connection;
use serde_json::{Value, json};

/// The longest request target accepted (path and query).
pub const MAX_TARGET_BYTES: usize = 8 * 1024;
/// The most header bytes accepted (names and values together).
pub const MAX_HEADER_BYTES: usize = 8 * 1024;

/// Result retention for jobs, announced in `GET /oml/v0/host` (ADR-0030 §3: 7 days).
pub const JOB_RESULT_RETENTION_SECONDS: u64 = 7 * 24 * 60 * 60;

/// What this host is, as `GET /oml/v0/host` shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct HostConfig {
    /// The host's name, shown to apps (for example the computer's name).
    pub name: String,
    /// The host's endpoint id. TODO(ADR-0030 §2, phase 2): the OML endpoint key in
    /// `dn-secrets` arrives with the iroh transport; until then the caller supplies it.
    pub host_id: EndpointId,
    /// The largest request body accepted (`max_request_bytes`). [`Host::handle`] checks it
    /// too, but only once the body is in memory: the transport must enforce it while reading,
    /// before buffering a body, and refuse a larger one without reading it all.
    pub max_request_bytes: u64,
}

/// One request, as the transport read it. The transport bounds what it reads: the body to
/// [`HostConfig::max_request_bytes`], the target to [`MAX_TARGET_BYTES`] and the headers to
/// [`MAX_HEADER_BYTES`], before buffering them; [`Host::handle`] refuses larger ones again.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: String,
    /// The request target: the path, with its query if any.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// One response for the transport to write.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    fn json(status: u16, v: &Value) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: v.to_string().into_bytes(),
        }
    }

    fn error(e: &ApiError) -> Self {
        Self::json(e.status, &e.body())
    }
}

/// What the transport does with a request (OML §2.6).
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Write the response.
    Answer(Response),
    /// Write the response, then close the connection (an ended grant).
    AnswerAndClose(Response),
    /// Close the connection at once, without an answer (no grant for this endpoint).
    Close,
}

/// The host side of the API: its configuration, the models it has now, and where fit comes
/// from.
pub struct Host<'a> {
    pub config: &'a HostConfig,
    pub models: &'a [HostModel],
    pub fit: &'a dyn FitEstimator,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Served {
    Host,
    Grant,
    Capabilities,
    Models,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Served(Served, &'static str),
    Pending {
        label: &'static str,
        reason: &'static str,
        message: &'static str,
    },
    WrongMethod(&'static str),
    Unknown,
}

const QUEUE: &str = "needs_inference_queue";
const QUEUE_MSG: &str = "This host does not serve this endpoint yet: it runs on the inference queue, which is not built yet.";
const PAIRING: &str = "needs_pairing_transport";
const PAIRING_MSG: &str =
    "This host does not take pairing requests yet: pairing arrives with its network transport.";
const CONSENT: &str = "needs_consent_screen";
const CONSENT_MSG: &str = "This host cannot take a new manifest yet: changes need the person's consent on a screen that is not built yet.";
const END_GRANT_MSG: &str = "This host cannot end a grant from the app yet: ending one must also cancel the app's queued work, on the inference queue, which is not built yet.";

/// Which route a method and path take.
fn route(method: &str, path: &str) -> Route {
    let pending = |label, reason, message| Route::Pending {
        label,
        reason,
        message,
    };
    let one_segment = |prefix: &str| {
        path.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
    };
    match (method, path) {
        ("GET", "/oml/v0/host") => Route::Served(Served::Host, "GET /oml/v0/host"),
        ("GET", "/oml/v0/grant") => Route::Served(Served::Grant, "GET /oml/v0/grant"),
        ("GET", "/oml/v0/capabilities") => {
            Route::Served(Served::Capabilities, "GET /oml/v0/capabilities")
        }
        ("GET", "/v1/models") => Route::Served(Served::Models, "GET /v1/models"),
        ("DELETE", "/oml/v0/grant") => pending("DELETE /oml/v0/grant", QUEUE, END_GRANT_MSG),
        ("POST", "/oml/v0/grant/manifest") => {
            pending("POST /oml/v0/grant/manifest", CONSENT, CONSENT_MSG)
        }
        ("POST", "/oml/v0/pair") => pending("POST /oml/v0/pair", PAIRING, PAIRING_MSG),
        ("GET" | "DELETE", _) if one_segment("/oml/v0/pair/") => {
            pending("/oml/v0/pair/{pending_id}", PAIRING, PAIRING_MSG)
        }
        ("GET", "/oml/v0/queue") => pending("GET /oml/v0/queue", QUEUE, QUEUE_MSG),
        ("POST", "/v1/chat/completions") => pending("POST /v1/chat/completions", QUEUE, QUEUE_MSG),
        ("POST", "/v1/embeddings") => pending("POST /v1/embeddings", QUEUE, QUEUE_MSG),
        ("POST", "/v1/audio/transcriptions") => {
            pending("POST /v1/audio/transcriptions", QUEUE, QUEUE_MSG)
        }
        ("POST", "/v1/audio/speech") => pending("POST /v1/audio/speech", QUEUE, QUEUE_MSG),
        ("POST", "/v1/images/generations") => {
            pending("POST /v1/images/generations", QUEUE, QUEUE_MSG)
        }
        ("POST", "/v1/images/edits") => pending("POST /v1/images/edits", QUEUE, QUEUE_MSG),
        ("POST" | "GET", "/oml/v0/voices") => pending("/oml/v0/voices", QUEUE, QUEUE_MSG),
        ("DELETE", _) if one_segment("/oml/v0/voices/") => {
            pending("DELETE /oml/v0/voices/{voice_id}", QUEUE, QUEUE_MSG)
        }
        (_, "/oml/v0/jobs") => pending("/oml/v0/jobs", QUEUE, QUEUE_MSG),
        (_, _) if path.starts_with("/oml/v0/jobs/") => {
            pending("/oml/v0/jobs/...", QUEUE, QUEUE_MSG)
        }
        (_, p) => match KNOWN_PATHS.iter().find(|(k, _)| *k == p) {
            Some((_, label)) => Route::WrongMethod(label),
            None => Route::Unknown,
        },
    }
}

/// Paths of the specification with a fixed form, for telling a wrong method from an
/// unknown path.
const KNOWN_PATHS: &[(&str, &str)] = &[
    ("/oml/v0/host", "/oml/v0/host"),
    ("/oml/v0/grant", "/oml/v0/grant"),
    ("/oml/v0/grant/manifest", "/oml/v0/grant/manifest"),
    ("/oml/v0/capabilities", "/oml/v0/capabilities"),
    ("/v1/models", "/v1/models"),
    ("/oml/v0/pair", "/oml/v0/pair"),
    ("/oml/v0/queue", "/oml/v0/queue"),
    ("/v1/chat/completions", "/v1/chat/completions"),
    ("/v1/embeddings", "/v1/embeddings"),
    ("/v1/audio/transcriptions", "/v1/audio/transcriptions"),
    ("/v1/audio/speech", "/v1/audio/speech"),
    ("/v1/images/generations", "/v1/images/generations"),
    ("/v1/images/edits", "/v1/images/edits"),
    ("/oml/v0/voices", "/oml/v0/voices"),
];

fn internal() -> ApiError {
    ApiError::new(
        ErrorType::Internal,
        "The host failed to answer this request.",
    )
}

impl Host<'_> {
    /// Answers one request from the app with endpoint id `app` at time `now_ms`.
    pub fn handle(
        &self,
        conn: &Connection,
        app: &EndpointId,
        req: &Request,
        now_ms: i64,
    ) -> Outcome {
        // TODO(phase 2, OML §2.6): `POST /oml/v0/pair` and `/oml/v0/pair/{pending_id}` are
        // served to endpoints without a grant while an offer or pending request exists for
        // them, so they must be routed before this grant lookup.
        let grant = match store::lookup(conn, app, now_ms) {
            Ok(Lookup::Live(g)) => g,
            Ok(Lookup::Ended { .. }) => {
                return Outcome::AnswerAndClose(Response::error(&ApiError::new(
                    ErrorType::GrantRevoked,
                    "This app's grant has ended. Pair again with a fresh offer.",
                )));
            }
            Ok(Lookup::Unknown) => return Outcome::Close,
            Err(_) => return Outcome::Answer(Response::error(&internal())),
        };
        let (label, response) = match self.answer(&grant, req) {
            Ok((label, status, body)) => (label, Response::json(status, &body)),
            Err((label, e)) => (label, Response::error(&e)),
        };
        let activity = Activity {
            grant_id: grant.id.clone(),
            at: now_ms,
            endpoint: label.to_string(),
            status: response.status,
            capability_id: None,
            model_id: None,
            request_bytes: req.body.len() as u64,
            response_bytes: response.body.len() as u64,
        };
        // A request that can't be recorded fails visibly rather than going unrecorded.
        match store::record_activity(conn, &activity) {
            Ok(_) => Outcome::Answer(response),
            Err(_) => Outcome::Answer(Response::error(&internal())),
        }
    }

    fn answer(
        &self,
        grant: &Grant,
        req: &Request,
    ) -> Result<(&'static str, u16, Value), (&'static str, ApiError)> {
        const UNROUTED: &str = "unknown";
        let header_bytes: usize = req.headers.iter().map(|(k, v)| k.len() + v.len()).sum();
        if req.target.len() > MAX_TARGET_BYTES || header_bytes > MAX_HEADER_BYTES {
            return Err((
                UNROUTED,
                ApiError::new(
                    ErrorType::InvalidRequest,
                    "The request target or headers are over this host's size limit.",
                ),
            ));
        }
        self.check_host_header(req).map_err(|e| (UNROUTED, e))?;
        if req.body.len() as u64 > self.config.max_request_bytes {
            let mut e = ApiError::new(
                ErrorType::PayloadTooLarge,
                "The request is over this host's size limit.",
            );
            e.oml
                .insert("max_bytes".into(), json!(self.config.max_request_bytes));
            return Err((UNROUTED, e));
        }
        let (path, query) = match req.target.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (req.target.as_str(), None),
        };
        match route(&req.method, path) {
            Route::Served(which, label) => {
                no_parameters(query, &req.body).map_err(|e| (label, e))?;
                let body = match which {
                    Served::Host => self.host_info(),
                    Served::Grant => self.grant_body(grant).map_err(|e| (label, e))?,
                    Served::Capabilities => self.capabilities(grant),
                    Served::Models => self.models_list(grant),
                };
                Ok((label, 200, body))
            }
            Route::Pending {
                label,
                reason,
                message,
            } => Err((label, ApiError::not_implemented(reason, message))),
            Route::WrongMethod(label) => {
                let mut e = ApiError::new(
                    ErrorType::InvalidRequest,
                    format!("{} is not a method of {label}.", req.method),
                );
                e.status = 405;
                e.code = "method_not_allowed".into();
                Err((label, e))
            }
            Route::Unknown => {
                let mut e =
                    ApiError::new(ErrorType::InvalidRequest, "This host has no such endpoint.");
                e.status = 404;
                e.code = "unknown_path".into();
                Err((UNROUTED, e))
            }
        }
    }

    /// `Host` must be the host's endpoint id (OML §2.6).
    fn check_host_header(&self, req: &Request) -> Result<(), ApiError> {
        let want = self.config.host_id.to_string();
        let hosts: Vec<&str> = req
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.trim())
            .collect();
        match hosts.as_slice() {
            [h] if h.eq_ignore_ascii_case(&want) => Ok(()),
            _ => Err(ApiError::new(
                ErrorType::InvalidRequest,
                "The Host header must be this host's endpoint id.",
            )
            .with_param("Host")),
        }
    }

    fn host_info(&self) -> Value {
        // `profiles` lists what this host implements in full (OML §7.1). Core needs pairing
        // and the queue, so none is claimed yet. `long_jobs_paused_reason` is left out:
        // there are no long jobs to pause.
        json!({
            "name": self.config.name,
            "implementation": { "name": "Almend", "version": env!("CARGO_PKG_VERSION") },
            "versions": ["0.1"],
            "profiles": [],
            "relay": null,
            "max_request_bytes": self.config.max_request_bytes,
            "job_result_retention_seconds": JOB_RESULT_RETENTION_SECONDS,
        })
    }

    fn grant_body(&self, g: &Grant) -> Result<Value, ApiError> {
        let time = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms)
                .map(|t| t.to_string())
                .map_err(|_| internal())
        };
        let caps: Vec<Value> = g
            .capabilities
            .iter()
            .map(|c| json!({ "id": c.id, "type": c.kind, "models": c.models }))
            .collect();
        Ok(json!({
            "grant_id": g.id,
            "app_id": g.app.to_string(),
            "host_id": self.config.host_id.to_string(),
            "manifest_digest": g.manifest_digest,
            "capabilities": caps,
            "limits": serde_json::to_value(&g.limits).map_err(|_| internal())?,
            "created_at": time(g.created_at)?,
            "expires_at": g.expires_at.map(time).transpose()?,
            "pending_manifest": null,
        }))
    }

    /// The bound models of capability `c` that may be offered now, with their fit, and
    /// whether any bound model is still on the host at all.
    ///
    /// Fit and `runs_on` are checked again on every request, not only when the grant was
    /// made: a bound model that is now `too_large` is dropped (OML §3.5), and so is one that
    /// now runs elsewhere unless the capability's manifest sets `allow_remote: true` (OML
    /// §3.3). A bound model the person removed is simply not there. `/oml/v0/capabilities`
    /// and `/v1/models` both list only what this returns.
    fn usable(&self, g: &Grant, c: &GrantCapability) -> (bool, Vec<(&HostModel, Fit)>) {
        let allow_remote = g
            .manifest
            .capabilities
            .iter()
            .find(|m| m.id == c.id)
            .and_then(|m| m.constraints.get("allow_remote"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let present: Vec<&HostModel> = c
            .models
            .iter()
            .filter_map(|id| self.models.iter().find(|m| &m.id == id))
            .collect();
        let usable = present
            .iter()
            .filter(|m| m.runs_on == RunsOn::ThisComputer || allow_remote)
            .map(|m| (*m, self.fit.fit(m)))
            .filter(|(_, f)| f.rating != FitRating::TooLarge)
            .collect();
        (!present.is_empty(), usable)
    }

    fn capabilities(&self, g: &Grant) -> Value {
        let caps: Vec<Value> = g
            .capabilities
            .iter()
            .map(|c| {
                let (present, usable) = self.usable(g, c);
                let models: Vec<Value> = usable
                    .into_iter()
                    .map(|(m, fit)| {
                        let mut v = json!({
                            "id": m.id,
                            "name": m.name,
                            "runs_on": m.runs_on,
                            "loaded": m.loaded,
                            "fit": fit,
                        });
                        if let Some(l) = &m.languages {
                            v["languages"] = json!(l);
                        }
                        if let Some(n) = m.context_tokens {
                            v["context_tokens"] = json!(n);
                        }
                        v
                    })
                    .collect();
                // `missing`: no bound model is on the host any more (or none was bound).
                // `unavailable`: bound models are here, but none may be offered now (too
                // large, or remote without `allow_remote`); they are not listed (OML §4.2).
                // `busy` needs the queue's wait estimate; `host_link` needs the add-model
                // link's `capability` parameter (ADR-0030 action item 6). Neither exists yet.
                let status = match (present, models.is_empty()) {
                    (false, _) => "missing",
                    (true, true) => "unavailable",
                    (true, false) => "ready",
                };
                json!({ "id": c.id, "type": c.kind, "models": models, "status": status })
            })
            .collect();
        json!({ "capabilities": caps })
    }

    fn models_list(&self, g: &Grant) -> Value {
        let mut ids: Vec<&str> = Vec::new();
        for c in &g.capabilities {
            for (m, _) in self.usable(g, c).1 {
                if !ids.contains(&m.id.as_str()) {
                    ids.push(&m.id);
                }
            }
        }
        let data: Vec<Value> = ids
            .into_iter()
            .map(|id| json!({ "id": id, "object": "model" }))
            .collect();
        json!({ "object": "list", "data": data })
    }
}

/// These endpoints take no query parameters and no body fields (OML §4.1).
fn no_parameters(query: Option<&str>, body: &[u8]) -> Result<(), ApiError> {
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        let name = q.split('&').next().unwrap_or_default();
        let name = name.split('=').next().unwrap_or_default();
        return Err(ApiError::unsupported_parameter(name));
    }
    if body.is_empty() {
        return Ok(());
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(m)) => match m.keys().next() {
            Some(k) => Err(ApiError::unsupported_parameter(k)),
            None => Ok(()),
        },
        _ => Err(ApiError::new(
            ErrorType::InvalidRequest,
            "This endpoint takes no request body.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matching::tests::{StubFit, chat_model, embed_model};
    use crate::store::tests::{app, db, grant};
    use std::collections::HashMap;

    const HOST: EndpointId = host_id();

    const fn host_id() -> EndpointId {
        // Not a real key; the transport supplies the real one in phase 2.
        EndpointId::from_bytes([7; 32])
    }

    fn config() -> HostConfig {
        HostConfig {
            name: "Studio Mac".into(),
            host_id: HOST,
            max_request_bytes: 1024,
        }
    }

    fn get(target: &str) -> Request {
        req("GET", target, b"")
    }

    fn req(method: &str, target: &str, body: &[u8]) -> Request {
        Request {
            method: method.into(),
            target: target.into(),
            headers: vec![("Host".into(), HOST.to_string())],
            body: body.to_vec(),
        }
    }

    fn body(r: &Response) -> Value {
        serde_json::from_slice(&r.body).unwrap()
    }

    fn answer(o: Outcome) -> Response {
        match o {
            Outcome::Answer(r) => r,
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    struct Fixture {
        conn: Connection,
        config: HostConfig,
        models: Vec<HostModel>,
        fit: StubFit,
    }

    impl Fixture {
        fn new() -> Self {
            let conn = db();
            grant(&conn, app(1), 1_000, None);
            Self {
                conn,
                config: config(),
                models: vec![chat_model("llama"), embed_model("nomic")],
                fit: StubFit(HashMap::new()),
            }
        }

        fn send(&self, r: &Request) -> Outcome {
            self.send_as(app(1), r)
        }

        fn send_as(&self, a: EndpointId, r: &Request) -> Outcome {
            let host = Host {
                config: &self.config,
                models: &self.models,
                fit: &self.fit,
            };
            host.handle(&self.conn, &a, r, 2_000)
        }
    }

    #[test]
    fn host_info_follows_the_openapi_shape() {
        let f = Fixture::new();
        let r = answer(f.send(&get("/oml/v0/host")));
        assert_eq!(r.status, 200);
        assert_eq!(
            r.headers,
            [("content-type".to_string(), "application/json".to_string())]
        );
        assert_eq!(
            body(&r),
            json!({
                "name": "Studio Mac",
                "implementation": { "name": "Almend", "version": env!("CARGO_PKG_VERSION") },
                "versions": ["0.1"],
                "profiles": [],
                "relay": null,
                "max_request_bytes": 1024,
                "job_result_retention_seconds": 604800,
            })
        );
    }

    #[test]
    fn grant_follows_the_openapi_shape() {
        let f = Fixture::new();
        let g = match store::lookup(&f.conn, &app(1), 2_000).unwrap() {
            Lookup::Live(g) => g,
            other => panic!("{other:?}"),
        };
        let r = answer(f.send(&get("/oml/v0/grant")));
        assert_eq!(r.status, 200);
        assert_eq!(
            body(&r),
            json!({
                "grant_id": g.id,
                "app_id": "01".repeat(32),
                "host_id": "07".repeat(32),
                "manifest_digest": g.manifest_digest,
                "capabilities": [
                    { "id": "assistant", "type": "chat", "models": ["llama"] },
                    { "id": "search", "type": "embeddings", "models": [] },
                ],
                "limits": {
                    "requests_per_minute": 60,
                    "max_concurrent_requests": 2,
                    "max_queued_jobs": 4,
                    "max_job_segments": 500,
                    "max_job_hours": 2.5,
                    "long_jobs_window": "idle_only",
                    "run_on_battery": false,
                },
                "created_at": "1970-01-01T00:00:01Z",
                "expires_at": null,
                "pending_manifest": null,
            })
        );
    }

    #[test]
    fn capabilities_list_bound_models_with_fit_and_status() {
        let mut f = Fixture::new();
        let r = answer(f.send(&get("/oml/v0/capabilities")));
        assert_eq!(r.status, 200);
        assert_eq!(
            body(&r),
            json!({ "capabilities": [
                { "id": "assistant", "type": "chat", "status": "ready", "models": [{
                    "id": "llama", "name": "LLAMA", "runs_on": "this_computer", "loaded": false,
                    "fit": { "rating": "good", "memory_required_bytes": 1000,
                             "memory_available_bytes": 8000 },
                    "languages": ["en", "de"], "context_tokens": 32768,
                }]},
                { "id": "search", "type": "embeddings", "status": "missing", "models": [] },
            ]})
        );

        // A bound model that no longer fits: unavailable.
        f.fit = StubFit(HashMap::from([("llama", FitRating::TooLarge)]));
        let r = answer(f.send(&get("/oml/v0/capabilities")));
        assert_eq!(body(&r)["capabilities"][0]["status"], "unavailable");

        // A bound model the person removed: missing.
        f.models.clear();
        let r = answer(f.send(&get("/oml/v0/capabilities")));
        assert_eq!(body(&r)["capabilities"][0]["status"], "missing");
        assert_eq!(body(&r)["capabilities"][0]["models"], json!([]));
    }

    fn listed(f: &Fixture) -> (Vec<Value>, Value) {
        let models = body(&answer(f.send(&get("/v1/models"))))["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["id"].clone())
            .collect();
        let caps = body(&answer(f.send(&get("/oml/v0/capabilities"))));
        (models, caps["capabilities"][0].clone())
    }

    #[test]
    fn a_bound_model_that_no_longer_fits_is_not_offered() {
        let mut f = Fixture::new();
        let (models, cap) = listed(&f);
        assert_eq!(models, [json!("llama")]);
        assert_eq!(cap["status"], "ready");

        f.fit = StubFit(HashMap::from([("llama", FitRating::TooLarge)]));
        let (models, cap) = listed(&f);
        assert_eq!(models, Vec::<Value>::new());
        assert_eq!(cap["status"], "unavailable");
        assert_eq!(cap["models"], json!([]));
    }

    #[test]
    fn a_bound_model_that_moved_elsewhere_needs_allow_remote() {
        use crate::manifest::parse_manifest;
        use crate::manifest::tests::pocket_notes;
        use crate::matching::RunsOn;
        use crate::store::tests::limits;
        use crate::store::{Binding, NewGrant, create_grant};

        // Pocket Notes as is: no `allow_remote`.
        let mut f = Fixture::new();
        f.models[0].runs_on = RunsOn::Elsewhere;
        let (models, cap) = listed(&f);
        assert_eq!(models, Vec::<Value>::new());
        assert_eq!(cap["status"], "unavailable");

        // With `allow_remote: true`, the same model is offered, marked as elsewhere.
        let mut v = pocket_notes();
        v["capabilities"][0]["constraints"]["allow_remote"] = json!(true);
        let m = parse_manifest(v.to_string().as_bytes()).unwrap();
        create_grant(
            &f.conn,
            NewGrant {
                app: app(3),
                manifest: &m,
                models: &[chat_model("llama")],
                fit: &f.fit,
                bindings: &[Binding {
                    capability_id: "assistant".into(),
                    models: vec!["llama".into()],
                }],
                limits: limits(),
                expires_at: None,
            },
            1_000,
        )
        .unwrap();
        let see = |path: &str| body(&answer(f.send_as(app(3), &get(path))));
        assert_eq!(see("/v1/models")["data"][0]["id"], "llama");
        let cap = &see("/oml/v0/capabilities")["capabilities"][0];
        assert_eq!(cap["status"], "ready");
        assert_eq!(cap["models"][0]["runs_on"], "elsewhere");
    }

    #[test]
    fn models_lists_only_bound_models_in_the_openai_shape() {
        let mut f = Fixture::new();
        f.models.push(chat_model("unbound"));
        let r = answer(f.send(&get("/v1/models")));
        assert_eq!(r.status, 200);
        assert_eq!(
            body(&r),
            json!({ "object": "list", "data": [ { "id": "llama", "object": "model" } ] })
        );
    }

    #[test]
    fn no_grant_closes_without_an_answer() {
        let f = Fixture::new();
        assert_eq!(f.send_as(app(2), &get("/oml/v0/host")), Outcome::Close);
    }

    #[test]
    fn an_ended_grant_gets_grant_revoked_then_close() {
        let f = Fixture::new();
        store::revoke_for_app(&f.conn, &app(1), 1_800).unwrap();
        for path in ["/oml/v0/host", "/v1/chat/completions", "/nowhere"] {
            let Outcome::AnswerAndClose(r) = f.send(&get(path)) else {
                panic!("expected grant_revoked and close for {path}")
            };
            assert_eq!(r.status, 401);
            assert_eq!(body(&r)["error"]["type"], "grant_revoked");
            assert_eq!(body(&r)["error"]["param"], Value::Null);
        }
    }

    #[test]
    fn unknown_query_parameters_and_body_fields_are_refused() {
        let f = Fixture::new();
        for path in [
            "/oml/v0/host",
            "/oml/v0/grant",
            "/oml/v0/capabilities",
            "/v1/models",
        ] {
            let r = answer(f.send(&get(&format!("{path}?limit=5&x=1"))));
            assert_eq!(r.status, 400, "{path}");
            assert_eq!(body(&r)["error"]["type"], "unsupported_parameter");
            assert_eq!(body(&r)["error"]["param"], "limit");

            let r = answer(f.send(&req("GET", path, br#"{"verbose": true}"#)));
            assert_eq!(body(&r)["error"]["type"], "unsupported_parameter");
            assert_eq!(body(&r)["error"]["param"], "verbose");

            let r = answer(f.send(&req("GET", path, b"hello")));
            assert_eq!(body(&r)["error"]["type"], "invalid_request");

            // An empty query or an empty object asks for nothing.
            assert_eq!(answer(f.send(&get(&format!("{path}?")))).status, 200);
            assert_eq!(answer(f.send(&req("GET", path, b"{}"))).status, 200);
        }
    }

    #[test]
    fn other_spec_paths_say_what_they_wait_for() {
        let f = Fixture::new();
        for (method, path, reason) in [
            ("POST", "/v1/chat/completions", QUEUE),
            ("POST", "/v1/embeddings", QUEUE),
            ("GET", "/oml/v0/queue", QUEUE),
            ("POST", "/v1/audio/transcriptions", QUEUE),
            ("POST", "/v1/audio/speech", QUEUE),
            ("POST", "/v1/images/generations", QUEUE),
            ("POST", "/v1/images/edits", QUEUE),
            ("POST", "/oml/v0/voices", QUEUE),
            ("GET", "/oml/v0/voices", QUEUE),
            ("DELETE", "/oml/v0/voices/v_1", QUEUE),
            ("POST", "/oml/v0/jobs", QUEUE),
            ("GET", "/oml/v0/jobs/job_1/segments/a", QUEUE),
            ("DELETE", "/oml/v0/grant", QUEUE),
            ("POST", "/oml/v0/pair", PAIRING),
            ("GET", "/oml/v0/pair/p_1", PAIRING),
            ("DELETE", "/oml/v0/pair/p_1", PAIRING),
            ("POST", "/oml/v0/grant/manifest", CONSENT),
        ] {
            let r = answer(f.send(&req(method, path, b"{}")));
            assert_eq!(r.status, 501, "{method} {path}");
            let e = &body(&r)["error"];
            assert_eq!(e["type"], "internal");
            assert_eq!(e["code"], "not_implemented");
            assert_eq!(e["oml"]["reason"], reason, "{method} {path}");
            assert!(e["message"].as_str().unwrap().contains("not"));
        }
    }

    #[test]
    fn wrong_methods_and_unknown_paths_are_invalid_requests() {
        let f = Fixture::new();
        let r = answer(f.send(&req("POST", "/oml/v0/host", b"")));
        assert_eq!(r.status, 405);
        assert_eq!(body(&r)["error"]["type"], "invalid_request");
        assert_eq!(body(&r)["error"]["code"], "method_not_allowed");

        for path in ["/v2/models", "/oml/v0/pair/a/b", "/oml/v0/host/"] {
            let r = answer(f.send(&get(path)));
            assert_eq!(r.status, 404, "{path}");
            assert_eq!(body(&r)["error"]["type"], "invalid_request");
            assert_eq!(body(&r)["error"]["code"], "unknown_path");
        }
    }

    #[test]
    fn the_host_header_must_name_this_host() {
        let f = Fixture::new();
        for headers in [
            vec![],
            vec![("Host".to_string(), "00".repeat(32))],
            vec![
                ("Host".to_string(), HOST.to_string()),
                ("host".to_string(), HOST.to_string()),
            ],
        ] {
            let mut r = get("/oml/v0/host");
            r.headers = headers;
            let r = answer(f.send(&r));
            assert_eq!(r.status, 400);
            assert_eq!(body(&r)["error"]["param"], "Host");
        }
        let mut r = get("/oml/v0/host");
        r.headers = vec![("HOST".into(), HOST.to_string().to_uppercase())];
        assert_eq!(answer(f.send(&r)).status, 200);
    }

    #[test]
    fn oversized_targets_and_headers_are_refused() {
        let f = Fixture::new();
        let long = format!("/oml/v0/host?{}", "a".repeat(MAX_TARGET_BYTES));
        let r = answer(f.send(&get(&long)));
        assert_eq!(r.status, 400);
        assert_eq!(body(&r)["error"]["type"], "invalid_request");

        let mut big = get("/oml/v0/host");
        big.headers
            .push(("x-pad".into(), "b".repeat(MAX_HEADER_BYTES)));
        let r = answer(f.send(&big));
        assert_eq!(r.status, 400);
        assert_eq!(body(&r)["error"]["type"], "invalid_request");
    }

    #[test]
    fn each_app_sees_only_its_own_grant() {
        use crate::manifest::parse_manifest;
        use crate::manifest::tests::POCKET_NOTES;
        use crate::store::tests::limits;
        use crate::store::{Binding, NewGrant, create_grant};

        let mut f = Fixture::new();
        f.models.push(chat_model("mistral"));
        let m = parse_manifest(POCKET_NOTES.as_bytes()).unwrap();
        let other = create_grant(
            &f.conn,
            NewGrant {
                app: app(2),
                manifest: &m,
                models: &f.models,
                fit: &f.fit,
                bindings: &[Binding {
                    capability_id: "assistant".into(),
                    models: vec!["mistral".into()],
                }],
                limits: limits(),
                expires_at: None,
            },
            1_000,
        )
        .unwrap();
        let mine = match store::lookup(&f.conn, &app(1), 2_000).unwrap() {
            Lookup::Live(g) => g,
            o => panic!("{o:?}"),
        };

        let see = |a, path: &str| body(&answer(f.send_as(a, &get(path))));
        assert_eq!(see(app(1), "/oml/v0/grant")["grant_id"], json!(mine.id));
        assert_eq!(see(app(2), "/oml/v0/grant")["grant_id"], json!(other.id));
        assert_eq!(
            see(app(2), "/oml/v0/grant")["app_id"],
            json!(app(2).to_string())
        );
        let models = |a| -> Vec<Value> {
            see(a, "/v1/models")["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["id"].clone())
                .collect()
        };
        assert_eq!(models(app(1)), [json!("llama")]);
        assert_eq!(models(app(2)), [json!("mistral")]);
        let caps = see(app(2), "/oml/v0/capabilities");
        assert_eq!(caps["capabilities"].as_array().unwrap().len(), 1);
        assert_eq!(caps["capabilities"][0]["models"][0]["id"], "mistral");
        assert_eq!(
            see(app(1), "/oml/v0/capabilities")["capabilities"][0]["models"][0]["id"],
            "llama"
        );

        // Revoking one leaves the other live.
        store::revoke_for_app(&f.conn, &app(2), 2_500).unwrap();
        assert!(matches!(
            f.send_as(app(2), &get("/v1/models")),
            Outcome::AnswerAndClose(_)
        ));
        assert_eq!(models(app(1)), [json!("llama")]);
    }

    #[test]
    fn oversized_bodies_are_refused() {
        let f = Fixture::new();
        let r = answer(f.send(&req("POST", "/v1/chat/completions", &[b' '; 1025])));
        assert_eq!(r.status, 413);
        assert_eq!(body(&r)["error"]["type"], "payload_too_large");
        assert_eq!(body(&r)["error"]["oml"]["max_bytes"], 1024);
    }

    #[test]
    fn activity_records_metadata_only() {
        let f = Fixture::new();
        answer(f.send(&get("/oml/v0/host")));
        answer(f.send(&req(
            "POST",
            "/v1/chat/completions",
            br#"{"secret":"prompt"}"#,
        )));
        answer(f.send(&get("/private/notes?q=secret")));
        let Lookup::Live(g) = store::lookup(&f.conn, &app(1), 2_000).unwrap() else {
            panic!()
        };
        let a = store::list_activity(&f.conn, &g.id).unwrap();
        let seen: Vec<(&str, u16)> = a.iter().map(|x| (x.endpoint.as_str(), x.status)).collect();
        assert_eq!(
            seen,
            [
                ("GET /oml/v0/host", 200),
                ("POST /v1/chat/completions", 501),
                ("unknown", 404)
            ]
        );
        assert_eq!(a[1].request_bytes, 19);
        let dump: String = a.iter().map(|x| format!("{x:?}")).collect();
        assert!(!dump.contains("secret") && !dump.contains("private"));
    }

    #[test]
    fn an_expired_grant_is_revoked_at_the_door() {
        let conn = db();
        grant(&conn, app(5), 1_000, Some(1_500));
        let cfg = config();
        let fit = StubFit(HashMap::new());
        let host = Host {
            config: &cfg,
            models: &[],
            fit: &fit,
        };
        let o = host.handle(&conn, &app(5), &get("/oml/v0/host"), 2_000);
        assert!(matches!(o, Outcome::AnswerAndClose(r) if r.status == 401));
    }
}
