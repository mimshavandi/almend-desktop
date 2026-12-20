//! Approval gate (T-CON-03). Calls that need approval are sent to the UI as
//! [`ApprovalRequest`]s on an async channel; the UI answers each with an [`ApprovalDecision`].
//!
//! Policies (ADR-0006): `always_ask`, `ask_once_per_conversation` (an "allow for this chat"
//! answer is remembered for the conversation), `auto`.

use dn_core::Id;
use dn_core::capability::{ApprovalPolicy, ApprovalRequester, RiskTier};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{mpsc, oneshot};

/// How long a call waits for an answer before it is denied (unless changed with
/// [`ApprovalGate::with_timeout`]).
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// Run this call once.
    Approve,
    /// Run, and don't ask again for this capability in this conversation
    /// (only honoured for `ask_once_per_conversation`; `always_ask` asks every time).
    ApproveForConversation,
    Deny,
}

/// What kind of outside content a chat read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadKind {
    /// A tool server the person added or connected.
    ToolServer,
    /// An add-on.
    Addon,
    /// The model provider's own web search.
    WebSearch,
}

impl ReadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToolServer => "tool_server",
            Self::Addon => "addon",
            Self::WebSearch => "web_search",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "tool_server" => Self::ToolServer,
            "addon" => Self::Addon,
            "web_search" => Self::WebSearch,
            _ => return None,
        })
    }
}

/// Where outside content a chat read came from: the kind, and our own record of the name
/// (the name the person gave the server, or the add-on's id), never text a server supplied
/// and never what was read (ADR-0033 §3.5).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReadSource {
    pub kind: ReadKind,
    pub name: String,
}

/// Which standing choice was paused for a call because the chat read from outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PausedChoice {
    /// "Allow 8 hours": the person allowed the tool for this chat.
    ChatGrant,
    /// The tool is set to run without asking.
    RunWithoutAsking,
}

/// Where a secret was found that makes a call ask (#1244).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretIn {
    /// In the arguments the model wants to send to the tool.
    Arguments,
    /// In what the tool returned: asked before it goes to the model or is stored.
    Result,
}

/// How many distinct sources a chat's record keeps; the rest still count as read.
const MAX_READ_SOURCES: usize = 20;
/// The longest server or tool name kept for a source.
const MAX_SOURCE_NAME: usize = 80;

/// Serializable part of a request, for the UI (Tauri event payload).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovalPrompt {
    pub request_id: Id,
    /// Grant scope: `conv:<conversation id>`, or `run:<run id>` for runs without a chat.
    /// "Allow for this chat" grants are remembered per scope.
    pub scope: String,
    pub capability_id: String,
    pub title: String,
    pub description: String,
    pub risk: RiskTier,
    pub policy: ApprovalPolicy,
    /// The exact arguments the tool will receive. The UI must show these: the model may have
    /// been prompt-injected (docs/security/mcp-tools.md).
    pub arguments: serde_json::Value,
    /// Who asked: the chat's model, or an add-on (and its job). The UI names an add-on on
    /// the prompt, so its request never looks like the model's own (ADR-0013 §4).
    #[serde(default)]
    pub requester: ApprovalRequester,
    /// The tool always needs a fresh approval (ADR-0013 §9.4): the card offers Allow once
    /// and Deny only. "Always allow in this chat" isn't offered, and isn't accepted.
    #[serde(default)]
    pub approval_required: bool,
    /// What the chat had read from outside when this call was made (ADR-0033 §3.5). When
    /// it is not empty and the call is above `LowWrite`, the call always asks: a chat grant
    /// is paused for it and "Always allow in this chat" isn't offered or accepted.
    #[serde(default)]
    pub read: Vec<ReadSource>,
    /// The standing choice that was paused for this call because of `read`. The card names it.
    #[serde(default)]
    pub paused: Option<PausedChoice>,
    /// A key, token or password was found in the arguments, or in the result (then this is
    /// the question "let this result through?"). The call always asks, whatever its policy,
    /// risk and grants say (#1244).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretIn>,
}

impl ApprovalPrompt {
    /// The call asks again whatever the policy and grants say.
    pub fn asks_fresh(&self) -> bool {
        self.approval_required
            || self.secret.is_some()
            || (!self.read.is_empty() && self.risk > RiskTier::LowWrite)
    }
}

/// A pending approval. Dropping it without answering counts as `Deny`.
#[derive(Debug)]
pub struct ApprovalRequest {
    pub prompt: ApprovalPrompt,
    responder: oneshot::Sender<ApprovalDecision>,
}

impl ApprovalRequest {
    /// Delivers the answer. Returns `false` when the waiting call is already gone (timed
    /// out, cancelled): the decision had no effect and the UI must say so.
    pub fn respond(self, decision: ApprovalDecision) -> bool {
        self.responder.send(decision).is_ok()
    }

    /// The waiting call is gone (timed out, cancelled or its run ended): answering it now
    /// has no effect.
    pub fn is_closed(&self) -> bool {
        self.responder.is_closed()
    }
}

/// What the gate concluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateOutcome {
    /// Allowed without asking (policy `auto` or a remembered grant).
    AutoAllowed,
    Approved,
    Denied,
    /// No answer within the timeout, or the UI side is gone.
    Unanswered,
    /// "Always allow in this chat" for a tool that always needs a fresh approval: not
    /// accepted, so the call doesn't run (ADR-0013 §9.4).
    StandingRefused,
}

impl GateOutcome {
    pub fn allowed(self) -> bool {
        matches!(self, Self::AutoAllowed | Self::Approved)
    }
}

/// How long "Allow for this chat" lasts (8 hours).
pub const DEFAULT_GRANT_LIFETIME: Duration = Duration::from_secs(8 * 60 * 60);

/// The two clocks a grant's age is read from. The monotonic one doesn't count system sleep on
/// macOS and Linux; the wall clock does, but can be set back. A grant is over when either says
/// it is.
#[derive(Clone, Copy, Debug)]
pub struct Now {
    pub mono: Instant,
    pub wall: SystemTime,
}

impl Now {
    pub fn system() -> Self {
        Self {
            mono: Instant::now(),
            wall: SystemTime::now(),
        }
    }
}

#[derive(Clone)]
struct Clock(Arc<dyn Fn() -> Now + Send + Sync>);

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clock")
    }
}

/// What the person allowed: the tool under the risk it had when they said yes, and when.
/// It applies only while the tool still has that risk and the time hasn't run out.
#[derive(Clone, Debug)]
struct Grant {
    risk: RiskTier,
    at: Now,
    /// The scope's reset count when it was given: a grant from before a reset (the model
    /// changed) is void, even one held aside for an Undo.
    epoch: u64,
}

/// A grant taken out of the gate for an Undo. It keeps its permission and its age.
#[derive(Debug, Clone)]
pub struct HeldGrant((String, String), Grant);

impl HeldGrant {
    /// The chat it was given in (`conv:<id>`).
    pub fn scope(&self) -> &str {
        &self.0.0
    }
}

#[derive(Debug)]
pub struct ApprovalGate {
    tx: mpsc::Sender<ApprovalRequest>,
    grants: Mutex<HashMap<(String, String), Grant>>,
    /// What each scope has read from outside, for the rest of the chat (ADR-0033 §3.5).
    /// Not cleared by [`Self::clear_conversation`]: resetting "allow for this chat" doesn't
    /// make a chat's earlier reading go away.
    reads: Mutex<HashMap<String, Vec<ReadSource>>>,
    /// How many times each scope's grants were reset by [`Self::clear_conversation`].
    epochs: Mutex<HashMap<String, u64>>,
    /// How many times every scope was reset at once ([`Self::clear_all`]).
    all_epoch: Mutex<u64>,
    grant_lifetime: Duration,
    clock: Clock,
    timeout: Option<Duration>,
}

impl ApprovalGate {
    /// Create a gate and the receiver the UI drains.
    pub fn new(buffer: usize) -> (Self, mpsc::Receiver<ApprovalRequest>) {
        let (tx, rx) = mpsc::channel(buffer.max(1));
        (
            Self {
                tx,
                grants: Mutex::new(HashMap::new()),
                reads: Mutex::new(HashMap::new()),
                epochs: Mutex::new(HashMap::new()),
                all_epoch: Mutex::new(0),
                grant_lifetime: DEFAULT_GRANT_LIFETIME,
                clock: Clock(Arc::new(Now::system)),
                timeout: Some(DEFAULT_APPROVAL_TIMEOUT),
            },
            rx,
        )
    }

    /// Records that `scope` has read outside content from `source`. From now on its calls
    /// above `LowWrite` ask again (ADR-0033 §3.5). A source is kept once.
    pub fn note_read(&self, scope: &str, mut source: ReadSource) -> bool {
        // Names are kept short for the card (by characters, not bytes).
        source.name = source.name.chars().take(MAX_SOURCE_NAME).collect();
        let Ok(mut r) = self.reads.lock() else {
            return false;
        };
        let list = r.entry(scope.to_owned()).or_default();
        if list.len() < MAX_READ_SOURCES && !list.contains(&source) {
            list.push(source);
            return true;
        }
        false
    }

    /// What `scope` has read from outside, oldest first. A poisoned lock reads as "read
    /// something", so the call asks rather than runs on a standing choice.
    pub fn reads(&self, scope: &str) -> Vec<ReadSource> {
        match self.reads.lock() {
            Ok(r) => r.get(scope).cloned().unwrap_or_default(),
            Err(_) => vec![ReadSource {
                kind: ReadKind::ToolServer,
                name: "unknown".into(),
            }],
        }
    }

    /// Forgets everything every chat read ("Delete all local data").
    pub fn forget_all_reads(&self) {
        if let Ok(mut r) = self.reads.lock() {
            r.clear();
        }
    }

    /// Takes back one source whose record couldn't be saved, so the next read tries again.
    pub fn unnote_read(&self, scope: &str, source: &ReadSource) {
        if let Ok(mut r) = self.reads.lock()
            && let Some(list) = r.get_mut(scope)
        {
            list.retain(|s| s != source);
        }
    }

    /// Forgets what `scope` read: only for a chat that was deleted.
    pub fn forget_reads(&self, scope: &str) {
        if let Ok(mut r) = self.reads.lock() {
            r.remove(scope);
        }
    }

    /// Deny when the user doesn't answer in time. Default: [`DEFAULT_APPROVAL_TIMEOUT`].
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Reads the time from `clock` instead of the system's (tests).
    #[cfg(any(test, feature = "test-seams"))]
    pub fn with_clock(mut self, clock: impl Fn() -> Now + Send + Sync + 'static) -> Self {
        self.clock = Clock(Arc::new(clock));
        self
    }

    /// The scope's reset count. `None` when it can't be read: a grant is then void, never
    /// kept.
    fn epoch(&self, scope: &str) -> Option<u64> {
        let all = *self.all_epoch.lock().ok()?;
        let own = self.epochs.lock().ok()?.get(scope).copied().unwrap_or(0);
        Some(all + own)
    }

    /// Whether `grant` has run out: 8 hours on the monotonic clock, or on the wall clock when
    /// that went forward (system sleep). A wall clock set back doesn't lengthen it.
    fn expired(&self, grant: &Grant) -> bool {
        let now = (self.clock.0)();
        now.mono.saturating_duration_since(grant.at.mono) >= self.grant_lifetime
            || now
                .wall
                .duration_since(grant.at.wall)
                .is_ok_and(|d| d >= self.grant_lifetime)
    }

    /// How long a chat grant lasts. Default: [`DEFAULT_GRANT_LIFETIME`].
    pub fn with_grant_lifetime(mut self, lifetime: Duration) -> Self {
        self.grant_lifetime = lifetime;
        self
    }

    /// True when a call would run without asking. A chat grant counts only for the risk and
    /// policy the tool had when it was given, and for [`DEFAULT_GRANT_LIFETIME`]; an old or
    /// mismatched grant is dropped here, and the call asks again.
    pub fn is_satisfied(
        &self,
        conversation_id: &str,
        capability_id: &str,
        policy: ApprovalPolicy,
        risk: RiskTier,
    ) -> bool {
        match policy {
            ApprovalPolicy::Auto => true,
            ApprovalPolicy::AlwaysAsk => false,
            ApprovalPolicy::AskOncePerConversation => {
                let Ok(mut g) = self.grants.lock() else {
                    return false;
                };
                let key = (conversation_id.to_owned(), capability_id.to_owned());
                let Some(grant) = g.get(&key) else {
                    return false;
                };
                if grant.risk == risk
                    && self.epoch(conversation_id) == Some(grant.epoch)
                    && !self.expired(grant)
                {
                    return true;
                }
                g.remove(&key);
                false
            }
        }
    }

    /// Forget "allow for this chat" grants for a scope (`CallContext::scope()`, e.g. when the
    /// conversation is closed).
    /// Returns how many it forgot.
    pub fn clear_conversation(&self, conversation_id: &str) -> usize {
        if let Ok(mut e) = self.epochs.lock() {
            *e.entry(conversation_id.to_owned()).or_default() += 1;
        }
        let Ok(mut g) = self.grants.lock() else {
            return 0;
        };
        let before = g.len();
        g.retain(|(c, _), _| c != conversation_id);
        before - g.len()
    }

    /// Forgets the "allow for this chat" grant of one capability in one scope, if any.
    pub fn forget_grant(&self, scope: &str, capability_id: &str) {
        if let Ok(mut g) = self.grants.lock() {
            g.remove(&(scope.to_owned(), capability_id.to_owned()));
        }
    }

    /// Forgets the grants of one capability in every scope: its permission changed, so what
    /// the person allowed no longer applies.
    pub fn forget_capability(&self, capability_id: &str) {
        if let Ok(mut g) = self.grants.lock() {
            g.retain(|(_, cap), _| cap != capability_id);
        }
    }

    /// Forget "allow for this chat" grants for capabilities starting with `prefix` (e.g.
    /// `mcp.<server>.` when a server is removed or points somewhere new).
    pub fn clear_capability_prefix(&self, prefix: &str) {
        if let Ok(mut g) = self.grants.lock() {
            g.retain(|(_, cap), _| !cap.starts_with(prefix));
        }
    }

    /// Like [`Self::clear_capability_prefix`], and returns the grants it forgot as
    /// [`HeldGrant`]s, so an Undo can put them back ([`Self::restore_grants`]).
    /// A poisoned lock forgets nothing it can return: the calls then ask again.
    pub fn take_capability_prefix(&self, prefix: &str) -> Vec<HeldGrant> {
        let Ok(mut g) = self.grants.lock() else {
            return Vec::new();
        };
        let taken: Vec<HeldGrant> = g
            .iter()
            .filter(|((_, cap), _)| cap.starts_with(prefix))
            .map(|(key, grant)| HeldGrant(key.clone(), grant.clone()))
            .collect();
        g.retain(|(_, cap), _| !cap.starts_with(prefix));
        taken
    }

    /// Puts back grants returned by [`Self::take_capability_prefix`] (Undo of a removal).
    pub fn restore_grants(&self, grants: impl IntoIterator<Item = HeldGrant>) {
        if let Ok(mut g) = self.grants.lock() {
            g.extend(
                grants
                    .into_iter()
                    .map(|HeldGrant(key, grant)| (key, grant))
                    .filter(|((scope, _), grant)| self.epoch(scope) == Some(grant.epoch)),
            );
        }
    }

    /// Forget every "allow for this chat" grant ("Delete all local data").
    pub fn clear_all(&self) {
        if let Ok(mut all) = self.all_epoch.lock() {
            *all += 1;
        }
        if let Ok(mut g) = self.grants.lock() {
            g.clear();
        }
    }

    /// Ask if the policy requires it and wait for the answer. A prompt with
    /// `approval_required` always asks, whatever its policy and grants say, and only a plain
    /// Allow once approves it.
    pub async fn check(&self, prompt: ApprovalPrompt) -> GateOutcome {
        let required = prompt.asks_fresh();
        if !required
            && self.is_satisfied(
                &prompt.scope,
                &prompt.capability_id,
                prompt.policy,
                prompt.risk,
            )
        {
            return GateOutcome::AutoAllowed;
        }
        let key = (prompt.scope.clone(), prompt.capability_id.clone());
        let policy = prompt.policy;
        let risk = prompt.risk;
        let epoch = self.epoch(&prompt.scope);
        let now = (self.clock.0)();
        let (responder, answer) = oneshot::channel();
        if self
            .tx
            .send(ApprovalRequest { prompt, responder })
            .await
            .is_err()
        {
            return GateOutcome::Unanswered;
        }
        let decision = match self.timeout {
            Some(t) => match tokio::time::timeout(t, answer).await {
                Ok(r) => r.ok(),
                Err(_) => None,
            },
            None => answer.await.ok(),
        };
        match decision {
            Some(ApprovalDecision::Approve) => GateOutcome::Approved,
            Some(ApprovalDecision::ApproveForConversation) if required => {
                GateOutcome::StandingRefused
            }
            Some(ApprovalDecision::ApproveForConversation) => {
                if policy == ApprovalPolicy::AskOncePerConversation
                    && let Some(epoch) = epoch
                    && let Ok(mut g) = self.grants.lock()
                {
                    g.insert(
                        key,
                        Grant {
                            risk,
                            at: now,
                            epoch,
                        },
                    );
                }
                GateOutcome::Approved
            }
            Some(ApprovalDecision::Deny) => GateOutcome::Denied,
            None => GateOutcome::Unanswered,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn request_reports_closed_after_timeout() {
        let (gate, mut rx) = ApprovalGate::new(1);
        let gate = gate.with_timeout(Duration::from_millis(20));
        let check =
            tokio::spawn(async move { gate.check(prompt(ApprovalPolicy::AlwaysAsk)).await });
        let req = rx.recv().await.unwrap();
        assert!(!req.is_closed());
        assert_eq!(check.await.unwrap(), GateOutcome::Unanswered);
        assert!(req.is_closed());
        assert!(
            !req.respond(ApprovalDecision::Approve),
            "a late answer has no effect"
        );
    }

    fn grant() -> Grant {
        Grant {
            risk: RiskTier::LowWrite,
            at: Now::system(),
            epoch: 0,
        }
    }

    fn prompt(policy: ApprovalPolicy) -> ApprovalPrompt {
        ApprovalPrompt {
            request_id: Id::new(),
            scope: "c1".into(),
            capability_id: "mcp.fs.write_file".into(),
            title: "write_file".into(),
            description: String::new(),
            risk: RiskTier::LowWrite,
            policy,
            arguments: serde_json::json!({}),
            requester: ApprovalRequester::Model,
            approval_required: false,
            read: Vec::new(),
            paused: None,
            secret: None,
        }
    }

    #[tokio::test]
    async fn approval_required_always_asks_and_refuses_always_allow() {
        let (gate, mut rx) = ApprovalGate::new(4);
        let gate = std::sync::Arc::new(gate);
        let required = || ApprovalPrompt {
            approval_required: true,
            ..prompt(ApprovalPolicy::Auto)
        };
        // Even with policy `auto`, it asks.
        let g = gate.clone();
        let check = tokio::spawn(async move { g.check(required()).await });
        let req = rx.recv().await.unwrap();
        assert!(req.prompt.approval_required);
        req.respond(ApprovalDecision::ApproveForConversation);
        assert_eq!(check.await.unwrap(), GateOutcome::StandingRefused);
        // Nothing was remembered: it asks again, and Allow once approves.
        let g = gate.clone();
        let check = tokio::spawn(async move { g.check(required()).await });
        rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
        assert_eq!(check.await.unwrap(), GateOutcome::Approved);
    }

    #[tokio::test]
    async fn ask_once_remembers_grant() {
        let (gate, mut rx) = ApprovalGate::new(4);
        let ui = tokio::spawn(async move {
            let req = rx.recv().await.unwrap();
            assert_eq!(req.prompt.capability_id, "mcp.fs.write_file");
            assert!(req.respond(ApprovalDecision::ApproveForConversation));
            rx
        });
        assert_eq!(
            gate.check(prompt(ApprovalPolicy::AskOncePerConversation))
                .await,
            GateOutcome::Approved
        );
        let _rx = ui.await.unwrap();
        assert_eq!(
            gate.check(prompt(ApprovalPolicy::AskOncePerConversation))
                .await,
            GateOutcome::AutoAllowed
        );
        gate.clear_conversation("c1");
        assert!(!gate.is_satisfied(
            "c1",
            "mcp.fs.write_file",
            ApprovalPolicy::AskOncePerConversation,
            RiskTier::LowWrite
        ));
    }

    /// A gate whose clock the test moves: `(monotonic, wall)` offsets from a fixed start.
    fn gate_with_clock() -> (ApprovalGate, std::sync::Arc<Mutex<(Duration, i64)>>) {
        let (gate, _rx) = ApprovalGate::new(1);
        let start = Now::system();
        let offsets = std::sync::Arc::new(Mutex::new((Duration::ZERO, 0_i64)));
        let o = offsets.clone();
        let gate = gate.with_clock(move || {
            let (mono, wall) = *o.lock().unwrap();
            Now {
                mono: start.mono + mono,
                wall: if wall >= 0 {
                    start.wall + Duration::from_secs(wall as u64)
                } else {
                    start.wall - Duration::from_secs(wall.unsigned_abs())
                },
            }
        });
        gate.grants.lock().unwrap().insert(
            ("c1".into(), "mcp.fs.write_file".into()),
            Grant {
                risk: RiskTier::LowWrite,
                at: Now {
                    mono: start.mono,
                    wall: start.wall,
                },
                epoch: 0,
            },
        );
        (gate, offsets)
    }

    fn live(gate: &ApprovalGate) -> bool {
        gate.is_satisfied(
            "c1",
            "mcp.fs.write_file",
            ApprovalPolicy::AskOncePerConversation,
            RiskTier::LowWrite,
        )
    }

    const HOUR: u64 = 3600;

    #[test]
    fn a_grant_ends_after_eight_hours() {
        let (gate, at) = gate_with_clock();
        *at.lock().unwrap() = (Duration::from_secs(8 * HOUR - 60), 8 * HOUR as i64 - 60);
        assert!(live(&gate));
        *at.lock().unwrap() = (Duration::from_secs(8 * HOUR), 8 * HOUR as i64);
        assert!(!live(&gate));
        assert!(
            gate.grants.lock().unwrap().is_empty(),
            "dropped, not just ignored"
        );
    }

    #[test]
    fn system_sleep_counts_toward_the_eight_hours() {
        // The monotonic clock stood still while the computer slept; the wall clock didn't.
        let (gate, at) = gate_with_clock();
        *at.lock().unwrap() = (Duration::from_secs(60), 9 * HOUR as i64);
        assert!(!live(&gate));
    }

    #[test]
    fn a_wall_clock_set_back_doesnt_lengthen_a_grant() {
        let (gate, at) = gate_with_clock();
        *at.lock().unwrap() = (Duration::from_secs(9 * HOUR), -(2 * HOUR as i64));
        assert!(!live(&gate), "the monotonic clock says it is over");
        // And a wall clock set back doesn't end it early either.
        let (gate, at) = gate_with_clock();
        *at.lock().unwrap() = (Duration::from_secs(60), -(2 * HOUR as i64));
        assert!(live(&gate));
    }

    #[test]
    fn a_grant_whose_reset_count_cant_be_read_is_void() {
        let (gate, _rx) = ApprovalGate::new(1);
        gate.grants
            .lock()
            .unwrap()
            .insert(("c1".into(), "mcp.fs.write_file".into()), grant());
        let held = gate.take_capability_prefix("mcp.fs.");
        let gate = std::sync::Arc::new(gate);
        let g = gate.clone();
        let _ = std::thread::spawn(move || {
            let _held = g.epochs.lock().unwrap();
            panic!("poison the reset counts");
        })
        .join();
        gate.restore_grants(held);
        assert!(!live(&gate), "restored with an unreadable count");
        gate.grants
            .lock()
            .unwrap()
            .insert(("c1".into(), "mcp.fs.write_file".into()), grant());
        assert!(!live(&gate), "a grant is void when its count can't be read");
    }

    #[test]
    fn a_grant_is_for_the_risk_it_was_given_under() {
        let (gate, _rx) = ApprovalGate::new(1);
        let key = ("c1".to_owned(), "mcp.fs.write_file".to_owned());
        let ask = ApprovalPolicy::AskOncePerConversation;
        gate.grants.lock().unwrap().insert(key.clone(), grant());
        // The risk went up: it asks, and the old grant is gone for good.
        assert!(!gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::ExternalWrite));
        assert!(!gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::LowWrite));
        // `Auto` needs no grant at all; it doesn't read or keep one.
        gate.grants.lock().unwrap().insert(key, grant());
        assert!(gate.is_satisfied(
            "c1",
            "mcp.fs.write_file",
            ApprovalPolicy::Auto,
            RiskTier::LowWrite
        ));
        assert!(gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::LowWrite));
    }

    #[test]
    fn a_grant_held_for_undo_is_void_after_its_chat_was_reset() {
        let (gate, _rx) = ApprovalGate::new(1);
        gate.grants
            .lock()
            .unwrap()
            .insert(("c1".into(), "mcp.fs.write_file".into()), grant());
        let held = gate.take_capability_prefix("mcp.fs.");
        assert_eq!(held.len(), 1);
        // The chat's model changed while the server was removed.
        gate.clear_conversation("c1");
        gate.restore_grants(held);
        assert!(!gate.is_satisfied(
            "c1",
            "mcp.fs.write_file",
            ApprovalPolicy::AskOncePerConversation,
            RiskTier::LowWrite
        ));
    }

    #[test]
    fn a_grant_held_for_undo_is_void_after_every_chat_was_reset() {
        let (gate, _rx) = ApprovalGate::new(1);
        gate.grants
            .lock()
            .unwrap()
            .insert(("c1".into(), "mcp.fs.write_file".into()), grant());
        let held = gate.take_capability_prefix("mcp.fs.");
        gate.clear_all();
        gate.restore_grants(held);
        assert!(!gate.is_satisfied(
            "c1",
            "mcp.fs.write_file",
            ApprovalPolicy::AskOncePerConversation,
            RiskTier::LowWrite
        ));
    }

    #[test]
    fn clearing_a_server_prefix_keeps_other_grants() {
        let (gate, _rx) = ApprovalGate::new(1);
        {
            let mut g = gate.grants.lock().unwrap();
            g.insert(("c1".into(), "mcp.fs.write_file".into()), grant());
            g.insert(("c2".into(), "mcp.fs.delete".into()), grant());
            g.insert(("c1".into(), "mcp.fsx.write".into()), grant());
        }
        gate.clear_capability_prefix("mcp.fs.");
        let ask = ApprovalPolicy::AskOncePerConversation;
        assert!(!gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::LowWrite));
        assert!(!gate.is_satisfied("c2", "mcp.fs.delete", ask, RiskTier::LowWrite));
        assert!(
            gate.is_satisfied("c1", "mcp.fsx.write", ask, RiskTier::LowWrite),
            "other server kept"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn default_timeout_denies_after_ten_minutes() {
        let (gate, mut rx) = ApprovalGate::new(4);
        assert_eq!(gate.timeout, Some(DEFAULT_APPROVAL_TIMEOUT));
        let _ui = tokio::spawn(async move {
            let _req = rx.recv().await; // never answered
            std::future::pending::<()>().await;
        });
        // Paused clock: the runtime auto-advances to the 10-minute deadline.
        assert_eq!(
            gate.check(prompt(ApprovalPolicy::AlwaysAsk)).await,
            GateOutcome::Unanswered
        );
    }

    #[tokio::test]
    async fn dropped_request_and_timeout_deny() {
        let (gate, mut rx) = ApprovalGate::new(4);
        let gate = gate.with_timeout(Duration::from_millis(50));
        tokio::spawn(async move {
            let req = rx.recv().await.unwrap();
            drop(req);
            let _keep = rx.recv().await;
        });
        assert_eq!(
            gate.check(prompt(ApprovalPolicy::AlwaysAsk)).await,
            GateOutcome::Unanswered
        );
        assert_eq!(
            gate.check(prompt(ApprovalPolicy::Auto)).await,
            GateOutcome::AutoAllowed
        );
    }
}
