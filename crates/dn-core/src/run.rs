//! What one run (one or more model calls for one request) did: the typed run result of
//! ADR-0020 §8. Every surface gets one, stores it, and the eval suite reads it.
//!
//! [`RunMeter`] builds it from the stream events a surface already sees, so the agent loop
//! and the few direct model calls (probes, benchmarks) measure the same way.

use crate::Id;
use crate::chat::{StreamEvent, Usage};
use crate::model::ModelRef;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Why a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// The model answered without asking for tools.
    Completed,
    /// The model hit its output token limit.
    Length,
    /// The step limit was reached and the model still wanted tools. The tools of the last
    /// step did run, so history ends with tool results and no final answer: the UI should
    /// offer "continue".
    StepLimit,
    Cancelled,
    /// The run ended with an error (the model failed, or a tool ended the run).
    Failed,
    /// Stuck (#513, ADR-0020 §8): the model asked for the same tool call with the same
    /// arguments too many times in one run. The repeated call didn't run.
    RepeatedCall,
    /// Stuck (#513): too many tool calls in a row came back as errors.
    ToolErrors,
    /// The run reached its wall-clock limit (#513). What it did so far is kept.
    TimeLimit,
    /// The run used the most tokens one answer may use (#1252, ADR-0020 §8): everything it
    /// sent to and got from the model, summed over its steps. What it did so far is kept; this
    /// is not a failure.
    TokenLimit,
}

/// The context assembler's slots, in their fixed order (ADR-0020 §2.2, as amended:
/// retrieved items after the conversation).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    System,
    Tools,
    Skills,
    /// The core profile (memory).
    Profile,
    /// Project or add-on knowledge.
    Knowledge,
    /// Summary and recent turns.
    Conversation,
    /// After the conversation, so the prefix before it stays cacheable.
    Retrieved,
    /// The new input.
    Input,
    /// The one-line task recap.
    Recap,
}

/// What the context assembler did to an item to fit the budget (ADR-0020 §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DropAction {
    Dropped,
    Summarised,
    Truncated,
    /// An old tool result replaced by a placeholder (ADR-0020 §2.5).
    Placeholder,
}

/// One item the context assembler changed or left out. Nothing fills these before the
/// assembler exists (ADR-0020 R1), so [`RunResult::dropped`] is empty until then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Dropped {
    pub slot: Slot,
    /// What it was: a source id, a message id, a tool name.
    pub source: String,
    /// Tokens it would have taken (or that were saved, when summarised or truncated).
    pub tokens: u32,
    pub action: DropAction,
}

/// How a prompt's tokens were counted (ADR-0020 §2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TokenCount {
    /// With the model's own tokenizer and template (a local model).
    ModelTokenizer,
    /// Estimated from the text, calibrated on what the provider reported before, with a
    /// safety margin.
    Estimate,
}

/// How the context assembler used the model's context on the run's last model call
/// (ADR-0020 §2, §8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContextUse {
    /// The input budget: the model's effective context minus room for the answer.
    pub budget_tokens: u32,
    /// Input tokens the prompt took.
    pub used_tokens: u32,
    pub counted_by: TokenCount,
    /// The conversation was summarised to fit (ADR-0020 §3).
    pub compacted: bool,
}

/// How an answer used a memory item (ADR-0020 §4.1; decision (b) on #346).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum MemoryUse {
    /// Retrieved for this answer and put in its context.
    Retrieved,
    /// In the core profile, and the answer cited it (`[M<n>]`).
    Profile,
    /// Saved during this run (the person's "remember that …").
    Saved,
}

/// A memory item an answer used, for the chips under it (UsedMemories).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UsedMemory {
    pub id: Id,
    pub how: MemoryUse,
}

/// The typed result of a run (ADR-0020 §8).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RunResult {
    pub run_id: Id,
    /// The surface that made the call, as in `ChatRequest::caller` (e.g. `chat.reply`).
    pub caller: String,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub model: ModelRef,
    pub stop: StopReason,
    /// Model calls made.
    pub steps: u32,
    /// Summed over the model calls that reported usage. A call cancelled or failed
    /// mid-stream reports nothing, so its tokens aren't included.
    pub usage: Usage,
    /// Start of the run to its end, in milliseconds.
    pub wall_ms: u64,
    /// Start of the run to the first text or reasoning token; `None` if none came.
    pub first_token_ms: Option<u64>,
    /// What the context assembler left out; empty until it exists.
    pub dropped: Vec<Dropped>,
    /// How the context was used; `None` for a call that didn't go through the assembler.
    #[serde(default)]
    pub context: Option<ContextUse>,
    /// The memory items the answer used. The meter leaves it empty; the host fills it after
    /// the run from what it put in the context and the answer's citations (ADR-0020 §4.1).
    #[serde(default)]
    pub memories: Vec<UsedMemory>,
}

/// Measures a run from its stream events.
#[derive(Debug)]
pub struct RunMeter {
    run_id: Id,
    caller: String,
    model: ModelRef,
    start: Instant,
    first_token: Option<Instant>,
    steps: u32,
    usage: Usage,
}

impl RunMeter {
    /// Starts the clock.
    pub fn start(run_id: Id, caller: impl Into<String>, model: ModelRef) -> Self {
        Self {
            run_id,
            caller: caller.into(),
            model,
            start: Instant::now(),
            first_token: None,
            steps: 0,
            usage: Usage::default(),
        }
    }

    /// A model call is about to be made.
    pub fn step(&mut self) {
        self.steps += 1;
    }

    /// Notes one event of the current model call's stream.
    pub fn observe(&mut self, ev: &StreamEvent) {
        match ev {
            StreamEvent::TextDelta { .. } | StreamEvent::ReasoningDelta { .. } => {
                self.first_token.get_or_insert_with(Instant::now);
            }
            StreamEvent::Done { usage, .. } => self.usage.add(usage),
            StreamEvent::ToolCall { .. }
            | StreamEvent::ToolCallProgress { .. }
            | StreamEvent::ToolCallRefused { .. }
            | StreamEvent::WebCitations { .. }
            | StreamEvent::WebSearchRan
            | StreamEvent::SearchSuggestions { .. }
            | StreamEvent::ProviderState { .. } => {}
        }
    }

    /// Usage so far.
    pub fn usage(&self) -> Usage {
        self.usage
    }

    pub fn finish(self, stop: StopReason) -> RunResult {
        let start = self.start;
        let ms = |t: Instant| u64::try_from((t - start).as_millis()).unwrap_or(u64::MAX);
        RunResult {
            run_id: self.run_id,
            caller: self.caller,
            model: self.model,
            stop,
            steps: self.steps,
            usage: self.usage,
            wall_ms: ms(Instant::now()),
            first_token_ms: self.first_token.map(ms),
            dropped: Vec::new(),
            context: None,
            memories: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{FinishReason, ToolCall};

    fn done(input: u32, output: u32, cache_read: u32) -> StreamEvent {
        StreamEvent::Done {
            finish_reason: FinishReason::Stop,
            usage: Usage {
                input_tokens: input,
                output_tokens: output,
                cached_input_tokens: cache_read,
                ..Usage::default()
            },
        }
    }

    fn local() -> ModelRef {
        ModelRef::Local {
            model_id: "m".into(),
        }
    }

    /// The run result (what runs.rs stores) carries the thinking level of its answer.
    #[test]
    fn the_run_result_keeps_the_thinking_level() {
        use crate::chat::ThinkingLevel::{High, Off};
        let mut m = RunMeter::start(Id::new(), "chat.reply", local());
        for l in [High, Off] {
            m.observe(&StreamEvent::Done {
                finish_reason: FinishReason::Stop,
                usage: Usage {
                    thinking: Some(l),
                    ..Usage::default()
                },
            });
        }
        assert_eq!(m.finish(StopReason::Completed).usage.thinking, Some(High));
    }

    #[test]
    fn the_meter_sums_usage_counts_steps_and_notes_the_first_token() {
        let mut m = RunMeter::start(Id::new(), "chat.reply", local());
        m.step();
        m.observe(&StreamEvent::ToolCall {
            call: ToolCall {
                id: "c".into(),
                name: "t".into(),
                arguments: serde_json::json!({}),
            },
        });
        m.observe(&done(100, 5, 0));
        m.step();
        m.observe(&StreamEvent::TextDelta { text: "hi".into() });
        m.observe(&done(120, 7, 100));
        let r = m.finish(StopReason::Completed);
        assert_eq!(r.steps, 2);
        assert_eq!(
            r.usage,
            Usage {
                input_tokens: 220,
                output_tokens: 12,
                cached_input_tokens: 100,
                ..Usage::default()
            }
        );
        let first = r.first_token_ms.expect("a text token came");
        assert!(first <= r.wall_ms);
        assert!(r.dropped.is_empty());
    }

    #[test]
    fn slots_order_as_assembled() {
        use Slot::*;
        let mut v = vec![
            Recap,
            Retrieved,
            Input,
            Conversation,
            Knowledge,
            Profile,
            Skills,
            Tools,
            System,
        ];
        v.sort();
        assert_eq!(
            v,
            [
                System,
                Tools,
                Skills,
                Profile,
                Knowledge,
                Conversation,
                Retrieved,
                Input,
                Recap
            ]
        );
    }

    #[test]
    fn a_run_without_text_has_no_first_token_and_serialises_snake_case() {
        let r = RunMeter::start(Id::new(), "probe", local()).finish(StopReason::StepLimit);
        assert_eq!(r.first_token_ms, None);
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["stop"], "step_limit");
        assert_eq!(v["model"], "local:m");
        let back: RunResult = serde_json::from_value(v).unwrap();
        assert_eq!(back, r);
    }
}
