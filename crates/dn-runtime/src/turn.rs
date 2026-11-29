//! A run's requests through the assembler: dn-agent's per-step hook (ADR-0020 §2).

use crate::assemble::{AssembleError, Parts, assemble};
use crate::compact::{self, COMPACT_AT, Compaction, Compactor};
use crate::estimate::Estimator;
use crate::policy::{Overflow, Policy};
use dn_agent::{Built, RequestBuilder};
use dn_core::CoreError;
use dn_core::chat::{BoxFuture, ChatMessage, ChatModel, ChatRequest};
use dn_core::model::ModelRef;
use dn_core::run::TokenCount;
use std::sync::{Arc, Mutex};

/// The key a provider's estimates are calibrated under.
pub fn estimate_key(model: &ModelRef) -> String {
    match model {
        ModelRef::Byok { provider_id, .. } => format!("byok:{provider_id}"),
        ModelRef::Remote { endpoint_id, .. } => format!("remote:{endpoint_id}"),
        other => other.to_string(),
    }
}

/// Builds every step of one run with [`assemble`]. The run's history is the stored
/// conversation with the new input last: the first `turns` messages are the conversation,
/// the next is the input, and whatever the run adds comes after it.
pub struct TurnBuilder {
    model: Arc<dyn ChatModel>,
    policy: Policy,
    parts: Parts,
    turns: usize,
    estimator: Arc<Estimator>,
    key: String,
    /// The measure of the last request built, when it was estimated.
    last_units: Mutex<Option<f64>>,
    model_ref: ModelRef,
    compactor: Option<Arc<dyn Compactor>>,
    /// This run's compaction so far: the running summary and how many of the turns it
    /// covers, or that it failed while the chat still fitted (no second try).
    compacted: Mutex<Compacted>,
}

#[derive(Clone, Default)]
struct Compacted {
    summary: Option<String>,
    covers: usize,
    gave_up: bool,
}

impl TurnBuilder {
    /// `parts` holds the slots other than `turns`, `input` and `continuation`, which come
    /// from the run's messages; `turns` is how many of those are the earlier conversation.
    pub fn new(
        model: Arc<dyn ChatModel>,
        policy: Policy,
        parts: Parts,
        turns: usize,
        estimator: Arc<Estimator>,
        model_ref: &ModelRef,
    ) -> Self {
        Self {
            model,
            policy,
            parts,
            turns,
            estimator,
            key: estimate_key(model_ref),
            last_units: Mutex::new(None),
            model_ref: model_ref.clone(),
            compactor: None,
            compacted: Mutex::new(Compacted::default()),
        }
    }

    /// Summarises the oldest turns when the policy compacts ([`Overflow::Compact`]); `c`
    /// keeps the summary with the conversation.
    pub fn with_compactor(mut self, c: Arc<dyn Compactor>) -> Self {
        self.compactor = Some(c);
        self
    }

    /// The conversation's stored running summary, which covers its first `covers` turns.
    /// It's used while the whole conversation doesn't fit; once it does again (a model
    /// with a larger context), the compactor is told and the turns are read in full.
    pub fn with_summary(self, summary: String, covers: usize) -> Self {
        *self.compacted.lock().unwrap_or_else(|p| p.into_inner()) = Compacted {
            summary: Some(summary),
            covers,
            gave_up: false,
        };
        self
    }

    fn state(&self) -> Compacted {
        self.compacted
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Summarises `turns[..cut]` (after this run's earlier compaction) into a new running
    /// summary, keeps it through the compactor, and uses it for the rest of the run.
    async fn compact(
        &self,
        c: &dyn Compactor,
        state: &Compacted,
        turns: &[ChatMessage],
        cut: usize,
    ) -> Result<(), CoreError> {
        c.summarising();
        let previous = state.summary.as_deref().or(self.parts.summary.as_deref());
        let summary = compact::summarise(
            &*self.model,
            &self.model_ref,
            previous,
            &turns[..cut],
            &c.cancel(),
        )
        .await?;
        let next = Compaction {
            summary,
            covers: state.covers + cut,
        };
        c.save(&next)?;
        *self.compacted.lock().unwrap_or_else(|p| p.into_inner()) = Compacted {
            summary: Some(next.summary),
            covers: next.covers,
            gave_up: false,
        };
        Ok(())
    }
}

impl RequestBuilder for TurnBuilder {
    fn build<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        base: ChatRequest,
    ) -> BoxFuture<'a, Result<Built, CoreError>> {
        Box::pin(async move {
            let split = self.turns.min(messages.len());
            // At most two summaries for one step: the cut keeps the last exchange whole, so a
            // second pass only helps when the first left a long tail.
            let mut tries = 0;
            // A stored summary first: whether the whole conversation fits again without it.
            let state = self.state();
            if state.summary.is_some()
                && let Some(c) = self.compactor.as_deref()
            {
                let mut whole = self.parts.clone();
                whole.summary = None;
                whole.tools = base.tools.clone();
                whole.turns = messages[..split].to_vec();
                whole.input = messages.get(split).cloned();
                whole.continuation = messages.get(split + 1..).unwrap_or_default().to_vec();
                if let Ok(a) = assemble(
                    &*self.model,
                    &self.policy,
                    whole,
                    &base,
                    &self.estimator,
                    &self.key,
                )
                .await
                    && f64::from(a.context.used_tokens)
                        <= COMPACT_AT * f64::from(a.context.budget_tokens)
                    && a.dropped.is_empty()
                {
                    c.cleared()?;
                    *self.compacted.lock().unwrap_or_else(|p| p.into_inner()) =
                        Compacted::default();
                }
            }
            loop {
                let state = self.state();
                let skip = state.covers.min(split);
                let mut parts = self.parts.clone();
                if state.summary.is_some() {
                    parts.summary = state.summary.clone();
                }
                // The run's tools (the loop puts them in `base`); the assembler sorts them.
                parts.tools = base.tools.clone();
                parts.turns = messages[skip..split].to_vec();
                parts.input = messages.get(split).cloned();
                parts.continuation = messages.get(split + 1..).unwrap_or_default().to_vec();
                let turns = parts.turns.clone();
                let summarised = parts.summary.is_some();
                let r = assemble(
                    &*self.model,
                    &self.policy,
                    parts,
                    &base,
                    &self.estimator,
                    &self.key,
                )
                .await;
                // Summarise at 70% of the budget, or when it doesn't fit (ADR-0020 §3).
                let (over, budget, fits) = match &r {
                    Ok(a) => (
                        f64::from(a.context.used_tokens)
                            > COMPACT_AT * f64::from(a.context.budget_tokens),
                        a.context.budget_tokens,
                        true,
                    ),
                    Err(AssembleError::TooLong { budget, .. }) => (true, *budget, false),
                    Err(_) => (false, 0, false),
                };
                let compactor = self
                    .compactor
                    .as_deref()
                    .filter(|_| self.policy.overflow == Overflow::Compact)
                    .filter(|_| !(fits && state.gave_up));
                if let (true, Some(c), true) = (over, compactor, tries < 2)
                    && let Some(cut) = compact::cut(&turns, budget)
                {
                    tries += 1;
                    match self.compact(c, &state, &turns, cut).await {
                        Ok(()) => continue,
                        Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                        Err(e) if fits => {
                            c.summary_failed(&e);
                            self.compacted
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .gave_up = true;
                        }
                        Err(e) => return Err(compact::failed(&self.key, &e)),
                    }
                }
                let a = r?;
                *self.last_units.lock().unwrap_or_else(|p| p.into_inner()) =
                    (a.context.counted_by == TokenCount::Estimate).then_some(a.units);
                let mut context = a.context;
                context.compacted = summarised;
                return Ok(Built {
                    request: a.request,
                    context: Some(context),
                    dropped: a.dropped,
                });
            }
        })
    }

    fn reported(&self, input_tokens: u32) {
        let units = *self.last_units.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(u) = units {
            self.estimator.calibrate(&self.key, u, input_tokens);
        }
    }
}
