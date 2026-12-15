//! Approval gate (T-CON-03). Calls that need approval are sent to the UI as
//! [`ApprovalRequest`]s on an async channel; the UI answers each with an [`ApprovalDecision`].
//!
//! Policies (ADR-0006): `always_ask`, `ask_once_per_conversation` (an "allow for this chat"
//! answer is remembered for the conversation), `auto`.

use dn_core::Id;
use dn_core::capability::{ApprovalPolicy, ApprovalRequester, RiskTier};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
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

/// What the person allowed: the tool under the permission it had when they said yes, and when.
/// It applies only while the tool still has that risk and policy and the time hasn't run out.
#[derive(Debug, Clone)]
struct Grant {
    risk: RiskTier,
    policy: ApprovalPolicy,
    at: Instant,
    /// The scope's reset count when it was given: a grant from before a reset (the model
    /// changed) is void, even one held aside for an Undo.
    epoch: u64,
}

/// A grant taken out of the gate for an Undo. It keeps its permission and its age.
#[derive(Debug, Clone)]
pub struct HeldGrant((String, String), Grant);

#[derive(Debug)]
pub struct ApprovalGate {
    tx: mpsc::Sender<ApprovalRequest>,
    grants: Mutex<HashMap<(String, String), Grant>>,
    /// How many times each scope's grants were reset by [`Self::clear_conversation`].
    epochs: Mutex<HashMap<String, u64>>,
    grant_lifetime: Duration,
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
                epochs: Mutex::new(HashMap::new()),
                grant_lifetime: DEFAULT_GRANT_LIFETIME,
                timeout: Some(DEFAULT_APPROVAL_TIMEOUT),
            },
            rx,
        )
    }

    /// Deny when the user doesn't answer in time. Default: [`DEFAULT_APPROVAL_TIMEOUT`].
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    fn epoch(&self, scope: &str) -> u64 {
        self.epochs
            .lock()
            .map_or(0, |e| e.get(scope).copied().unwrap_or(0))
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
                    && grant.policy == policy
                    && grant.epoch == self.epoch(conversation_id)
                    && grant.at.elapsed() < self.grant_lifetime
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
                    .filter(|((scope, _), grant)| grant.epoch == self.epoch(scope)),
            );
        }
    }

    /// Forget every "allow for this chat" grant ("Delete all local data").
    pub fn clear_all(&self) {
        if let Ok(mut g) = self.grants.lock() {
            g.clear();
        }
    }

    /// Ask if the policy requires it and wait for the answer. A prompt with
    /// `approval_required` always asks, whatever its policy and grants say, and only a plain
    /// Allow once approves it.
    pub async fn check(&self, prompt: ApprovalPrompt) -> GateOutcome {
        let required = prompt.approval_required;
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
                    && let Ok(mut g) = self.grants.lock()
                {
                    g.insert(
                        key,
                        Grant {
                            risk,
                            policy,
                            at: Instant::now(),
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
            policy: ApprovalPolicy::AskOncePerConversation,
            at: Instant::now(),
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

    #[test]
    fn a_grant_ends_after_its_lifetime() {
        let (gate, _rx) = ApprovalGate::new(1);
        let gate = gate.with_grant_lifetime(Duration::from_millis(30));
        gate.grants
            .lock()
            .unwrap()
            .insert(("c1".into(), "mcp.fs.write_file".into()), grant());
        let ask = ApprovalPolicy::AskOncePerConversation;
        assert!(gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::LowWrite));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::LowWrite));
        assert!(
            gate.grants.lock().unwrap().is_empty(),
            "dropped, not just ignored"
        );
    }

    #[test]
    fn a_grant_is_for_the_risk_and_policy_it_was_given_under() {
        let (gate, _rx) = ApprovalGate::new(1);
        let key = ("c1".to_owned(), "mcp.fs.write_file".to_owned());
        let ask = ApprovalPolicy::AskOncePerConversation;
        gate.grants.lock().unwrap().insert(key.clone(), grant());
        // The risk went up: it asks, and the old grant is gone for good.
        assert!(!gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::ExternalWrite));
        assert!(!gate.is_satisfied("c1", "mcp.fs.write_file", ask, RiskTier::LowWrite));
        // The policy changed to auto and back to ask once: the old grant doesn't return.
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
