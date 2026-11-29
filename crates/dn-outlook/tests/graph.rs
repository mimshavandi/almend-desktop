//! The Outlook tools against a local stand-in for Microsoft Graph: only GETs with the
//! token and the `Prefer` header, ids as single path segments, next pages only on Graph's
//! address, throttling waited out, errors mapped, free time worked out locally.

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use dn_agent::BoxFuture;
use dn_core::Id;
use dn_outlook::graph::{AccessToken, GraphClient, Limits};
use dn_outlook::tools::tools;
use dn_tools::CallContext;
use dn_tools::error::{ToolError, ToolErrorKind};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Method, path and query of a request.
type Seen = (String, String, HashMap<String, String>);

#[derive(Clone, Default)]
struct Graph {
    base: Arc<Mutex<String>>,
    seen: Arc<Mutex<Vec<Seen>>>,
    throttled: Arc<AtomicUsize>,
}

async fn record(State(g): State<Graph>, req: Request, next: axum::middleware::Next) -> Response {
    let h = req.headers();
    let ok = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some("Bearer tok")
        && h.get("prefer")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|p| p.contains("outlook.timezone=\"UTC\""));
    let query: HashMap<String, String> = req.uri().query().map(url_pairs).unwrap_or_default();
    g.seen.lock().unwrap().push((
        req.method().to_string(),
        req.uri().path().to_string(),
        query,
    ));
    if !ok {
        return StatusCode::BAD_REQUEST.into_response();
    }
    next.run(req).await
}

fn url_pairs(q: &str) -> HashMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{q}"))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn msg(id: &str, at: &str) -> Value {
    json!({"@odata.etag": "W/1", "id": id, "subject": format!("s{id}"), "receivedDateTime": at})
}

async fn messages(State(g): State<Graph>, req: Request) -> Response {
    let q = url_pairs(req.uri().query().unwrap_or(""));
    let base = g.base.lock().unwrap().clone();
    if q.contains_key("$skiptoken") {
        return axum::Json(json!({"value": [msg("3", "2026-11-03T00:00:00Z")]})).into_response();
    }
    if q.contains_key("$filter") {
        return axum::Json(json!({"value": [
            msg("b", "2026-11-02T00:00:00Z"), msg("a", "2026-11-01T00:00:00Z")
        ]}))
        .into_response();
    }
    axum::Json(json!({
        "@odata.context": "ctx",
        "value": [msg("1", "2026-11-01T00:00:00Z"), msg("2", "2026-11-02T00:00:00Z")],
        "@odata.nextLink": format!("{base}/me/messages?$skiptoken=2"),
    }))
    .into_response()
}

async fn inbox() -> Response {
    axum::Json(json!({
        "value": [msg("1", "2026-11-01T00:00:00Z")],
        "@odata.nextLink": "https://evil.example/v1.0/me/messages?$skiptoken=2",
    }))
    .into_response()
}

async fn message(Path(id): Path<String>) -> Response {
    axum::Json(json!({
        "id": id,
        "hasAttachments": true,
        "body": {"contentType": "text", "content": "x".repeat(30_000)},
    }))
    .into_response()
}

async fn attachments(Path(id): Path<String>) -> Response {
    // Graph is asked for names only; even if it sent the content, it must not come through.
    axum::Json(
        json!({"value": [{"name": format!("{id}.pdf"), "size": 10, "contentBytes": "U0VDUkVU"}]}),
    )
    .into_response()
}

async fn calendar_view(State(g): State<Graph>) -> Response {
    if g.throttled.fetch_add(1, Ordering::SeqCst) == 0 {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "0")]).into_response();
    }
    let t = |s: &str| json!({"dateTime": s, "timeZone": "UTC"});
    axum::Json(json!({"value": [
        {"start": t("2026-12-01T10:00:00.0000000"), "end": t("2026-12-01T12:00:00.0000000"), "showAs": "busy"},
        {"start": t("2026-12-01T13:00:00.0000000"), "end": t("2026-12-01T14:00:00.0000000"), "showAs": "free"},
        {"start": t("2026-12-01T14:00:00.0000000"), "end": t("2026-12-01T15:00:00.0000000"), "showAs": "busy", "isCancelled": true},
    ]}))
    .into_response()
}

async fn expired() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(json!({"error": {"code": "InvalidAuthenticationToken", "message": "expired\r\nforged"}})),
    )
        .into_response()
}

struct Tok;
impl AccessToken for Tok {
    fn token(&self) -> BoxFuture<'_, Result<String, ToolError>> {
        Box::pin(async { Ok("tok".into()) })
    }
}

async fn spawn() -> (Graph, Arc<GraphClient>) {
    let g = Graph::default();
    let app = Router::new()
        .route("/v1.0/me/messages", get(messages))
        .route("/v1.0/me/messages/{id}", get(message))
        .route("/v1.0/me/messages/{id}/attachments", get(attachments))
        .route("/v1.0/me/mailFolders/{folder}/messages", get(inbox))
        .route("/v1.0/me/calendarView", get(calendar_view))
        .route("/v1.0/me/events/{id}", get(expired))
        .layer(axum::middleware::from_fn_with_state(g.clone(), record))
        .with_state(g.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1.0", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    *g.base.lock().unwrap() = base.clone();
    let client = GraphClient::with_base(&base, Arc::new(Tok), Limits::default()).unwrap();
    (g, Arc::new(client))
}

async fn call(client: &Arc<GraphClient>, name: &str, args: Value) -> Result<Value, ToolError> {
    let t = tools(Arc::clone(client))
        .into_iter()
        .find(|t| t.name == name)
        .unwrap();
    let ctx = CallContext::new(None, Id::new());
    t.handler
        .call(&ctx, args)
        .await
        .map(|o| o.structured_content.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tools_read_graph_safely() {
    let (g, c) = spawn().await;

    // Search: quoted text, a next page on Graph's address, Graph's own keys dropped.
    let v = call(
        &c,
        "search_messages",
        json!({"query": "budget \"q4\"", "top": 3}),
    )
    .await
    .unwrap();
    let ids: Vec<&str> = v["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["1", "2", "3"]);
    assert!(v["messages"][0].get("@odata.etag").is_none());
    let first = g.seen.lock().unwrap()[0].clone();
    assert_eq!(
        first.2["$search"], "\"budget q4\"",
        "the query stays one quoted phrase"
    );

    // A next page on another address: stopped with an error, never fetched.
    let e = call(&c, "list_messages", json!({})).await.unwrap_err();
    assert!(e.developer_message.contains("next page"), "{e:?}");

    // An id with a slash stays one path segment; attachments are names only; long bodies cut.
    let v = call(&c, "get_message", json!({"id": "a/../b"}))
        .await
        .unwrap();
    assert_eq!(v["id"], "a/../b");
    assert_eq!(v["attachments"][0]["name"], "a/../b.pdf");
    assert!(
        v["attachments"][0].get("contentBytes").is_none(),
        "names only"
    );
    assert!(v["body"]["content"].as_str().unwrap().ends_with("longer]"));

    // A thread: OData literal with the quote doubled, sorted oldest first.
    let v = call(&c, "get_thread", json!({"conversation_id": "it's"}))
        .await
        .unwrap();
    assert_eq!(v["messages"][0]["id"], "a");
    assert!(
        g.seen
            .lock()
            .unwrap()
            .iter()
            .any(|(_, _, q)| q.get("$filter").map(String::as_str)
                == Some("conversationId eq 'it''s'"))
    );

    // Free time: one 429 waited out; free and cancelled events don't count as busy.
    let v = call(
        &c,
        "free_slots",
        json!({"start": "2026-12-01T09:00:00Z", "end": "2026-12-01T17:00:00Z",
               "duration_minutes": 60, "day_start": "09:00", "day_end": "17:00"}),
    )
    .await
    .unwrap();
    assert_eq!(
        v["free"],
        json!([
            {"start": "2026-12-01T09:00:00Z", "end": "2026-12-01T10:00:00Z"},
            {"start": "2026-12-01T12:00:00Z", "end": "2026-12-01T17:00:00Z"}
        ])
    );
    assert_eq!(g.throttled.load(Ordering::SeqCst), 2);

    // An expired token: sign in again; Graph's text is cleaned.
    let e = call(&c, "get_event", json!({"id": "e1"}))
        .await
        .unwrap_err();
    assert_eq!(e.kind, ToolErrorKind::AuthRequired);
    assert!(!e.developer_message.contains('\n') && !e.developer_message.contains('\r'));

    // Bad arguments never reach Graph.
    let before = g.seen.lock().unwrap().len();
    for (name, args) in [
        (
            "list_events",
            json!({"start": "2026-12-01T00:00:00Z", "end": "2027-03-01T00:00:00Z"}),
        ),
        ("search_messages", json!({"query": "\"\""})),
        ("get_message", json!({"id": "x", "send": true})),
        (
            "free_slots",
            json!({"start": "2026-12-01T00:00:00Z", "end": "2026-12-02T00:00:00Z", "duration_minutes": 5}),
        ),
    ] {
        let e = call(&c, name, args).await.unwrap_err();
        assert_eq!(e.kind, ToolErrorKind::InvalidInput, "{name}");
    }
    assert_eq!(g.seen.lock().unwrap().len(), before);

    // Every request was a GET.
    assert!(g.seen.lock().unwrap().iter().all(|(m, _, _)| m == "GET"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_answer_is_refused() {
    let (g, _) = spawn().await;
    let base = g.base.lock().unwrap().clone();
    let small = Arc::new(
        GraphClient::with_base(
            &base,
            Arc::new(Tok),
            Limits {
                max_body_bytes: 1000,
                ..Limits::default()
            },
        )
        .unwrap(),
    );
    let e = call(&small, "get_message", json!({"id": "big"}))
        .await
        .unwrap_err();
    assert!(e.developer_message.contains("larger than"), "{e:?}");
}
