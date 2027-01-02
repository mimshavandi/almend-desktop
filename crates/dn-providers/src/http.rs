//! HTTP plumbing shared by the adapters: the "drop unsupported params and retry once"
//! gateway policy, and mapping HTTP failures to typed `CoreError`s.

use crate::sse::{SseDecoder, SseEvent};
use dn_core::{CoreError, RecoveryAction};
use serde_json::Value;

/// An optional request parameter the gateway may drop if the provider rejects it.
#[derive(Clone, Debug)]
pub(crate) struct OptionalParam {
    /// Dot path into the JSON body, e.g. `generationConfig.thinkingConfig`.
    pub path: &'static str,
    /// Extra words that identify this parameter in error messages (besides its own name).
    pub aliases: &'static [&'static str],
    /// Rename instead of dropping when the error suggests the new name.
    pub rename_to: Option<&'static str>,
}

impl OptionalParam {
    pub const fn new(path: &'static str) -> Self {
        Self {
            path,
            aliases: &[],
            rename_to: None,
        }
    }
}

/// Where each provider puts a response schema in the body. A response schema is never an
/// optional parameter: if the provider rejects it, the call fails (see [`schema_rejected`]).
const SCHEMA_PATHS: &[&str] = &[
    "response_format",
    "generationConfig.responseJsonSchema",
    "output_config.format",
    "text.format",
];

/// Words in a 400 body that point at the response schema.
const SCHEMA_WORDS: &[&str] = &[
    "response_format",
    "json_schema",
    "responsejsonschema",
    "response_schema",
    "responseschema",
    "output_config",
    "output_format",
    "structured output",
];

/// Header names whose values are credentials: marked sensitive so they never show up in
/// `Debug` output or HTTP/2 header tables.
const SENSITIVE: &[&str] = &["authorization", "x-api-key", "x-goog-api-key"];

pub(crate) struct Call<'a> {
    pub client: &'a reqwest::Client,
    pub provider_id: &'a str,
    pub method: reqwest::Method,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<Value>,
    pub optional: Vec<OptionalParam>,
    /// Limit on waiting for the response head. Some servers (Ollama) send headers only
    /// with the first token, so this is the same allowance as the first body byte.
    pub first_byte: std::time::Duration,
}

/// Sends the request. On a 400 that names one of `optional`, removes (or renames) that
/// parameter and retries exactly once.
pub(crate) async fn send(mut call: Call<'_>) -> Result<reqwest::Response, CoreError> {
    let mut retried = false;
    loop {
        let mut rb = call.client.request(call.method.clone(), &call.url);
        for (k, v) in &call.headers {
            let mut hv = reqwest::header::HeaderValue::from_str(v).map_err(|_| {
                unavailable(
                    "The API key contains characters that can't be sent.",
                    format!("{}: invalid value for header `{k}`", call.provider_id),
                    vec![RecoveryAction::AddProviderKey],
                )
            })?;
            hv.set_sensitive(SENSITIVE.contains(k));
            rb = rb.header(*k, hv);
        }
        if let Some(body) = &call.body {
            rb = rb
                .header("content-type", "application/json")
                .body(serde_json::to_vec(body).unwrap_or_default());
        }
        let resp = tokio::time::timeout(call.first_byte, rb.send())
            .await
            .map_err(|_| stalled(call.provider_id, call.first_byte, false))?
            .map_err(|e| network_error(call.provider_id, &e))?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp);
        }
        let now = std::time::SystemTime::now();
        let retry_after = crate::rate_limit::retry_after_seconds(resp.headers(), now);
        let limit =
            (status.as_u16() == 429).then(|| crate::rate_limit::rate_limited(resp.headers(), now));
        let request_id = request_id(resp.headers());
        let text = resp.text().await.unwrap_or_default();
        // A named optional parameter (temperature, a thinking switch) is dropped first: the
        // error may mention the schema only in passing. A schema rejection is never retried.
        if status.as_u16() == 400
            && !retried
            && let Some(body) = call.body.as_mut()
            && drop_unsupported(body, &call.optional, &text)
        {
            retried = true;
            continue;
        }
        if status.as_u16() == 400
            && let Some(body) = call.body.as_ref()
            && let Some(e) = schema_rejected(call.provider_id, body, &text)
                .or_else(|| effort_rejected(call.provider_id, body, &text))
        {
            return Err(e);
        }
        return Err(http_error(
            call.provider_id,
            status.as_u16(),
            retry_after,
            limit,
            &text,
            request_id.as_deref(),
        ));
    }
}

/// Removes/renames the first optional param present in `body` that `error_text` names.
fn drop_unsupported(body: &mut Value, optional: &[OptionalParam], error_text: &str) -> bool {
    let err = error_text.to_ascii_lowercase();
    for p in optional {
        let leaf = p.path.rsplit('.').next().unwrap_or(p.path);
        let names = std::iter::once(leaf.to_string())
            .chain(std::iter::once(snake_case(leaf)))
            .chain(p.aliases.iter().map(|a| a.to_string()));
        let mentioned = names
            .map(|n| n.to_ascii_lowercase())
            .any(|n| err.contains(&n));
        if !mentioned {
            continue;
        }
        let Some(value) = take_path(body, p.path) else {
            continue;
        };
        if let Some(new) = p.rename_to
            && err.contains(new)
        {
            set_path(body, new, value);
        }
        return true;
    }
    false
}

/// A 400 about the response schema of a request that has one: a clear error, never a retry
/// without the schema (the caller would get unvalidated text back without knowing it).
fn schema_rejected(provider_id: &str, body: &Value, error_text: &str) -> Option<CoreError> {
    let has_schema = SCHEMA_PATHS.iter().any(|p| get_path(body, p).is_some());
    let err = error_text.to_ascii_lowercase();
    if !has_schema || !SCHEMA_WORDS.iter().any(|w| err.contains(w)) {
        return None;
    }
    let model = body["model"].as_str().unwrap_or("this model");
    Some(unavailable(
        format!(
            "{model} can't answer in the required format (structured output with a JSON schema). Choose a model that supports structured output for this task."
        ),
        format!(
            "{provider_id}: response schema rejected (HTTP 400{})",
            error_label(error_text)
        ),
        vec![],
    ))
}

/// A reasoning effort the model refused (#699). Never retried without it: the provider's
/// default effort could turn thinking back on.
fn effort_rejected(provider_id: &str, body: &Value, error_text: &str) -> Option<CoreError> {
    // OpenAI's Responses API nests it; Chat Completions (Moonshot) has it at the top. A
    // server whose `reasoning_effort` is optional has dropped it before this runs.
    let (effort, top) = match get_path(body, "reasoning.effort") {
        Some(e) => (e.as_str()?, false),
        None => (get_path(body, "reasoning_effort")?.as_str()?, true),
    };
    // Moonshot documents no error code for a refused effort: its 400s carry only
    // `invalid_request_error` and a message, so the message naming it is all there is.
    if !error_text.to_ascii_lowercase().contains("reasoning") {
        return None;
    }
    let model = body["model"].as_str().unwrap_or("this model");
    let message = if top {
        format!(
            "{model} refused the thinking level `{effort}`. Choose another level for this chat."
        )
    } else {
        format!("{model} refused the reasoning effort `{effort}`. Choose another model.")
    };
    Some(unavailable(
        message,
        format!(
            "{provider_id}: reasoning effort `{effort}` rejected (HTTP 400{})",
            error_label(error_text)
        ),
        vec![],
    ))
}

fn get_path<'a>(body: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(body, |cur, p| cur.get(p))
        .filter(|v| !v.is_null())
}

fn snake_case(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn take_path(body: &mut Value, path: &str) -> Option<Value> {
    let mut parts: Vec<&str> = path.split('.').collect();
    let last = parts.pop()?;
    let mut cur = body;
    for p in parts {
        cur = cur.get_mut(p)?;
    }
    cur.as_object_mut()?.remove(last)
}

fn set_path(body: &mut Value, path: &str, value: Value) {
    if let Some(obj) = body.as_object_mut() {
        obj.insert(path.to_string(), value);
    }
}

/// What may be said about a provider's error body (ADR-0022 §5, #484): its error type and
/// code, never its text. A 400 can quote the prompt back, and the prompt can hold mail, so
/// no body text goes into an error, where it would reach logs. `""`, or `: <type>/<code>`.
pub(crate) fn error_label(body: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return String::new();
    };
    let e = v.get("error").filter(|e| e.is_object()).unwrap_or(&v);
    let field = |k: &str| {
        e.get(k).and_then(|x| match x {
            Value::String(s) => token(s),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    };
    let parts: Vec<String> = [field("type").or_else(|| field("status")), field("code")]
        .into_iter()
        .flatten()
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(": {}", parts.join("/"))
    }
}

/// A provider's identifier (an error type, a code, a request id) as it may be logged: only
/// `[A-Za-z0-9_.:-]`, at most 80 characters. Anything else isn't an identifier.
fn token(s: &str) -> Option<String> {
    (!s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')))
    .then(|| s.to_owned())
}

/// The provider's id for the request, for support: `request-id` (Anthropic) or
/// `x-request-id` (OpenAI and compatible servers).
fn request_id(h: &reqwest::header::HeaderMap) -> Option<String> {
    ["request-id", "x-request-id"]
        .iter()
        .find_map(|k| h.get(*k).and_then(|v| v.to_str().ok()).and_then(token))
}

pub(crate) fn unavailable(
    user_message: impl Into<String>,
    developer_message: impl Into<String>,
    recovery: Vec<RecoveryAction>,
) -> CoreError {
    CoreError::ModelUnavailable {
        user_message: user_message.into(),
        developer_message: developer_message.into(),
        recovery,
    }
}

pub(crate) fn http_error(
    provider_id: &str,
    status: u16,
    retry_after: Option<u32>,
    limit: Option<RecoveryAction>,
    body: &str,
    request_id: Option<&str>,
) -> CoreError {
    // The status, the provider's error type or code, and the request id: no body text.
    let request = request_id
        .map(|r| format!(", request {r}"))
        .unwrap_or_default();
    let dev = format!("{provider_id}: HTTP {status}{}{request}", error_label(body));
    match status {
        401 | 403 => unavailable(
            format!("The API key for {provider_id} was rejected. Add a valid key."),
            dev,
            vec![RecoveryAction::AddProviderKey],
        ),
        404 => unavailable(
            format!("{provider_id} doesn't offer this model, or the endpoint URL is wrong."),
            dev,
            vec![],
        ),
        // Not retried on its own: the person waits, or picks another model (#854).
        429 => unavailable(
            format!("{provider_id} is limiting requests."),
            dev,
            vec![limit.unwrap_or(RecoveryAction::RateLimited {
                kind: dn_core::LimitKind::Unknown,
                window: None,
                used: None,
                of: None,
                resets_in_seconds: retry_after,
            })],
        ),
        408 => unavailable(
            format!("{provider_id} timed out. Try again shortly."),
            dev,
            vec![RecoveryAction::Retry {
                after_seconds: retry_after,
            }],
        ),
        500..=599 => unavailable(
            format!("{provider_id} is having problems. Try again shortly."),
            dev,
            vec![RecoveryAction::Retry {
                after_seconds: retry_after,
            }],
        ),
        _ => unavailable(format!("{provider_id} rejected the request."), dev, vec![]),
    }
}

/// The developer message names what failed and the host, never the full address: an
/// endpoint the person typed can carry `?key=…` or `user:password@` (#484).
pub(crate) fn network_error(provider_id: &str, e: &reqwest::Error) -> CoreError {
    let kind = if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "couldn't connect"
    } else if e.is_redirect() {
        "redirect failed"
    } else if e.is_body() || e.is_decode() {
        "the response broke off"
    } else if e.is_request() {
        "the request failed"
    } else {
        "network error"
    };
    let host = e
        .url()
        .and_then(|u| u.host_str())
        .map(|h| format!(" ({h})"))
        .unwrap_or_default();
    unavailable(
        format!("Couldn't reach {provider_id}. Check your connection or the endpoint URL."),
        format!("{provider_id}: {kind}{host}"),
        vec![RecoveryAction::Retry {
            after_seconds: None,
        }],
    )
}

/// `detail` is the stream's error object (JSON); only its type and code are kept. A code
/// the provider documents gets a plain message that says what to do (#2102); any other
/// is named, so a report can say which error it was.
pub(crate) fn stream_error(provider_id: &str, detail: &str) -> CoreError {
    let label = error_label(detail);
    // A bare `error` (the type of OpenAI's `error` event) names nothing.
    let code = match label.rsplit(['/', ' ']).next().unwrap_or("") {
        "error" => "",
        c => c,
    };
    let retry = vec![RecoveryAction::Retry {
        after_seconds: None,
    }];
    let (user, recovery) = match code {
        "context_length_exceeded" => (
            "This chat is now too long for the model. Start a new chat, or choose a model that \
             takes more text."
                .to_string(),
            vec![],
        ),
        "rate_limit_exceeded" => (
            format!("{provider_id} is limiting requests. Wait a moment, then try again."),
            retry,
        ),
        "insufficient_quota" => (
            format!(
                "Your {provider_id} account has no credit left. Check your plan and billing \
                 with {provider_id}."
            ),
            vec![],
        ),
        "invalid_prompt" => (
            format!(
                "{provider_id} refused this request under its usage policies. Try asking in \
                 another way."
            ),
            vec![],
        ),
        "image_content_policy_violation" => (
            format!(
                "{provider_id} refused a picture in this chat under its usage policies. Remove \
                 it, or use another picture."
            ),
            vec![],
        ),
        "invalid_image" => (
            format!(
                "{provider_id} couldn't read a picture in this chat. Use another picture, or \
                 save it again as PNG or JPEG."
            ),
            vec![],
        ),
        "image_too_large" => (
            format!("A picture in this chat is too large for {provider_id}. Use a smaller one."),
            vec![],
        ),
        "server_error" => (
            format!("{provider_id} had a problem on its side. Try again shortly."),
            retry,
        ),
        "" => (
            format!("{provider_id} stopped the response with an error."),
            retry,
        ),
        other => (
            format!("{provider_id} stopped the response with an error ({other})."),
            retry,
        ),
    };
    unavailable(
        user,
        format!("{provider_id}: stream error{label}"),
        recovery,
    )
}

/// The body ended cleanly but without the provider's end-of-stream marker.
pub(crate) fn truncated(provider_id: &str, missing: &str) -> CoreError {
    unavailable(
        format!("The response from {provider_id} was cut off."),
        format!("{provider_id}: stream ended without {missing}"),
        vec![RecoveryAction::Retry {
            after_seconds: None,
        }],
    )
}

/// The stream went silent for longer than its timeout.
pub(crate) fn stalled(provider_id: &str, after: std::time::Duration, started: bool) -> CoreError {
    unavailable(
        format!("{provider_id} stopped responding. Try again."),
        format!(
            "{provider_id}: no data for {:.0?} {}",
            after,
            if started {
                "mid-stream (idle timeout)"
            } else {
                "before the first byte (first-byte timeout)"
            }
        ),
        vec![RecoveryAction::Retry {
            after_seconds: None,
        }],
    )
}

pub(crate) fn bad_response(provider_id: &str, detail: impl std::fmt::Display) -> CoreError {
    unavailable(
        format!("{provider_id} sent a response we couldn't read."),
        format!("{provider_id}: {detail}"),
        vec![],
    )
}

/// Pull-based SSE reader over a streaming HTTP body, with a first-byte and an idle timeout
/// (any bytes count as activity, including SSE comments/keep-alives).
pub(crate) struct SseReader<'a> {
    provider_id: &'a str,
    resp: reqwest::Response,
    dec: SseDecoder,
    pending: std::collections::VecDeque<SseEvent>,
    eof: bool,
    first_byte: std::time::Duration,
    idle: std::time::Duration,
    got_bytes: bool,
}

impl<'a> SseReader<'a> {
    pub fn new(provider_id: &'a str, resp: reqwest::Response, cfg: &crate::ProviderConfig) -> Self {
        Self {
            provider_id,
            resp,
            dec: SseDecoder::new(),
            pending: Default::default(),
            eof: false,
            first_byte: cfg.first_byte_timeout,
            idle: cfg.idle_timeout,
            got_bytes: false,
        }
    }

    pub async fn next(&mut self) -> Result<Option<SseEvent>, CoreError> {
        loop {
            if let Some(ev) = self.pending.pop_front() {
                return Ok(Some(ev));
            }
            if self.eof {
                return Ok(None);
            }
            let wait = if self.got_bytes {
                self.idle
            } else {
                self.first_byte
            };
            let chunk = tokio::time::timeout(wait, self.resp.chunk())
                .await
                .map_err(|_| stalled(self.provider_id, wait, self.got_bytes))?
                .map_err(|e| network_error(self.provider_id, &e))?;
            match chunk {
                Some(chunk) => {
                    self.got_bytes = true;
                    self.pending.extend(self.dec.feed(&chunk));
                }
                None => {
                    self.eof = true;
                    self.pending.extend(self.dec.finish());
                }
            }
        }
    }
}

pub(crate) async fn json(provider_id: &str, resp: reqwest::Response) -> Result<Value, CoreError> {
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| network_error(provider_id, &e))?;
    serde_json::from_slice(&bytes).map_err(|e| bad_response(provider_id, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn drops_named_param_and_renames_when_suggested() {
        let opt = vec![
            OptionalParam::new("temperature"),
            OptionalParam {
                path: "max_tokens",
                rename_to: Some("max_completion_tokens"),
                ..OptionalParam::new("max_tokens")
            },
            OptionalParam {
                aliases: &["thinking"],
                ..OptionalParam::new("generationConfig.thinkingConfig")
            },
        ];
        let mut b = json!({"temperature": 0.2, "max_tokens": 10});
        assert!(drop_unsupported(
            &mut b,
            &opt,
            "Unsupported value: 'temperature' does not support 0.2 with this model."
        ));
        assert_eq!(b, json!({"max_tokens": 10}));
        assert!(drop_unsupported(
            &mut b,
            &opt,
            "Unsupported parameter: 'max_tokens' is not supported with this model. Use 'max_completion_tokens' instead."
        ));
        assert_eq!(b, json!({"max_completion_tokens": 10}));
        let mut g = json!({"generationConfig": {"thinkingConfig": {"thinkingBudget": 0}, "temperature": 1}});
        assert!(drop_unsupported(
            &mut g,
            &opt,
            "Budget 0 is invalid. This model only works in thinking mode."
        ));
        assert_eq!(g, json!({"generationConfig": {"temperature": 1}}));
        assert!(!drop_unsupported(&mut g, &opt, "messages: field required"));
    }

    /// #484: an endpoint's key in the query, or a password in the address, never reaches
    /// the error (it would reach logs); the host does.
    #[tokio::test]
    async fn a_network_error_names_the_host_not_the_address() {
        // Nothing listens on port 9 of this address, so the connection fails.
        let url = "http://alice:PASSWORD-SENTINEL@127.0.0.1:9/v1/chat?key=KEY-SENTINEL";
        let e = reqwest::Client::new()
            .get(url)
            .send()
            .await
            .expect_err("nothing listens there");
        let err = network_error("acme", &e);
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains("SENTINEL"), "{shown}");
        assert!(shown.contains("127.0.0.1"), "{shown}");
    }

    /// #2102: a stream error names what went wrong and what to do for the codes OpenAI
    /// documents, and names any other code instead of a bare "error".
    #[test]
    fn a_stream_error_says_what_went_wrong() {
        let msg = |detail: &str| match stream_error("openai", detail) {
            CoreError::ModelUnavailable {
                user_message,
                recovery,
                ..
            } => (user_message, recovery.is_empty()),
            e => panic!("{e:?}"),
        };
        let failed = |code: &str| format!(r#"{{"code":"{code}","message":"text"}}"#);
        let event = |code: &str| {
            format!(r#"{{"type":"error","code":"{code}","message":"text","param":null}}"#)
        };
        assert_eq!(
            msg(&failed("server_error")),
            (
                "openai had a problem on its side. Try again shortly.".into(),
                false
            )
        );
        let cases: [(&str, &str, bool); 7] = [
            (
                "context_length_exceeded",
                "This chat is now too long for the model. Start a new chat, or choose a model \
                 that takes more text.",
                true,
            ),
            (
                "rate_limit_exceeded",
                "openai is limiting requests. Wait a moment, then try again.",
                false,
            ),
            (
                "insufficient_quota",
                "Your openai account has no credit left. Check your plan and billing with openai.",
                true,
            ),
            (
                "invalid_prompt",
                "openai refused this request under its usage policies. Try asking in another way.",
                true,
            ),
            (
                "image_content_policy_violation",
                "openai refused a picture in this chat under its usage policies. Remove it, or \
                 use another picture.",
                true,
            ),
            (
                "invalid_image",
                "openai couldn't read a picture in this chat. Use another picture, or save it \
                 again as PNG or JPEG.",
                true,
            ),
            (
                "image_too_large",
                "A picture in this chat is too large for openai. Use a smaller one.",
                true,
            ),
        ];
        // Each code reads the same in both shapes; "true" means no Retry is offered.
        for (code, words, no_retry) in cases {
            assert_eq!(msg(&failed(code)), (words.to_string(), no_retry), "{code}");
            assert_eq!(msg(&event(code)), (words.to_string(), no_retry), "{code}");
        }
        // An `error` event without a code names nothing, not "(error)".
        assert_eq!(
            msg(r#"{"type":"error","message":"text"}"#).0,
            "openai stopped the response with an error."
        );
        assert_eq!(
            msg(&failed("vector_store_timeout")).0,
            "openai stopped the response with an error (vector_store_timeout)."
        );
        assert_eq!(
            msg("not json").0,
            "openai stopped the response with an error."
        );
    }

    /// ADR-0022 §5 (#484): an error carries the status, the provider's error type and code
    /// and the request id, never body text: a 400 can quote the prompt, and the prompt can
    /// hold mail. Everything that logs a provider error logs this error.
    #[test]
    fn an_error_body_never_reaches_the_error() {
        let sentinel = "SENTINEL-MAIL-7f3a: Dear Ana, the contract is attached";
        let bodies = [
            // Anthropic and OpenAI shapes, quoting the prompt.
            format!(
                r#"{{"type":"error","error":{{"type":"invalid_request_error","message":"bad: {sentinel}"}}}}"#
            ),
            format!(
                r#"{{"error":{{"message":"{sentinel}","type":"invalid_request_error","code":"context_length_exceeded"}}}}"#
            ),
            // Gemini, and a body that isn't JSON.
            format!(
                r#"{{"error":{{"code":400,"message":"{sentinel}","status":"INVALID_ARGUMENT"}}}}"#
            ),
            format!("<html>{sentinel}</html>"),
            // A field that should be an identifier but holds text isn't kept.
            format!(r#"{{"error":{{"type":"{sentinel}"}}}}"#),
        ];
        for b in &bodies {
            for status in [400, 401, 404, 429, 500, 418] {
                let e = http_error("acme", status, None, None, b, Some("req_01H8"));
                let shown = format!("{e} {e:?}");
                assert!(!shown.contains("SENTINEL"), "{shown}");
                assert!(shown.contains(&format!("HTTP {status}")), "{shown}");
                assert!(shown.contains("request req_01H8"), "{shown}");
            }
            let s = stream_error("acme", b);
            assert!(!format!("{s} {s:?}").contains("SENTINEL"));
        }
        let e = http_error("acme", 400, None, None, &bodies[1], None);
        assert!(format!("{e}").contains("invalid_request_error/context_length_exceeded"));
        let g = http_error("acme", 400, None, None, &bodies[2], None);
        assert!(format!("{g}").contains("INVALID_ARGUMENT/400"));
        // A schema rejection names the rejection, not the body.
        let body = json!({"model": "m", "response_format": {"type": "json_schema"}});
        let e = schema_rejected(
            "acme",
            &body,
            &format!(r#"{{"error":{{"message":"response_format json_schema: {sentinel}"}}}}"#),
        )
        .expect("a schema rejection");
        assert!(!format!("{e} {e:?}").contains("SENTINEL"));
    }
}
