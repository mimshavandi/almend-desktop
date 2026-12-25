//! Tool search (ADR-0020 §5, R4, #512): when a run has more tools than its model handles
//! well, the model gets a few always-on tools plus `search_tools`, and finds the rest.
//!
//! [`SearchingTools`] wraps the run's executor, so every call still goes through it: the
//! approval gate, risk levels and narrowing are exactly as for any tool. It only changes
//! which tool schemas are sent:
//! - up to `cap` searchable tools: every tool, and no `search_tools`;
//! - more: the always-on tools, the ones found so far this run (at most `cap`, the latest
//!   kept), and `search_tools`. A found tool is offered from the next step on.
//!
//! Ranking is BM25 over each tool's name, description and input-schema property names and
//! descriptions. It's deterministic: the same tools and query give the same order.

use crate::tool::{BoxFuture, ToolContext, ToolExecutor, ToolOutput};
use dn_core::CoreError;
use dn_core::chat::{ToolCall, ToolSpec};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// The search tool's name.
pub const SEARCH_TOOL: &str = "search_tools";
/// How many tools one search offers.
pub const RESULTS: usize = 5;

/// The `search_tools` spec.
pub fn search_spec() -> ToolSpec {
    ToolSpec {
        name: SEARCH_TOOL.into(),
        description: "Find more tools. Only some tools are listed; describe what you want to \
            do in a few words, and the best matches become available from your next step."
            .into(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "What you want to do, in a few words (for example \"create a calendar event\")."
                }
            },
            "required": ["query"]
        }),
    }
}

/// Which of a run's tools are always offered (built-in tools, and those the chat's skill
/// names); the rest are searchable.
pub type AlwaysOn = Box<dyn Fn(&ToolSpec) -> bool + Send + Sync>;

pub struct SearchingTools<E> {
    inner: E,
    always_on: AlwaysOn,
    cap: usize,
    /// Tools found this run, oldest first; at most `cap`.
    found: Mutex<VecDeque<String>>,
}

impl<E: ToolExecutor> SearchingTools<E> {
    /// Wraps `inner`. `cap` is the most tool schemas the model gets besides the always-on
    /// ones (at least 1).
    pub fn new(inner: E, always_on: AlwaysOn, cap: usize) -> Self {
        Self {
            inner,
            always_on,
            cap: cap.max(1),
            found: Mutex::new(VecDeque::new()),
        }
    }

    /// Offers, from the first step, the searchable tools that best match `request` (at most
    /// the cap), as if the model had searched for them: a small model rarely calls
    /// `search_tools` first (Qwen3 8B found the right tool in 4 of 33 cases that needed one).
    /// `search_tools` stays offered for what the request didn't name.
    pub fn with_request(self, request: &str) -> Self {
        let all = self.inner.tools();
        if self.searching(&all) {
            let candidates: Vec<&ToolSpec> = all
                .iter()
                .filter(|s| !(self.always_on)(s) && s.name != SEARCH_TOOL)
                .collect();
            let mut found = self.found();
            for s in rank(&candidates, request, self.cap.min(RESULTS)) {
                found.push_back(s.name.clone());
            }
        }
        self
    }

    /// Whether this run searches: more of its tools are searchable than the cap. Up to the
    /// cap, every tool is offered, as the model can then see all of them.
    fn searching(&self, all: &[ToolSpec]) -> bool {
        all.iter()
            .filter(|s| !(self.always_on)(s) && s.name != SEARCH_TOOL)
            .count()
            > self.cap
    }

    fn found(&self) -> std::sync::MutexGuard<'_, VecDeque<String>> {
        self.found.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn search(&self, all: &[ToolSpec], query: &str) -> ToolOutput {
        let candidates: Vec<&ToolSpec> = all
            .iter()
            .filter(|s| !(self.always_on)(s) && s.name != SEARCH_TOOL)
            .collect();
        let hits = rank(&candidates, query, RESULTS);
        if hits.is_empty() {
            return ToolOutput::text(format!(
                "No tool matches \u{201c}{query}\u{201d}. Try other words."
            ));
        }
        let mut found = self.found();
        let mut lines = vec![format!(
            "Found {} tool{}; you can call {} from your next step:",
            hits.len(),
            if hits.len() == 1 { "" } else { "s" },
            if hits.len() == 1 { "it" } else { "them" }
        )];
        for s in hits {
            found.retain(|n| n != &s.name);
            found.push_back(s.name.clone());
            while found.len() > self.cap {
                found.pop_front();
            }
            lines.push(format!("- {}: {}", s.name, first_line(&s.description, 200)));
        }
        ToolOutput::text(lines.join("\n"))
    }
}

impl<E: ToolExecutor> ToolExecutor for SearchingTools<E> {
    fn is_own_tool(&self, name: &str) -> bool {
        self.inner.is_own_tool(name)
    }

    fn tools(&self) -> Vec<ToolSpec> {
        let all = self.inner.tools();
        if !self.searching(&all) {
            return all;
        }
        let found = self.found();
        let mut v: Vec<ToolSpec> = all
            .into_iter()
            .filter(|s| (self.always_on)(s) || found.contains(&s.name))
            .collect();
        v.push(search_spec());
        v
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        if call.name == SEARCH_TOOL {
            let all = self.inner.tools();
            let out = if !self.searching(&all) {
                ToolOutput::error("Every tool is already listed; there's nothing to search.")
            } else {
                match call.arguments.get("query").and_then(|q| q.as_str()) {
                    Some(q) if !q.trim().is_empty() => self.search(&all, q.trim()),
                    _ => ToolOutput::error("search_tools needs a `query`: what you want to do."),
                }
            };
            return Box::pin(std::future::ready(Ok(out)));
        }
        // Every other call goes through the run's own executor and its checks, offered or not.
        self.inner.execute(call, ctx)
    }
}

fn first_line(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= max {
        line.to_owned()
    } else {
        let mut s: String = line.chars().take(max).collect();
        s.push('…');
        s
    }
}

/// Lower-case words, split on anything that isn't a letter or digit (`create_issue`,
/// `mcp__github__list` → words), with a plural `s` dropped so "issues" finds "issue".
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let w = w.to_lowercase();
            match w.strip_suffix('s') {
                Some(stem) if stem.chars().count() >= 3 && !stem.ends_with('s') => stem.to_owned(),
                _ => w,
            }
        })
        .collect()
}

/// The words a tool is found by: its name (counted twice), description, and its schema's
/// property names and descriptions.
fn tool_words(s: &ToolSpec) -> Vec<String> {
    let mut v = words(&s.name);
    v.extend(words(&s.name));
    v.extend(words(&s.description));
    fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(props) = map.get("properties").and_then(|p| p.as_object()) {
                    for (name, prop) in props {
                        out.extend(words(name));
                        if let Some(d) = prop.get("description").and_then(|d| d.as_str()) {
                            out.extend(words(d));
                        }
                        walk(prop, out);
                    }
                }
                if let Some(items) = map.get("items") {
                    walk(items, out);
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(&s.input_schema, &mut v);
    v
}

/// The `k` best tools for `query` by BM25 (k1 1.2, b 0.75), best first; ties by name. Tools
/// that share no word with the query aren't returned.
pub fn rank<'t>(tools: &[&'t ToolSpec], query: &str, k: usize) -> Vec<&'t ToolSpec> {
    let docs: Vec<Vec<String>> = tools.iter().map(|s| tool_words(s)).collect();
    let n = docs.len() as f64;
    if docs.is_empty() {
        return Vec::new();
    }
    let avg = docs.iter().map(Vec::len).sum::<usize>() as f64 / n;
    let mut df: HashMap<&str, usize> = HashMap::new();
    for d in &docs {
        let mut seen: Vec<&str> = d.iter().map(String::as_str).collect();
        seen.sort_unstable();
        seen.dedup();
        for w in seen {
            *df.entry(w).or_default() += 1;
        }
    }
    let mut q = words(query);
    q.sort_unstable();
    q.dedup();
    let (k1, b) = (1.2, 0.75);
    let mut scored: Vec<(f64, &'t ToolSpec)> = docs
        .iter()
        .zip(tools)
        .filter_map(|(d, s)| {
            let len = d.len() as f64;
            let score: f64 = q
                .iter()
                .filter_map(|w| {
                    let tf = d.iter().filter(|x| *x == w).count() as f64;
                    let df = *df.get(w.as_str())? as f64;
                    (tf > 0.0).then(|| {
                        let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                        idf * tf * (k1 + 1.0) / (tf + k1 * (1.0 - b + b * len / avg.max(1.0)))
                    })
                })
                .sum();
            (score > 0.0).then_some((score, *s))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().take(k).map(|(_, s)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str, description: &str, props: serde_json::Value) -> ToolSpec {
        ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema: serde_json::json!({"type": "object", "properties": props}),
        }
    }

    fn catalogue() -> Vec<ToolSpec> {
        vec![
            spec(
                "artifact_create",
                "Create an artifact",
                serde_json::json!({}),
            ),
            spec(
                "mcp__github__create_issue",
                "Open a new issue in a repository",
                serde_json::json!({"title": {"type": "string"}, "repo": {"type": "string", "description": "owner/name"}}),
            ),
            spec(
                "mcp__github__list_pulls",
                "List pull requests",
                serde_json::json!({"repo": {}}),
            ),
            spec(
                "mcp__calendar__create_event",
                "Add an event to the calendar",
                serde_json::json!({"start": {"description": "when it starts"}, "attendees": {}}),
            ),
            spec(
                "mcp__mail__send",
                "Send an email",
                serde_json::json!({"to": {}, "subject": {}}),
            ),
            spec(
                "mcp__mail__search",
                "Search mailboxes for messages",
                serde_json::json!({"query": {}}),
            ),
            spec(
                "mcp__fs__read_file",
                "Read a file from disk",
                serde_json::json!({"path": {}}),
            ),
        ]
    }

    struct Fixed(Vec<ToolSpec>);
    impl ToolExecutor for Fixed {
        fn tools(&self) -> Vec<ToolSpec> {
            self.0.clone()
        }
        fn execute<'a>(
            &'a self,
            call: &'a ToolCall,
            _ctx: &'a ToolContext,
        ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
            let out = ToolOutput::text(format!("ran {}", call.name));
            Box::pin(std::future::ready(Ok(out)))
        }
    }

    fn ctx() -> ToolContext {
        ToolContext {
            agent_id: "a".into(),
            caller: "chat.reply".into(),
            conversation_id: None,
            run_id: dn_core::Id::new(),
            step: 0,
            cancel: crate::CancelToken::new(),
            allowed_tools: vec![],
            incognito: false,
            origins: Default::default(),
        }
    }

    fn builtin() -> AlwaysOn {
        Box::new(|s: &ToolSpec| !s.name.starts_with("mcp__"))
    }

    fn names(v: &[ToolSpec]) -> Vec<&str> {
        v.iter().map(|s| s.name.as_str()).collect()
    }

    fn call(name: &str, args: serde_json::Value) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: args,
        }
    }

    #[test]
    fn ranking_finds_tools_by_name_description_and_schema() {
        let all = catalogue();
        let refs: Vec<&ToolSpec> = all.iter().collect();
        let top = |q: &str| rank(&refs, q, 3).first().map(|s| s.name.clone());
        assert_eq!(
            top("open an issue").as_deref(),
            Some("mcp__github__create_issue")
        );
        assert_eq!(
            top("schedule a calendar event").as_deref(),
            Some("mcp__calendar__create_event")
        );
        assert_eq!(top("email someone").as_deref(), Some("mcp__mail__send"));
        assert_eq!(
            top("pull requests").as_deref(),
            Some("mcp__github__list_pulls")
        );
        // Through a schema property's description.
        assert_eq!(
            top("attendees").as_deref(),
            Some("mcp__calendar__create_event")
        );
        assert!(rank(&refs, "weather forecast", 3).is_empty());
        assert_eq!(
            rank(&refs, "create", 2),
            rank(&refs, "create", 2),
            "deterministic"
        );
    }

    #[tokio::test]
    async fn under_the_cap_nothing_changes_and_there_is_no_search() {
        let t = SearchingTools::new(Fixed(catalogue()), builtin(), 10);
        assert_eq!(names(&t.tools()), names(&catalogue()));
        let out = t
            .execute(
                &call(SEARCH_TOOL, serde_json::json!({"query": "x"})),
                &ctx(),
            )
            .await
            .unwrap();
        assert!(out.is_error);
    }

    #[tokio::test]
    async fn over_the_cap_with_nothing_searchable_nothing_changes_and_there_is_no_search() {
        // Only always-on tools: more than the cap, but nothing for `search_tools` to find.
        let own: Vec<ToolSpec> = catalogue()
            .into_iter()
            .filter(|s| !s.name.starts_with("mcp__"))
            .collect();
        let t = SearchingTools::new(Fixed(own.clone()), builtin(), 0);
        assert_eq!(names(&t.tools()), names(&own));
        assert!(!names(&t.tools()).contains(&SEARCH_TOOL));
    }

    #[tokio::test]
    async fn a_request_offers_its_best_matching_tools_from_the_first_step() {
        let t = SearchingTools::new(Fixed(catalogue()), builtin(), 2)
            .with_request("send an email to Ana");
        let offered = t.tools();
        assert!(
            names(&offered).contains(&"mcp__mail__send"),
            "{:?}",
            names(&offered)
        );
        assert!(names(&offered).contains(&SEARCH_TOOL));
        // A request that names nothing the tools do adds nothing; search is still there.
        let t = SearchingTools::new(Fixed(catalogue()), builtin(), 2).with_request("hello there");
        assert_eq!(names(&t.tools()), ["artifact_create", SEARCH_TOOL]);
        // Under the cap nothing is searched, so nothing is hidden or preselected.
        let t =
            SearchingTools::new(Fixed(catalogue()), builtin(), 50).with_request("send an email");
        assert_eq!(names(&t.tools()), names(&catalogue()));
    }

    #[tokio::test]
    async fn only_the_searchable_tools_count_against_the_cap() {
        // One always-on tool and six searchable ones: a cap of six hides nothing, a cap of
        // five hides the searchable ones behind search.
        let all = catalogue();
        let searchable = all.iter().filter(|s| s.name.starts_with("mcp__")).count();
        let t = SearchingTools::new(Fixed(all.clone()), builtin(), searchable);
        assert_eq!(names(&t.tools()), names(&all));
        let t = SearchingTools::new(Fixed(all), builtin(), searchable - 1);
        assert!(names(&t.tools()).contains(&SEARCH_TOOL));
    }

    #[tokio::test]
    async fn over_the_cap_tools_are_found_and_offered_from_the_next_step() {
        let t = SearchingTools::new(Fixed(catalogue()), builtin(), 2);
        assert_eq!(names(&t.tools()), ["artifact_create", SEARCH_TOOL]);
        let ctx = ctx();
        let out = t
            .execute(
                &call(SEARCH_TOOL, serde_json::json!({"query": "send an email"})),
                &ctx,
            )
            .await
            .unwrap();
        assert!(!out.is_error);
        let offered = t.tools();
        assert!(names(&offered).contains(&"mcp__mail__send"));
        assert!(names(&offered).contains(&SEARCH_TOOL));
        assert!(
            names(&offered).len() <= 2 + 2,
            "always-on + at most the cap + search"
        );
        // Found tools are capped, the latest kept.
        t.execute(
            &call(
                SEARCH_TOOL,
                serde_json::json!({"query": "github repository issue pull"}),
            ),
            &ctx,
        )
        .await
        .unwrap();
        let found: Vec<_> = t
            .tools()
            .into_iter()
            .filter(|s| s.name.starts_with("mcp__"))
            .collect();
        assert_eq!(found.len(), 2);
        // A call to a tool that isn't offered still goes through the run's executor.
        let out = t
            .execute(&call("mcp__fs__read_file", serde_json::json!({})), &ctx)
            .await
            .unwrap();
        assert_eq!(
            out.content,
            ToolOutput::text("ran mcp__fs__read_file").content
        );
        // A query is needed; no match says so.
        assert!(
            t.execute(&call(SEARCH_TOOL, serde_json::json!({})), &ctx)
                .await
                .unwrap()
                .is_error
        );
        let none = t
            .execute(
                &call(SEARCH_TOOL, serde_json::json!({"query": "weather"})),
                &ctx,
            )
            .await
            .unwrap();
        assert!(!none.is_error);
    }
}
