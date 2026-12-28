//! Activity as a summary on screen and a full log as a file (Settings › Activity).
//!
//! The file is JSON Lines: one call per line, newest first. A sensitive tool's row holds its
//! fingerprint and no arguments, unless the person keeps full text (the list's own rule:
//! the store keeps the text only then, so the export can't hold more than the list does).

use dn_tools::activity::{Entry, Outcome, Who};
use serde::Serialize;

/// Counts of what a filter matches.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub total: u64,
    pub by_result: Vec<ResultCount>,
    pub by_tool: Vec<ToolCount>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ResultCount {
    pub outcome: Outcome,
    pub count: u64,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ToolCount {
    /// With the title, what a tool is counted under: Almend's own artifact tools share one
    /// listed name and count as one line.
    pub server_id: String,
    pub title: String,
    pub count: u64,
}

impl Summary {
    pub fn add(&mut self, e: &Entry) {
        self.total += 1;
        match self.by_result.iter_mut().find(|r| r.outcome == e.outcome) {
            Some(r) => r.count += 1,
            None => self.by_result.push(ResultCount {
                outcome: e.outcome,
                count: 1,
            }),
        }
        match self
            .by_tool
            .iter_mut()
            .find(|t| t.server_id == e.server_id && t.title == e.title)
        {
            Some(t) => t.count += 1,
            None => self.by_tool.push(ToolCount {
                server_id: e.server_id.clone(),
                title: e.title.clone(),
                count: 1,
            }),
        }
    }

    /// Most used first, then by name, so the order is the same each time.
    pub fn finish(mut self) -> Self {
        self.by_tool
            .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.title.cmp(&b.title)));
        self.by_result.sort_by_key(|r| std::cmp::Reverse(r.count));
        self
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` (UTC) for a time in milliseconds since 1970.
fn iso_time(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// One call as a line of the file. Never the key that settles a waiting call.
pub fn line(e: &Entry, chat_title: Option<&str>) -> String {
    let who = match &e.who {
        Who::Chat { id } => serde_json::json!({"kind": "chat", "chat_id": id, "chat": chat_title}),
        Who::Addon { id, name, job } => {
            serde_json::json!({"kind": "addon", "id": id, "name": name, "job": job})
        }
    };
    serde_json::json!({
        "time": iso_time(e.at_ms),
        "at_ms": e.at_ms,
        "source": e.source,
        "tool": e.title,
        "capability_id": e.capability_id,
        "service": e.server_id,
        "risk": e.risk,
        "who": who,
        "approval": e.approval,
        "result": e.outcome,
        "reason": e.reason,
        "confirmed_by_you": e.confirmed,
        "arguments": e.arguments,
        "fingerprint": e.fingerprint,
        "output": e.output,
        "output_fingerprint": e.output_fingerprint,
        "via_device": e.via_device,
        // What the row's content came from: a line outlives a later revocation, so it says.
        "origins": (!e.origins.is_empty()).then(|| e.origins.to_json()).flatten(),
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_tools::activity::Approval;

    fn entry(id: i64, tool: &str, outcome: Outcome) -> Entry {
        Entry {
            id,
            at_ms: 1_767_225_600_000 + id,
            source: "local".into(),
            capability_id: format!("mcp.s.{tool}"),
            title: tool.into(),
            server_id: "s".into(),
            risk: "Read".into(),
            who: Who::Chat {
                id: Some("c1".into()),
            },
            approval: Some(Approval::Read),
            outcome,
            reason: None,
            arguments: Some("{\"q\":1}".into()),
            fingerprint: None,
            output: None,
            output_fingerprint: None,
            via_device: None,
            settle_key: Some("SECRET-KEY".into()),
            confirmed: false,
            answered_at_ms: None,
            origins: Default::default(),
        }
    }

    #[test]
    fn the_summary_counts_by_result_and_by_tool_most_used_first() {
        let mut s = Summary::default();
        for e in [
            entry(1, "b", Outcome::Done),
            entry(2, "a", Outcome::Done),
            entry(3, "b", Outcome::Failed),
        ] {
            s.add(&e);
        }
        let s = s.finish();
        assert_eq!(s.total, 3);
        assert_eq!(
            s.by_result[0],
            ResultCount {
                outcome: Outcome::Done,
                count: 2
            }
        );
        assert_eq!(s.by_tool[0].title, "b");
        assert_eq!(s.by_tool[0].count, 2);
    }

    #[test]
    fn tools_sharing_a_listed_name_count_as_one_line_but_other_services_do_not() {
        let mut s = Summary::default();
        let mut create = entry(1, "Make or change an artifact", Outcome::Done);
        create.capability_id = "artifact.create".into();
        let mut update = entry(2, "Make or change an artifact", Outcome::Done);
        update.capability_id = "artifact.update".into();
        let mut other = entry(3, "Make or change an artifact", Outcome::Done);
        other.server_id = "plugin:other".into();
        for e in [create, update, other] {
            s.add(&e);
        }
        let s = s.finish();
        assert_eq!(s.by_tool.len(), 2);
        assert_eq!(
            (s.by_tool[0].server_id.as_str(), s.by_tool[0].count),
            ("s", 2)
        );
        assert_eq!(s.by_tool[1].count, 1);
    }

    #[test]
    fn a_line_has_the_time_and_never_the_settle_key() {
        let l = line(&entry(0, "a", Outcome::Done), Some("Trip"));
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["time"], "2026-01-01T00:00:00Z");
        assert_eq!(v["result"], "done");
        assert_eq!(v["who"]["chat"], "Trip");
        assert!(!l.contains("SECRET-KEY"));
    }

    #[test]
    fn a_row_from_a_connected_service_says_where_it_came_from() {
        let mut e = entry(0, "a", Outcome::Done);
        e.origins = dn_core::origin::Origins::one(
            dn_core::origin::OriginId::mcp("mail").unwrap(),
            dn_core::origin::Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        let v: serde_json::Value = serde_json::from_str(&line(&e, None)).unwrap();
        assert!(v["origins"].as_str().unwrap().contains("mail"));
        let plain: serde_json::Value =
            serde_json::from_str(&line(&entry(0, "a", Outcome::Done), None)).unwrap();
        assert!(plain["origins"].is_null());
    }

    #[test]
    fn a_sensitive_row_exports_its_fingerprint_and_no_text() {
        let mut e = entry(0, "a", Outcome::Done);
        e.arguments = None;
        e.fingerprint = Some("0123456789abcdef".into());
        let v: serde_json::Value = serde_json::from_str(&line(&e, None)).unwrap();
        assert!(v["arguments"].is_null());
        assert_eq!(v["fingerprint"], "0123456789abcdef");
    }

    #[test]
    fn a_kept_result_and_a_result_fingerprint_are_exported_with_the_row() {
        let mut e = entry(0, "a", Outcome::Done);
        e.output = Some("{\"rows\":3}".into());
        e.output_fingerprint = Some("fedcba9876543210".into());
        let v: serde_json::Value = serde_json::from_str(&line(&e, None)).unwrap();
        assert_eq!(v["output"], "{\"rows\":3}");
        assert_eq!(v["output_fingerprint"], "fedcba9876543210");
        let none: serde_json::Value =
            serde_json::from_str(&line(&entry(0, "a", Outcome::Done), None)).unwrap();
        assert!(none["output"].is_null());
    }
}
