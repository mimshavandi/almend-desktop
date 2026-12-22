# Research note: Almend's event stream compared with AG-UI 1.0

**Status:** Research note. Nothing is decided and no code changes with it. **Date:** 2026-12-22 · **Related:** [ADR-0034](../adr/0034-inline-blocks-a2ui.md) (option E), [ADR-0014](../adr/0014-demios-node.md) §6, [ADR-0030](../adr/0030-open-model-link-host.md), [ADR-0033](../adr/0033-roles.md), [connect-on-node.md](connect-on-node.md)

Facts are checked against the AG-UI 1.0 spec pages and this repository on the date above. Anything that is our reading and not a statement in a source is marked **(inferred)**.

## 1. What AG-UI is

AG-UI is a runtime protocol between an agent and the application in front of it. It is the pipe, not the block format.

- **Shape.** One message goes from the application to the agent: `RunAgentInput` (thread and run ids, messages, state, the tools the application offers, an optional resume list). The agent answers with one ordered stream of typed events. The spec says exactly one message flows the other way.
- **Events.** 31 types in eight families: runs and steps (5), text messages (4), tool calls (5), reasoning (7), state (3), activity (2), subagents (3), and raw/custom (2). Only the run lifecycle is mandatory for a producer.
- **Transports.** HTTP POST with a Server-Sent Events response is the default. A second binding returns length-prefixed Protobuf frames (`application/vnd.ag-ui.event+proto`). Custom bindings are allowed if they give ordered, complete delivery, deliver the input first, and signal a clean end differently from a cut connection.
- **Status.** The repository's README says 1.0 is a frozen specification backed by a JSON Schema, and that 0.x and 1.0 peers work together.
- **SDKs.** Official: TypeScript, Python and .NET, generated from the schema. Rust is a community SDK (see §1.2).
- **Licence.** MIT.

Relation to blocks: the README says A2UI, MCP Apps and similar are the generative-UI formats and AG-UI is what carries them. ADR-0034 option E already rejected AG-UI as a block format for that reason; this note is about the stream, not the blocks.

### 1.1 Who maintains it and how widely it is used

- The repository is `ag-ui-protocol/ag-ui`: about 23,700 stars and 2,000 forks, last pushed on the day of checking, MIT.
- The README names Google, Microsoft, Amazon and Oracle as adopters and lists more than 20 agent frameworks. Those are the project's own claims; I did not check them.
- CopilotKit is the project's main front end and its quick start scaffolds on it. Its Slack and Teams kit ("Channels SDK", MIT, about 960 stars) connects AG-UI agents to those chat apps. I found no governance or foundation statement in the README or the spec pages, so "CopilotKit leads it" is **(inferred)**.

### 1.2 The Rust SDK

- It sits under `sdks/community/rust` in the same repository: two crates, `ag-ui-core` and `ag-ui-client`, both 0.2.0, released on 2026-12-22. Its TODO file lists open items, among them agent state handling, JSON Patch types in the core crate, error handling for deserialisation, retries, documentation and an SSE review.
- Its event file uses the 0.x names (`ThinkingStart`) and I found no types for subagents, interrupts, activity events or the encrypted reasoning value by searching the source. So it does **not appear** to cover the 1.0 additions **(inferred from a text search, not a build)**.
- It is client-side. A Rust producer (our case, since the agent loop is Rust) would write the events itself or add to this crate.
- Adding it is a new dependency and needs the approval `docs/dependencies.md` asks for.

## 2. How our stream is built today

Four layers carry events; none is a public wire format.

| Layer | Type | Where |
|---|---|---|
| Model to agent loop | `StreamEvent` | `crates/dn-core/src/chat.rs` |
| Loop to app | `AgentEvent` (each carries a `step`) | `crates/dn-agent/src/agent_loop.rs` |
| App to window | `ChatEvent`, over a Tauri `Channel` | `apps/desktop/src/chat.rs`, `commands.rs` |
| Approvals to window | `ToolEvent`, on a second channel | `apps/desktop/src/state.rs` |

Two commands go the other way during a run: `stop_generation(conversation_id)` and `respond_approval(request_id, decision)` with `Approve`, `ApproveForConversation` or `Deny`. The paired channel between devices and a Node (`dn-sync`'s `Message`) has request and answer messages for status, held calls, activity rows, sync and pairing. It has **no message that streams a run's events** (read from the enum).

## 3. Mapping

"Ours" is `ChatEvent` unless another layer is named. Names differ throughout: ours are lower snake case in a `type` field with snake case fields; AG-UI's are upper snake case with camel case fields.

| What | Ours | AG-UI | Match and gaps |
|---|---|---|---|
| Run begins | The `send_message` call returns `TurnStarted` (the user and assistant messages); `AgentEvent::StepStarted` is not forwarded to the window | `RUN_STARTED` (thread id, run id, protocol version) | No start event on the stream. AG-UI has no equivalent of our returned `TurnStarted`. |
| Steps | `AgentEvent::StepStarted/StepFinished` with usage per step; not in `ChatEvent` | `STEP_STARTED/STEP_FINISHED` by name, a label over a span | Close, but ours is numbered and carries usage. |
| Answer text | `TextDelta { message_id, offset, text }` | `TEXT_MESSAGE_START`, `_CONTENT`, `_END`, `_CHUNK` | Ours has no open or close; the first delta opens the message. Our `offset` (UTF-16 units) lets the window drop chunks it already read from storage; AG-UI relies on ordered, complete delivery instead. |
| Reasoning | `ReasoningDelta { message_id, text }` | `REASONING_START/END` (span), `REASONING_MESSAGE_*`, `REASONING_ENCRYPTED_VALUE` | Text matches. We have no span, no end and no encrypted value (see §5.5). |
| Tool call being written | `ToolCallProgress { name, bytes }`, names and sizes only by design (ADR-0003 amendment B) | `TOOL_CALL_START`, `TOOL_CALL_ARGS` (the argument text), `TOOL_CALL_END` | Deliberate gap on our side: we never stream argument text. AG-UI streams it and tells the consumer not to act before `TOOL_CALL_END`. |
| Tool call complete | `ToolCallStarted { call_id, name, arguments }` | The `END` of the three above | Ours is one event with the whole call. |
| Tool result | `ToolCallFinished { is_error, failure, after_read, summary }`; the full result is read later with `list_messages` | `TOOL_CALL_RESULT` (a message with content parts) | Ours is a summary for the collapsed card. `failure` and `after_read` have no AG-UI field. |
| Approval | `ToolEvent::Requested { prompt }` and `Resolved { request_id, expired }`; the run waits in process and the window answers by command | The run ends with `RUN_FINISHED` outcome `interrupt` (id, reason, message, `toolCallId`, `responseSchema`, `expiresAt`); the next run's input carries `resume` entries | Different model. Our prompt holds more than an interrupt does: risk tier, policy, the exact arguments, who asked, what outside content the chat had read, the paused standing choice. AG-UI has `reason` (an open string) and `message`. |
| Finish | `Done { finish_reason, usage, stop }`; `finish_reason` is `stop`, `length`, `tool_calls`, `cancelled` or `error` | `RUN_FINISHED` with outcome `success`, `interrupt` or `cancelled`, plus `result` and `usage` | Cancelled exists in both, as a finish reason for us and an outcome for them. `stop` (`step_limit` or `length`, which offers "continue") has no AG-UI field. |
| Failure | `Error { message, recovery }` where `recovery` is a list of actions for the person | `RUN_ERROR { message, code }` | `recovery` has no field. |
| Usage | `Usage`: input, output, cached, cache write, draft, draft accepted, reasoning | `TokenUsage` per provider and model: input, output, cached, cache write, reasoning, total | Same accounting idea (cached and reasoning are parts of the totals). Draft-model tokens have no field. |
| Cancel | The command `stop_generation`, outside the stream | None inbound. A consumer that drops the stream has a truncated run, not a cancelled one | **Gap on their side**: the spec has no stop message, so a remote stop needs our own channel. |
| Summaries | `Summarising`, `Summarised { first_verbatim, summary }`, `SummaryCleared` | None | Would be an activity or a custom event. |
| Artifacts | `ArtifactChanged { artifact_id, title, version }` | None | Would be an activity, a state delta or a custom event. |
| Web search and citations | `StreamEvent::WebCitations`, `WebSearchRan`, `SearchSuggestions`; collected onto the message and not sent as `ChatEvent` | None; the spec's activity example is a web search | Would be an activity. |
| Inline blocks | A model tool call (`show_block`, ADR-0034) holding A2UI data | None; the README says AG-UI carries A2UI | Matches the intended split. |
| Conversation reload | `list_messages`; `TurnStarted` | `MESSAGES_SNAPSHOT`, idempotent by message id | Same job, different mechanism. |
| Shared state | None as events (devices converge through `dn-sync` records) | `STATE_SNAPSHOT`, `STATE_DELTA` (RFC 6902) | Different layer. |
| Who produced it | None; roles are designed (ADR-0033), not built | `subagentRunId` on events; `SUBAGENT_STARTED/FINISHED/ERROR`; `parentRunId` for a separate run | Gap on our side. |
| Escape hatch | New variants in our enums | `RAW`, `CUSTOM` | We version by editing the enums. |
| Identity | `message_id`; a run id exists in `RunResult` and `ToolContext::run_id` but not on the events | `threadId`, `runId` on boundary events | Ours has no thread id on the wire; a chat's `conversation_id` plays that part. |

**Summary.** Text, reasoning text, tool calls, tool results, finish and usage match in kind. We have no start or end events, no argument streaming, no subagent attribution, no snapshot or delta events and no encrypted reasoning. They have no inbound cancel, nothing for our summaries, artifacts and recovery actions, and a thinner approval prompt.

## 4. Where it could matter after v1

**(a) The stream from a Node to a desktop or phone.** Today a Node job reports through activity rows and held calls, and a person answers a held call with a signed message (ADR-0014 §6). A live view of a remote run, with approvals and an answer from the phone, needs a run stream that does not exist yet. AG-UI's event model would give it names and ordering rules. It would **not** give the transport: the HTTP and SSE binding assumes a reachable HTTP endpoint, and our devices talk over the sealed, paired channel with device keys. The spec allows a custom binding, so the events could ride our `Message` frames **(inferred)**, with our own stop message because AG-UI has none inbound.

**(b) Team use.** If other front ends such as Slack and Teams, through CopilotKit's Channels kit, are to drive Almend agents, the kit expects an AG-UI-compatible agent. That would need an AG-UI endpoint on a Node or a gateway, with the sign-in, sealing and retention rules of ADR-0014 and ADR-0022 applying to it. Whether a team product wants this is not decided here.

**(c) Open Model Link.** OML (ADR-0030) is the layer below: an app asks a device for model calls and Almend answers from the person's own models. AG-UI is the layer above: a front end asks an agent for a run. They do not compete. OML's documents could name AG-UI as the agent layer an app might use on top **(inferred; the OML text itself was not changed or re-read for this note)**.

## 5. Ideas to borrow

Effort is a rough estimate, not a plan **(inferred)**.

### 5.1 Approvals as a run outcome

- **Idea.** A run that needs a decision ends as "interrupted" and says what it waits for; the next run carries the answers (approve, edit, reject, or abandon). Expiry counts as abandon, and every open interrupt must be covered.
- **Fits.** Approval cards ("held calls" on a Node) and answering from a phone. It matches ADR-0014 §6, where a held call never times out into a yes and expiry is a refusal. It would let a Node job end while it waits instead of holding a process.
- **Would take.** Our `ApprovalPrompt` carries more than an interrupt, so it would travel as the interrupt's payload. Needs a resume path in the agent loop (today the loop awaits the answer in process, with `Dropped` counting as `Deny`). Medium to large; it touches `dn-agent`, `dn-tools` and the Node job runner.

### 5.2 Attributing each event to the sub-run that produced it

- **Idea.** A sub-run id on events, announced before use, never reused, closed before the run ends; a continuation's tag must agree with its opener.
- **Fits.** Roles (ADR-0033): isolated Roles produce their own messages and tool calls, and a card must say which Role asked for an approval. Our `ApprovalRequester` already names an add-on for the same reason.
- **Would take.** An optional `sub_run_id` on each event and approval prompt, set by the runtime. Small once Roles exist; the id rules are worth copying as written.

### 5.3 State sync as a snapshot plus JSON Patch deltas

- **Idea.** Send the whole value, then RFC 6902 patches; send a snapshot again after an error or a gap.
- **Fits.** Artifact versions shown on a second device, and Node bandwidth over a slow link. Today `ArtifactChanged` says a new version exists and the content is fetched separately.
- **Would take.** Small for one value type (a patch library and a size cap); the hard part is a baseline both sides agree on, which our sync records already track. The Rust SDK's own TODO lists JSON Patch types as open, so we would write or choose our own.

### 5.4 Activity events next to message text

- **Idea.** Progress that is structured (a search running, a plan filling in) travels as its own message-like item with an open type name, not as text.
- **Fits.** Our `Summarising`, `WebSearchRan`, `ArtifactChanged` and the "model is writing a tool call" row are already ad hoc versions of this. A named activity with a snapshot or patch would replace several variants.
- **Would take.** Small to medium: one `Activity { id, kind, content }` shape in `ChatEvent` and a renderer table in the UI. It could be done for the window alone, without any protocol decision.

### 5.5 Encrypted reasoning round trips

- **Idea.** For models that hide their reasoning, carry an opaque encrypted value with the message or tool call it belongs to and send it back unchanged so the model keeps its thinking.
- **Where we stand.** Gemini's per-call signature is kept inside our tool call id (`split_id` in `crates/dn-providers/src/gemini.rs`). For Anthropic, thinking is switched off on a tool-result continuation because `dn-core` messages cannot hold the signature (comment in `crates/dn-providers/src/anthropic.rs`). `StreamEvent::ReasoningDelta` has no place for either.
- **Fits.** Cloud models with extended thinking that use tools.
- **Would take.** An optional opaque field on `ChatMessage` and `ToolCall`, kept and returned by the providers, and covered by the retention and export rules since it is part of the conversation. A `dn-core` change, so it needs an ADR. Medium. This one is useful without adopting AG-UI at all.

## 6. Recommendation

- **No change before v1.** The current events serve the window, and the Node does not stream runs yet.
- **Before designing the remote-run stream**, decide whether to adopt AG-UI's event model for it, as names and rules over our own sealed channel. Decide against the facts above: what the spec already solves (ordering, interrupts, subagent ownership, usage accounting) and what it leaves to us (inbound stop, sealed transport, our richer approval prompt).
- **Cheap, independent steps** that keep that decision open: keep any new event shape close to AG-UI's names where it costs nothing, and look at 5.4 and 5.5, which help without a protocol choice.

### Risks

- **Spec drift.** 1.0 is called frozen, but the repository changes daily (releases on 2026-12-18, -20 and -22). We would pin a spec version and test against its JSON Schema.
- **Rust SDK maturity.** Community-made, 0.2.0, open TODOs, apparently without the 1.0 additions. Writing the events ourselves against the schema is likely cheaper than depending on it **(inferred)**.
- **Transport mismatch.** The default binding needs a reachable HTTP endpoint; our devices use a sealed, paired channel. Taking only the event model means carrying it on our channel and documenting where we differ.
- **One-way input.** The protocol has one input message per run, so stop, and any live steering, are outside it.
- **Upkeep and conformance.** Claiming "AG-UI compatible" would oblige us to the spec's MUST rules for producers, which are strict (for example closing every open message, tool call and step before a run ends).

## Sources

All read on 2026-12-22.

- AG-UI repository and README: https://github.com/ag-ui-protocol/ag-ui
- Specification 1.0: https://docs.ag-ui.com/spec/1.0 (pages: architecture, event model, run input, capabilities, snapshots and deltas, interrupts and resume, transports, runs and steps, text messages, tool calls, reasoning, state, activity, subagents, raw and custom events)
- Rust SDK: https://github.com/ag-ui-protocol/ag-ui/tree/main/sdks/community/rust
- Channels SDK: https://github.com/CopilotKit/channels-sdk
- In this repository: `crates/dn-core/src/chat.rs`, `crates/dn-agent/src/agent_loop.rs`, `apps/desktop/src/chat.rs`, `apps/desktop/src/state.rs`, `crates/dn-tools/src/approval.rs`, `crates/dn-sync/src/transport.rs`, `crates/dn-providers/src/{anthropic,gemini}.rs`, `apps/desktop/ui/src/state/chat.ts`
