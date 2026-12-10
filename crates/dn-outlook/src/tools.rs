//! The Outlook tools, one table row each. Every tool reads; none is approval-required.
//! Tools that send would be rows with `approval_required: true` and their own scope, under
//! a separate decision.
//!
//! The model never writes OData: filters are built here from typed arguments, ids are path
//! segments, and search text is quoted.

use crate::graph::GraphClient;
use crate::slots::{self, Day};
use dn_agent::BoxFuture;
use dn_core::capability::RiskTier;
use dn_tools::error::{ToolError, ToolErrorKind};
use dn_tools::{CallContext, InProcessTool, McpCallOutput, PluginTool};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;

type Run = fn(Arc<GraphClient>, Value) -> BoxFuture<'static, Result<Value, ToolError>>;

struct Def {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    schema: fn() -> Value,
    risk: RiskTier,
    approval_required: bool,
    run: Run,
}

/// Reads ask once per chat, like the read tools of Connect's servers.
const READ: RiskTier = RiskTier::LowWrite;

const DEFS: &[Def] = &[
    Def {
        name: "search_messages",
        title: "Search Outlook mail",
        description: "Search your Outlook mail by words in the subject, body or sender. \
                      Returns message summaries (id, subject, sender, date, preview).",
        schema: search_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(search_messages(c, a)),
    },
    Def {
        name: "list_messages",
        title: "List Outlook mail",
        description: "Recent messages in a folder (inbox by default), newest first, \
                      optionally only unread or received after a time.",
        schema: list_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(list_messages(c, a)),
    },
    Def {
        name: "get_message",
        title: "Read an Outlook message",
        description: "One message with its text, recipients and attachment names.",
        schema: id_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(get_message(c, a)),
    },
    Def {
        name: "get_thread",
        title: "Read an Outlook conversation",
        description: "The messages of one conversation (by conversation id), oldest first.",
        schema: thread_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(get_thread(c, a)),
    },
    Def {
        name: "list_folders",
        title: "List Outlook folders",
        description: "Your mail folders with their unread and total counts.",
        schema: empty_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(list_folders(c, a)),
    },
    Def {
        name: "list_calendars",
        title: "List Outlook calendars",
        description: "Your calendars.",
        schema: empty_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(list_calendars(c, a)),
    },
    Def {
        name: "list_events",
        title: "List Outlook events",
        description: "Events between two times (at most 62 days apart), earliest first, \
                      from the default calendar or a given one. Times are UTC.",
        schema: events_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(list_events(c, a)),
    },
    Def {
        name: "get_event",
        title: "Read an Outlook event",
        description: "One event with its description, place and attendees.",
        schema: id_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(get_event(c, a)),
    },
    Def {
        name: "free_slots",
        title: "Find free time in Outlook",
        description: "Free times of at least a given length between two times (at most \
                      31 days apart), within working hours in a time zone. Worked out on \
                      this computer from your calendar.",
        schema: slots_schema,
        risk: READ,
        approval_required: false,
        run: |c, a| Box::pin(free_slots(c, a)),
    },
];

/// The tools, for [`dn_tools::Executor::add_plugin`] under [`crate::PLUGIN_ID`].
pub fn tools(client: Arc<GraphClient>) -> Vec<PluginTool> {
    DEFS.iter()
        .map(|d| PluginTool {
            name: d.name.into(),
            title: d.title.into(),
            description: d.description.into(),
            input_schema: (d.schema)(),
            output_schema: None,
            risk: d.risk,
            floor: d.risk,
            idempotency_key_field: None,
            approval_required: d.approval_required,
            handler: Arc::new(Handler {
                client: Arc::clone(&client),
                run: d.run,
            }),
        })
        .collect()
}

struct Handler {
    client: Arc<GraphClient>,
    run: Run,
}

impl InProcessTool for Handler {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        arguments: Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        let fut = (self.run)(Arc::clone(&self.client), arguments);
        Box::pin(async move {
            let value = fut.await?;
            let text = serde_json::to_string_pretty(&value).unwrap_or_default();
            Ok(McpCallOutput {
                content: json!([{ "type": "text", "text": text }]),
                structured_content: Some(value),
                is_error: false,
                origins: Default::default(),
            })
        })
    }
}

fn invalid(msg: impl Into<String>) -> ToolError {
    let msg = msg.into();
    ToolError::new("outlook", ToolErrorKind::InvalidInput, msg.clone()).with_model_message(msg)
}

fn args<T: DeserializeOwned>(v: Value) -> Result<T, ToolError> {
    serde_json::from_value(v).map_err(|e| invalid(format!("arguments: {e}")))
}

fn time(s: &str, what: &str) -> Result<Timestamp, ToolError> {
    s.parse()
        .map_err(|_| invalid(format!("{what} must be a time like 2026-12-01T09:00:00Z")))
}

/// Graph's time format for filters and calendarView.
fn graph_time(t: Timestamp) -> String {
    t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn top(n: Option<u32>, default: u32, max: u32) -> Result<u32, ToolError> {
    match n.unwrap_or(default) {
        n if (1..=max).contains(&n) => Ok(n),
        _ => Err(invalid(format!("top must be between 1 and {max}"))),
    }
}

/// Non-empty, short, without control characters, and not `.` or `..` (a URL path drops
/// those segments, which would ask Graph for another resource).
fn id(s: &str, what: &str) -> Result<String, ToolError> {
    let s = s.trim();
    if s.is_empty() || s == "." || s == ".." || s.len() > 512 || s.chars().any(char::is_control) {
        return Err(invalid(format!("{what} isn't a valid id")));
    }
    Ok(s.to_owned())
}

/// Graph's own keys (`@odata.etag`, `@odata.context`) say nothing to the model.
fn tidy(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            m.retain(|k, _| !k.starts_with("@odata"));
            for x in m.values_mut() {
                *x = tidy(x.take());
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                *x = tidy(x.take());
            }
        }
        _ => {}
    }
    v
}

/// Long bodies are cut, and say so.
const MAX_BODY_CHARS: usize = 20_000;

fn cut_body(v: &mut Value) {
    if let Some(content) = v.pointer_mut("/body/content")
        && let Some(text) = content.as_str()
        && text.chars().count() > MAX_BODY_CHARS
    {
        let cut: String = text.chars().take(MAX_BODY_CHARS).collect();
        *content = Value::String(format!("{cut}\n[… cut: the message is longer]"));
    }
}

const MESSAGE_SUMMARY: &str = "id,subject,from,toRecipients,receivedDateTime,isRead,\
                               hasAttachments,conversationId,bodyPreview";
const MESSAGE_FULL: &str = "id,subject,from,toRecipients,ccRecipients,replyTo,\
                            receivedDateTime,sentDateTime,isRead,hasAttachments,\
                            conversationId,importance,body,webLink";
const EVENT_SUMMARY: &str = "id,subject,start,end,isAllDay,location,organizer,showAs,\
                             isCancelled,onlineMeeting";
const EVENT_FULL: &str = "id,subject,start,end,isAllDay,location,organizer,attendees,\
                          showAs,isCancelled,onlineMeeting,body,webLink,recurrence";

fn empty_schema() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn id_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "id": { "type": "string", "description": "The item's id." } },
        "required": ["id"],
        "additionalProperties": false
    })
}

fn search_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": { "type": "string", "minLength": 1, "maxLength": 200,
                       "description": "Words to look for." },
            "top": { "type": "integer", "minimum": 1, "maximum": 25, "default": 10 }
        },
        "required": ["query"],
        "additionalProperties": false
    })
}

fn list_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "folder": { "type": "string", "default": "inbox",
                        "description": "A folder id, or inbox, sentitems, drafts, archive." },
            "unread_only": { "type": "boolean", "default": false },
            "received_after": { "type": "string", "format": "date-time" },
            "top": { "type": "integer", "minimum": 1, "maximum": 25, "default": 10 }
        },
        "additionalProperties": false
    })
}

fn thread_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "conversation_id": { "type": "string" },
            "top": { "type": "integer", "minimum": 1, "maximum": 25, "default": 25 }
        },
        "required": ["conversation_id"],
        "additionalProperties": false
    })
}

fn events_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "start": { "type": "string", "format": "date-time" },
            "end": { "type": "string", "format": "date-time" },
            "calendar_id": { "type": "string" },
            "top": { "type": "integer", "minimum": 1, "maximum": 50, "default": 25 }
        },
        "required": ["start", "end"],
        "additionalProperties": false
    })
}

fn slots_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "start": { "type": "string", "format": "date-time" },
            "end": { "type": "string", "format": "date-time" },
            "duration_minutes": { "type": "integer", "minimum": 15, "maximum": 480 },
            "time_zone": { "type": "string", "default": "UTC",
                           "description": "IANA name, e.g. Europe/Berlin." },
            "day_start": { "type": "string", "default": "09:00" },
            "day_end": { "type": "string", "default": "17:00" }
        },
        "required": ["start", "end", "duration_minutes"],
        "additionalProperties": false
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    id: String,
}

async fn search_messages(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        query: String,
        top: Option<u32>,
    }
    let a: A = args(a)?;
    // KQL inside one quoted phrase: quotes and backslashes can't end it.
    let words: String = a
        .query
        .chars()
        .filter(|c| !matches!(c, '"' | '\\') && !c.is_control())
        .collect();
    let words = words.trim();
    if words.is_empty() || words.chars().count() > 200 {
        return Err(invalid("query must have 1 to 200 characters"));
    }
    let top = top(a.top, 10, 25)?.to_string();
    let search = format!("\"{words}\"");
    let items = c
        .list(
            &["me", "messages"],
            &[
                ("$search", &search),
                ("$select", MESSAGE_SUMMARY),
                ("$top", &top),
            ],
            top.parse().unwrap_or(10),
        )
        .await?;
    Ok(tidy(json!({ "messages": items })))
}

/// Folder ids, or Graph's well-known folder names.
fn folder(s: Option<String>) -> Result<String, ToolError> {
    id(s.as_deref().unwrap_or("inbox"), "folder")
}

async fn list_messages(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        folder: Option<String>,
        unread_only: Option<bool>,
        received_after: Option<String>,
        top: Option<u32>,
    }
    let a: A = args(a)?;
    let folder = folder(a.folder)?;
    let mut filters = Vec::new();
    if a.unread_only == Some(true) {
        filters.push("isRead eq false".to_string());
    }
    if let Some(t) = &a.received_after {
        filters.push(format!(
            "receivedDateTime ge {}",
            graph_time(time(t, "received_after")?)
        ));
    }
    let top = top(a.top, 10, 25)?;
    let top_s = top.to_string();
    let filter = filters.join(" and ");
    let mut query = vec![
        ("$select", MESSAGE_SUMMARY),
        ("$orderby", "receivedDateTime desc"),
        ("$top", top_s.as_str()),
    ];
    if !filter.is_empty() {
        query.push(("$filter", filter.as_str()));
    }
    let items = c
        .list(
            &["me", "mailFolders", &folder, "messages"],
            &query,
            top as usize,
        )
        .await?;
    Ok(tidy(json!({ "messages": items })))
}

async fn get_message(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    let a: IdArgs = args(a)?;
    let mid = id(&a.id, "id")?;
    let mut msg = c
        .get(&["me", "messages", &mid], &[("$select", MESSAGE_FULL)])
        .await?;
    cut_body(&mut msg);
    if msg.get("hasAttachments").and_then(Value::as_bool) == Some(true) {
        // Names and sizes only; never the content.
        let atts = c
            .list(
                &["me", "messages", &mid, "attachments"],
                &[("$select", "name,size,contentType,isInline")],
                50,
            )
            .await?;
        // Rebuilt from the four fields asked for, so no other field (`contentBytes`) can
        // come through even if Graph sends one.
        let names: Vec<Value> = atts
            .iter()
            .map(|a| {
                json!({
                    "name": a.get("name").cloned().unwrap_or(Value::Null),
                    "size": a.get("size").cloned().unwrap_or(Value::Null),
                    "contentType": a.get("contentType").cloned().unwrap_or(Value::Null),
                    "isInline": a.get("isInline").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        msg["attachments"] = Value::Array(names);
    }
    Ok(tidy(msg))
}

async fn get_thread(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        conversation_id: String,
        top: Option<u32>,
    }
    let a: A = args(a)?;
    let conv = id(&a.conversation_id, "conversation_id")?;
    // An OData string literal: a quote is written twice.
    let filter = format!("conversationId eq '{}'", conv.replace('\'', "''"));
    let top = top(a.top, 25, 25)?;
    let top_s = top.to_string();
    let mut items = c
        .list(
            &["me", "messages"],
            &[
                ("$filter", filter.as_str()),
                ("$select", MESSAGE_SUMMARY),
                ("$top", top_s.as_str()),
            ],
            top as usize,
        )
        .await?;
    items.sort_by(|x, y| {
        let t = |v: &Value| {
            v.get("receivedDateTime")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        t(x).cmp(&t(y))
    });
    Ok(tidy(json!({ "messages": items })))
}

async fn list_folders(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    let _: Empty = args(a)?;
    let items = c
        .list(
            &["me", "mailFolders"],
            &[
                ("$select", "id,displayName,unreadItemCount,totalItemCount"),
                ("$top", "50"),
            ],
            100,
        )
        .await?;
    Ok(tidy(json!({ "folders": items })))
}

async fn list_calendars(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    let _: Empty = args(a)?;
    let items = c
        .list(
            &["me", "calendars"],
            &[("$select", "id,name,isDefaultCalendar")],
            50,
        )
        .await?;
    Ok(tidy(json!({ "calendars": items })))
}

/// `[start, end)` from the arguments, at most `max_days` long.
fn range(start: &str, end: &str, max_days: i64) -> Result<(Timestamp, Timestamp), ToolError> {
    let (s, e) = (time(start, "start")?, time(end, "end")?);
    if s >= e {
        return Err(invalid("end must be after start"));
    }
    if s.duration_until(e) > SignedDuration::from_hours(24 * max_days) {
        return Err(invalid(format!(
            "start and end can be at most {max_days} days apart"
        )));
    }
    Ok((s, e))
}

async fn events_between(
    c: &GraphClient,
    calendar: Option<&str>,
    s: Timestamp,
    e: Timestamp,
    select: &str,
    max: usize,
) -> Result<Vec<Value>, ToolError> {
    let (start, end) = (graph_time(s), graph_time(e));
    let top = max.min(50).to_string();
    let query = [
        ("startDateTime", start.as_str()),
        ("endDateTime", end.as_str()),
        ("$select", select),
        ("$orderby", "start/dateTime"),
        ("$top", top.as_str()),
    ];
    match calendar {
        Some(cal) => {
            c.list(&["me", "calendars", cal, "calendarView"], &query, max)
                .await
        }
        None => c.list(&["me", "calendarView"], &query, max).await,
    }
}

async fn list_events(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        start: String,
        end: String,
        calendar_id: Option<String>,
        top: Option<u32>,
    }
    let a: A = args(a)?;
    let (s, e) = range(&a.start, &a.end, 62)?;
    let cal = a
        .calendar_id
        .as_deref()
        .map(|x| id(x, "calendar_id"))
        .transpose()?;
    let top = top(a.top, 25, 50)?;
    let items = events_between(&c, cal.as_deref(), s, e, EVENT_SUMMARY, top as usize).await?;
    Ok(tidy(json!({ "events": items })))
}

async fn get_event(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    let a: IdArgs = args(a)?;
    let eid = id(&a.id, "id")?;
    let mut ev = c
        .get(&["me", "events", &eid], &[("$select", EVENT_FULL)])
        .await?;
    cut_body(&mut ev);
    Ok(tidy(ev))
}

/// An event's start or end in UTC, as the `Prefer` header asks for.
fn event_time(v: &Value, which: &str) -> Option<Timestamp> {
    let t = v.get(which)?;
    if t.get("timeZone").and_then(Value::as_str) != Some("UTC") {
        return None;
    }
    let dt: jiff::civil::DateTime = t.get("dateTime")?.as_str()?.parse().ok()?;
    dt.to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .ok()
        .map(|z| z.timestamp())
}

fn clock(s: &str, what: &str) -> Result<jiff::civil::Time, ToolError> {
    s.parse()
        .map_err(|_| invalid(format!("{what} must be a time of day like 09:00")))
}

async fn free_slots(c: Arc<GraphClient>, a: Value) -> Result<Value, ToolError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct A {
        start: String,
        end: String,
        duration_minutes: i64,
        time_zone: Option<String>,
        day_start: Option<String>,
        day_end: Option<String>,
    }
    let a: A = args(a)?;
    let (s, e) = range(&a.start, &a.end, 31)?;
    if !(15..=480).contains(&a.duration_minutes) {
        return Err(invalid("duration_minutes must be between 15 and 480"));
    }
    let tz_name = a.time_zone.as_deref().unwrap_or("UTC");
    let tz = jiff::tz::TimeZone::get(tz_name)
        .map_err(|_| invalid(format!("{tz_name} isn't a known time zone")))?;
    let day = Day {
        start: clock(a.day_start.as_deref().unwrap_or("09:00"), "day_start")?,
        end: clock(a.day_end.as_deref().unwrap_or("17:00"), "day_end")?,
        tz,
    };
    if day.start >= day.end {
        return Err(invalid("day_end must be after day_start"));
    }
    let events = events_between(&c, None, s, e, "start,end,showAs,isCancelled", 250).await?;
    let mut busy = Vec::new();
    for ev in &events {
        let free = ev.get("showAs").and_then(Value::as_str) == Some("free")
            || ev.get("isCancelled").and_then(Value::as_bool) == Some(true);
        if free {
            continue;
        }
        match (event_time(ev, "start"), event_time(ev, "end")) {
            (Some(bs), Some(be)) => busy.push((bs, be)),
            // An event whose time can't be read would be counted as free: refuse instead.
            _ => {
                return Err(ToolError::new(
                    "outlook",
                    ToolErrorKind::ToolFailed,
                    "graph: an event's time isn't in UTC",
                ));
            }
        }
    }
    let slots = slots::free_slots(
        s,
        e,
        &busy,
        SignedDuration::from_mins(a.duration_minutes),
        Some(&day),
        20,
    );
    let slots: Vec<Value> = slots
        .into_iter()
        .map(|(x, y)| json!({ "start": graph_time(x), "end": graph_time(y) }))
        .collect();
    Ok(json!({
        "free": slots,
        "checked_events": events.len(),
        "time_zone": tz_name,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_reads_and_none_is_approval_required() {
        let mut names = std::collections::HashSet::new();
        for d in DEFS {
            assert!(names.insert(d.name), "{} twice", d.name);
            assert!(
                d.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{}",
                d.name
            );
            assert_eq!(d.risk, RiskTier::LowWrite, "{}", d.name);
            assert!(!d.approval_required, "{}", d.name);
            let schema = (d.schema)();
            assert_eq!(schema["type"], "object", "{}", d.name);
            assert_eq!(schema["additionalProperties"], false, "{}", d.name);
        }
    }

    #[test]
    fn arguments_are_checked() {
        assert!(range("2026-12-01T00:00:00Z", "2026-11-30T00:00:00Z", 31).is_err());
        assert!(range("2026-12-01T00:00:00Z", "2027-02-01T00:00:00Z", 31).is_err());
        assert!(range("tomorrow", "2027-02-01T00:00:00Z", 31).is_err());
        assert!(top(Some(0), 10, 25).is_err());
        assert!(top(Some(26), 10, 25).is_err());
        assert_eq!(top(None, 10, 25).unwrap(), 10);
        assert!(id("", "id").is_err());
        assert!(id("a\nb", "id").is_err());
        assert!(id("..", "id").is_err());
        assert!(id(" . ", "id").is_err());
        assert_eq!(id("a..b", "id").unwrap(), "a..b");
        assert!(args::<IdArgs>(json!({"id": "x", "extra": 1})).is_err());
        assert_eq!(
            graph_time("2026-12-01T09:00:00.5+01:00".parse().unwrap()),
            "2026-12-01T08:00:00Z"
        );
    }

    #[test]
    fn graph_keys_are_dropped_and_long_bodies_cut() {
        let v = tidy(json!({"@odata.context": "x", "value": [{"@odata.etag": "e", "id": "1"}]}));
        assert_eq!(v, json!({"value": [{"id": "1"}]}));
        let mut m = json!({"body": {"content": "x".repeat(MAX_BODY_CHARS + 5)}});
        cut_body(&mut m);
        assert!(m["body"]["content"].as_str().unwrap().ends_with("longer]"));
    }

    #[test]
    fn event_times_must_be_utc() {
        let ev = json!({"start": {"dateTime": "2026-12-01T09:00:00.0000000", "timeZone": "UTC"}});
        assert_eq!(
            event_time(&ev, "start"),
            Some("2026-12-01T09:00:00Z".parse().unwrap())
        );
        let other = json!({"start": {"dateTime": "2026-12-01T09:00:00", "timeZone": "Pacific Standard Time"}});
        assert_eq!(event_time(&other, "start"), None);
    }
}
