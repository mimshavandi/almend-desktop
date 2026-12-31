# ADR-0003: Inference layer — backend trait, llama.cpp default

**Status:** Proposed · **Date:** 2026-11-24 · **Deciders:** project owner

## Context
Users bring their own model: local or BYOK. Goal: run **bigger models on small laptops**. Almend Edge already proved llama.cpp on Apple Silicon, but only on macOS and without streaming or tool calls. FreeToken was evaluated: strong MoE-offload technique, but Linux+NVIDIA+CUDA 13 only, Python runtime, 4 months old.

## Decision
A single `InferenceBackend` trait in `dn-inference`:
```rust
trait InferenceBackend {
    fn capabilities(&self) -> BackendCaps;            // chat, embed, vision, stt, tts; tool calls; grammar
    async fn load(&self, spec: &ModelSpec, opts: &LoadOptions) -> Result<ModelHandle>;
    async fn chat(&self, h: &ModelHandle, req: ChatRequest) -> Result<TokenStream>; // streaming, tools
    async fn embed(&self, h: &ModelHandle, input: &[String]) -> Result<Vec<Vec<f32>>>;
    async fn unload(&self, h: ModelHandle) -> Result<()>;
}
```
Backends, in order:
1. **`llamacpp`** (default) — in-process via `llama-cpp-2` bindings; Metal / CUDA / Vulkan / CPU. Fallback: bundled `llama-server` sidecar if bindings lag.
2. **`mistralrs`** — pure-Rust spike; adopt as second backend if the benchmark (T-INF-04) shows parity on target laptops.
3. **`openai_compat`** — any external server: Ollama, LM Studio, vLLM, **FreeToken** (for users with NVIDIA GPUs and huge MoE models), a team inference box.
4. Remote BYOK providers live in `dn-providers` behind the same `ChatRequest`/`TokenStream` types.

**"Bigger models on small laptops"** is delivered by: GGUF K/IQ quants; mmap loading; **MoE expert offload to CPU RAM** (keep attention + shared layers on GPU — the FreeToken idea, available in llama.cpp); KV-cache quantisation (q8/q4); context sizing from the fit estimator; speculative decoding with a small draft model (Almend Edge already pairs drafts); idle unload. The fit estimator (ported from `ModelFootprintEstimator.swift`) recommends quant + context + offload per machine.

## Options considered

| Option | Metal | Win/Linux | Rust-native | Model coverage | Big-model tricks | Risk |
|---|---|---|---|---|---|---|
| **llama.cpp (llama-cpp-2)** | Yes | Yes | Bindings (C++) | Widest | Quants, MoE offload, spec. decoding | Bindings small maintainer base |
| mistral.rs | Yes | Yes | Yes | Good | ISQ, device mapping, paged attn | Smaller community |
| candle direct | Yes | Yes | Yes | Build your own | Manual | Too low-level |
| FreeToken | **No** | Linux+NVIDIA | No (Python) | MoE focus | Expert offload, FP4 | Young, heavy runtime |
| Ollama as dependency | Yes | Yes | No (Go) | Wide | Inherits llama.cpp | Not embeddable, separate install |

## Trade-offs
llama.cpp is C++, not Rust — accepted: it is the de-facto engine, MIT, and the only one with this coverage today. The trait keeps us free to swap to mistral.rs when it reaches parity.

## Consequences
- One API for local and remote models; agents never know which.
- We own a benchmark harness so claims are measured, not copied from READMEs.
- Revisit FreeToken when it supports Metal or gets independent benchmarks.

## Action items
T-INF-01 trait + types, T-INF-02 llama.cpp backend with streaming + tool calls, T-INF-03 fit estimator port, T-INF-04 benchmark harness (llama.cpp vs mistral.rs on 8/16/32 GB machines), T-INF-05 model catalogue + downloads, T-INF-06 openai_compat backend.

## Amendment A (2026-12-14): a provider's limit is its own recovery action

Accepted by the lead under the owner's delegation (#854).

- An HTTP 429 from a remote provider becomes `RecoveryAction::RateLimited` in `dn-core`. It does not become `Retry`. `Retry` keeps its meaning: a passing fault (5xx, a timeout) that can be tried again.
- A limit means the person should wait, or choose another model. Nothing retries on its own, nothing switches provider or model, and nothing rotates keys.
- The fields are closed values parsed from the provider's headers:
  - `kind` is `requests`, `tokens` or `unknown`;
  - `window` is `minute` or `day`, when known;
  - `used` and `of` are whole numbers;
  - `resets_in_seconds` is capped at 7 days.
- The headers read are `retry-after` (seconds or an HTTP date) and `x-ratelimit-*`.
- A value that doesn't parse strictly is left out. No header text reaches the UI or the logs, and logs stay kind-only.

## Amendment B (2026-12-19): a tool call being written is reported by name and size

Accepted by the lead under the owner's delegation (the owner asked for it after a local model spent minutes writing an artifact with no sign of progress).

- `StreamEvent::ToolCallProgress { name, bytes }` (`dn-core`) says that a tool call has begun and hasn't closed: the function's name and how many bytes of arguments the model has written so far. It is a new variant, so every `match` on `StreamEvent` names it. A backend that receives a call whole sends none; the variant is for showing that a long call is under way.
- **Names and sizes only.** No argument text, and no model text of any kind other than the function name. The name is sent only when it is 1 to 64 characters of letters, digits, `_`, `.` and `-`; otherwise no progress is sent for that call and the call itself is unaffected.
- **Throttled.** The harmony reader (`dn-inference`) sends the first one when the arguments reach 256 bytes, then one each time the arguments have grown by 256 bytes since the last, and never sooner than 250 ms after it. A short call sends none. The call still arrives whole as `ToolCall` when it closes.
- It carries on as `AgentEvent::ToolCallProgress` (`dn-agent`) and `ChatEvent::ToolCallProgress` (the app's event to the UI). The run meter ignores it, so it doesn't count as a first token. It is not stored, logged or sent to a provider.
- Not changed: model loading and prompt processing still send nothing; token usage still arrives only with `Done`.
- Other readers (the tag reader for other local models, and the providers' adapters) don't send it yet; each can, under this amendment, when it has the same silence.

## Amendment C (2026-12-27): how long a local model read and wrote

Accepted by the project's maintainers for the Performance tab (#1694).

- `Usage` (`dn-core`) gains `prompt_ms` and `gen_ms`: milliseconds the model spent reading the part of the prompt it did not already have cached, and writing the answer (reasoning included). Both are `#[serde(default)]`, so older stored values still read, and a run's `Usage::add` sums them.
- Only the llama.cpp backend fills them, with a monotonic clock around its own prompt decode and generation loop. A provider's adapter leaves them 0, and 0 means "not reported", not "instant".
- Speeds are derived by the reader: written tokens per second is `output_tokens / (gen_ms / 1000)`; read tokens per second is `(input_tokens - cached_input_tokens) / (prompt_ms / 1000)`. With speculative decoding the written speed counts accepted tokens, as `output_tokens` does.
- Numbers only: no text, no model name, nothing that identifies a person. Runs do not store them yet; a run's `wall_ms` still is the stored time.

## Amendment D (2026-12-30): a tool call that can't run is reported, and the model may write it again

Accepted by the maintainers (#1935).

- **Why.** A local model sometimes writes a tool call that can't run: its JSON ends early or doesn't parse, or the answer ends inside the call. The backend used to fail the whole turn with the reason. On Mistral Small 4 (119B, Q4_K_M) that ended 46 of 78 artifact cases, mostly long nested `doc` calls that stopped one or two closing brackets short; a lower temperature didn't change it. Asking the model to write the call again is cheap and, for these, often works.
- `StreamEvent::ToolCallRefused { reason }` (`dn-core`) says the answer held a call that didn't run, and that none of it did. `reason` is `ToolCallRefusal::Unreadable` or `CutOff`; `bytes` is the size of the call as written and `stopped_at` the byte where its JSON stopped making sense, if known. `tool` is the function the call named, when it could be read. The call itself is never sent back to the model, and the loop puts the function name in the note only if it is a tool that was offered. It is a new variant, so every `match` on `StreamEvent` names it. The step still ends with `Done`; whole calls written before the refused one arrive as `ToolCall` as before.
- A refusal the model can't help (no tools were offered for the answer) is still an error that fails the turn. Only the tag reader of the in-process llama.cpp backend sends the event so far; any adapter can.
- **The agent loop** (`dn-agent`) never runs any part of a refused call. It adds the text the model wrote (if any) to the history, runs the whole calls of the step as usual, then adds one plain note for the model (kept in the request only: the run's result, which the app stores and shows, leaves it out) saying why nothing of the refused call ran and to write it again. The model gets `MAX_CALL_RETRIES` (2, `LoopConfig::max_call_retries`) tries in a row; a step with no refusal gives them back. After the last, the turn fails with the same message as before. Each retry is a step, so `max_steps` still bounds the run.
- **Counted.** `AgentEvent::ToolCallRefused { step, reason, retrying }` reaches the caller (the desktop app shows nothing for it, and shows the failure message if the tries run out); `RunOutcome::call_retries` counts the retries of a run. `dn eval artifacts` writes `call_retries` on each item and `refused` on each line of its stream log.
- Not changed: how a call is read, and what counts as unreadable.
