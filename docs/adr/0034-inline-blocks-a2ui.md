# ADR-0034: Inline blocks in chat as data: A2UI v1.0 with our own catalog

**Status:** Proposed · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0004](0004-artifacts-runtime.md) (which planned inline blocks and never built them) · **Relates to:** [ADR-0003](0003-inference-layer.md), [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0009](0009-security-baseline.md), [ADR-0010](0010-design-system.md), [ADR-0013](0013-plugin-api.md), [ADR-0020](0020-agent-runtime.md), [ADR-0024](0024-artifacts-target-architecture.md)

This is a design with a spike. The spike is a separate draft pull request (see Spike) and is not for merge until the owner decides the dependency question in §9. The blocks go to the Design System before anything ships.

## Context

[ADR-0004](0004-artifacts-runtime.md) says chart, KPI, table, status and action blocks "stay as lightweight in-message blocks — not artifacts". Nothing was built. Today a model that wants to show five numbers has two choices: a Markdown table (no chart, no buttons, no form), or an artifact (a sandboxed page in a side pane, written as code, slow for a small model, and heavy for a number).

The need is real and small: a cost breakdown as a chart, a headline number, a table, a status line, a button that asks for the next step, a form that asks for two facts. These should appear in the message, be safe by construction, and be writable by a 3-billion-parameter model on a laptop.

**A2UI** ([a2ui-project/a2ui](https://github.com/a2ui-project/a2ui), Apache-2.0) describes "UI as data": the model emits JSON that picks components from a catalog the host defines, and the host draws them with its own components. We read v1.0 (`specification/v1_0`, marked current in `specification/versions.json`) at commit `e2f96e735fae`. Four properties matter here:

1. **The catalog is the host's.** A surface names a `catalogId`; every component and function is validated against that catalog's JSON Schema. The shipped "basic" catalog has text, layout and input components but no chart, KPI or table, so we need our own catalog whatever else we choose.
2. **The messages are plain JSON with a published schema** (`agent_to_renderer.json`). Validation does not need a renderer.
3. **Actions are named events.** A button carries `{"event": {"name": ..., "context": ...}}` (or a `functionCall`); the host decides what a name does (`event` also has an optional `userMessage`, a readable line the renderer sends with the action; it is close to our "the label is the message", and a conforming catalog could require it). Upstream, an event goes to the agent as a `renderer_to_agent` `action` message; **ours differ on purpose**: a handler of ours ends as a chat message from the person (§5), so a third-party A2UI renderer would not behave the same way as ours for the same block. Functions that touch the world (`openUrl`) must run only from a user gesture and may not be called by the agent directly.
4. **v1.0 has no executable content:** no script, no HTML, no styles from the model. (The basic catalog's `Text` allows simple Markdown; our catalog does not, §5.)

## Decision

1. **Inline blocks are A2UI v1.0 data with an Almend catalog, carried in an `a2ui` fenced block in the message text for the spike (§9.5 decides fence or `show_block` tool).** [ADR-0004](0004-artifacts-runtime.md)'s 2026-11-25 amendment removed fenced text for artifacts, and a fence here is not the same thing: it creates nothing, it only picks one of six drawings, and the engine validates it; but the owner may prefer the tool path, which is the default if the fence is not approved. A fence the model copies out of a tool result is model output, not a block from the person or the tool: it is drawn only because it sits in an assistant message, and it keeps the origin set of what it was copied from. They do not replace TSX artifacts ([ADR-0024](0024-artifacts-target-architecture.md)). Blocks are for a number, a list, a small chart, a button or a short form inside the conversation; anything that needs layout, logic or state stays an artifact. A "simple artifact" level between the two (a block that grows into a pane) stays an open option; this ADR does not decide it.
2. **Pin the spec.** v1.0 at `a2ui-project/a2ui@e2f96e735fae`. We bundle our schema as a strict subset of its `createSurface` message and the catalog identifier `almend.app:inline-blocks/v1`. Moving to a newer spec version is a new ADR amendment with the conformance tests re-run.
3. **The catalog has six blocks:** chart, KPI, table, status, action button, form (§2).
4. **The Rust engine validates; the UI draws only what passed** (§3). An unknown component or an invalid block shows a clear error block listing the problems. There is no repair step and no fallback to the raw text.
5. **Generation uses the strongest guarantee the model's backend offers** (§4): schema-constrained decoding for local models, provider structured output where it exists, and validation plus one retry otherwise.
6. **Security:** data only, text only, actions map to host-defined handlers that end as a message the person sends (§5). A threat table is in §5.
7. **The renderer is ours, not a package, unless the owner decides otherwise** (§9). The recommendation is our own small renderer over the spec: no new npm dependency, one Rust dependency we already approved (`jsonschema`).

## 2. The catalog

One block is one A2UI `createSurface` message with one component, `id: "root"`. The spike's schema is `crates/dn-blocks/schema/inline_blocks_v1.json`. All values are literals; there is no data binding, no function call and no child list in v1 (§7 lists what a later version may add).

| Component | Fields | Draws as | Design-system mapping |
|---|---|---|---|
| `Chart` | `kind` bar, line or pie; `title`; `unit`; `points` of `{label, value}` (1–50) | An SVG chart with a text legend that carries the same numbers | Chart colours from the accent and status tokens; the legend is the accessible form |
| `KPI` | `label`, `value`, `unit`, `delta`, `trend` up, down or flat | A large number with a label and a coloured change | Success and danger tokens for the trend; the arrow is also text, never colour alone |
| `Table` | `title`, `columns` (1–12), `rows` (≤100, one cell per column) | A table that scrolls sideways when wide | Styled like the Markdown tables in chat; the Design System unifies them |
| `Status` | `level` ok, warning, error or info; `title`; `text` | A bordered message | The same four tones as `InlineMessage` |
| `ActionButton` | `label` (≤40 characters), `action.event.name` = `send_message`. No `context` in v1 | A small button. A click sends the **label** as the person's message, so what the person reads is what is sent | The existing `Button` |
| `Form` | `title`, `fields` of `{name, label, kind text, email, number or choice, required, options}` (1–10), `submitLabel`, `action.event.name` = `submit_form` | Labelled inputs and one button | The existing input and select styles |

Text rules: no invisible characters (§5 rule 1). Limits: text fields are at most 200 characters (a status body 1,000) and every list has a maximum, all in the schema; the 32 KiB cap on a whole block is checked in code before parsing. No field accepts anything but plain text.

## 3. Validation

- **Where:** the Rust engine, before the UI sees a block. The UI asks the engine to check a block and draws the component it gets back. A block that fails is never handed to the renderer.
- **Against what:** the pinned JSON Schema (bundled in the binary; no network, no remote `$ref`) through the `jsonschema` crate the workspace already uses for manifests ([docs/dependencies.md](../dependencies.md)), then the rules a schema cannot say (a table row has one cell per column).
- **Everything a grammar can express goes in the schema; the rest is listed here** (row-cell count, duplicate names, pies that cannot be drawn, the character rules, the size cap). The spike's first schema left the handler name and the form's choice options to code; a model under constrained decoding then wrote 5 of 20 blocks that the grammar allowed and the app refused (the first constrained run scored 15 / 20). Putting both in the schema (a `const` per handler, two field shapes) fixed all five (see Spike). The constrained decoder can only write what the schema says, so the schema must say everything.
- **3a. We publish a real A2UI catalog.** Our schema today is a merged message schema with the components under `$defs`, which is not an A2UI catalog (the spec's catalog schema requires a `catalogId`, and `anyComponent` and `anyFunction` in `$defs`; components belong under a top-level `components`; `protocolVersion` is optional and defaults to 0.9, so ours must set "1.0" explicitly). The implementation PR publishes `catalog.json` for `almend.app:inline-blocks/v1`, checks it against upstream `catalog_definition.json`, and **generates** the validation schema from it, so that a phone or Open Model Link renderer gets the same catalog we validate with. Until then the portability claim in §7 is a goal, not a fact.
- **`surfaceId`.** Upstream makes it an error to create a surface whose id is still active. Models reuse ids across messages, so each block is its own isolated surface and its `surfaceId` is ignored for conflicts (the block is not updated or deleted by later messages). A later streaming version needs unique ids per chat.
- **What the person sees on failure:** an error block with the first problems (path and reason), nothing from the block drawn, and the message's other content unchanged. A block still being streamed (an unclosed fence) shows as text until the fence closes; if generation ends with the fence unclosed, the message is marked as an incomplete block, not left as raw JSON.
- **Conformance:** a follow-up adds the upstream `agent_to_renderer.json` and `common_types.json` (about 23 KB, Apache-2.0) as test fixtures and checks that every block our schema accepts also validates against them. That alone proves little, because upstream's `Component` checks only the envelope (`ComponentCommon`, `component` not `Surface`); the stronger check is §3a.

## 4. Generation

| Backend | Mechanism | Why |
|---|---|---|
| Local, llama.cpp | The block schema as a constrained-decoding grammar (`response_format` JSON schema, converted to a grammar) | The schema part is always valid, so no retry for it. The rules only code can check (cells per row, the character rules, duplicates, the 32 KiB cap) or a `max_tokens` cut can still produce the error block. The spike measured it (below). |
| Remote with structured output (JSON schema mode) | Pass the schema | Same guarantee, provider-enforced. Support differs by provider and by keyword (`oneOf`, `pattern`), so each provider is tested against the schema before it is turned on |
| Remote without it | Validate; on failure one retry that returns the engine's problem list to the model; then the error block | Bounded cost, visible failure |

How a model is asked for a block is left to the implementation PR: a system-prompt paragraph with one example per component, or a tool (`show_block`) whose argument is the schema, which fits the agent loop and structured-output paths better. The spike used a system prompt and an `a2ui` fence; the tool form should be measured against it.

## 5. Security

**Rules.** (1) A block is data: JSON, validated, drawn with React text nodes. **Invisible characters are refused:** a label or any text field may not hold a control character (except line breaks in a status body), a direction mark, or any Unicode format or private-use character (unassigned code points need a Unicode table the workspace does not carry, so the implementation PR decides on one), including tag characters U+E0000–E007F, zero-width characters, U+2060, U+FEFF, the soft hyphen and variation selectors, and a label may not be only white space. Otherwise a "Yes" button could send text the person never sees. The check is in code (a grammar cannot carry it) and the spike has a test with a tag-character label. No HTML, no `dangerouslySetInnerHTML`, no URL, no image, no style or class from the block. (1b) **Where blocks are drawn:** only in assistant messages, never in user, tool, system, imported or shared content; the same text there is shown as plain text. (2) Text in a block is plain text. If a later version allows inline Markdown in a status body, it goes through the same DOMPurify path as chat messages (`apps/desktop/ui/src/markdown.ts`, owns rendering, with DOMPurify); links open only through the existing link handler. (3) An action names a handler; the handler list is the app's, in the schema. The spike has two, and both end as a message the person sends: `send_message` sends **the label the person clicked**, nothing hidden (there is no text field the block could send instead of what is shown), and `submit_form` sends the form's visible labels and the values the person typed as one message. Nothing runs without the person's click, and what runs afterwards goes through the normal chat and tool-approval path ([ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0013](0013-plugin-api.md) §9, [ADR-0020](0020-agent-runtime.md)). A handler that does more (opens a link, calls a tool, writes a file) must be its own entry in this ADR's catalog with its own risk tier and approval, never a free-form name. (4) Block content is model output, never an instruction to the app. **Whenever a block is clicked, the sent message takes the origin set of the message that held the block** ([ADR-0022](0022-data-origin-and-retention.md): text written after a tagged tool result inherits that origin). This is a deliberate **exception to ADR-0022 §2, "the person's own messages never inherit"**, and it covers typed form values too, because a form's labels are model-written and sit next to what the person typed. Without this a block written after, say, a mail result could carry that mail's content in a label and one click would turn it into an untagged message from the person that escapes expiry and revocation. **Trust, not only origin.** Labels and button text are model-written, yet a message sent from a block enters the history as the person's own, so an injected model could reach top-trust paths ("remember …", [ADR-0020](0020-agent-runtime.md)). So: a block-sent message is stored with a `from_block` marker and the history shows it; the model-written parts (button label, form labels) are passed to the model as quoted, untrusted text through the one untrusted renderer ([ADR-0020](0020-agent-runtime.md) §1), and only the typed values count as the person's; and a block-sent message never triggers a top-trust path (memory writes, approvals, settings). Cloud consent still applies to the message ([ADR-0022](0022-data-origin-and-retention.md) §4). The spike implements none of this (origin, `from_block`, untrusted quoting of labels, the top-trust block); the implementation PR must, with tests. **Old blocks:** a block in an earlier message stays clickable, and clicking it again sends again (a re-ask is a normal use). The spike's "sent" flag lasts only while the message is on screen and resets on reload; persisting it is not required, but the implementation PR states the choice in the UI (a sent block shows as sent until reload).

| Threat | How it is met |
|---|---|
| Model (or injected text it read) writes HTML or script into a field | Text nodes only; the spike's test renders `<img onerror>` as text and asserts no element is created |
| Unknown component or extra property to smuggle behaviour | The schema is closed (`additionalProperties: false`, one `oneOf` over six components); unknown means refused |
| A button that sends something the person did not read | The handler is a schema constant and it sends the button's label, which is what the person sees; there is no hidden text. The message appears in the history, keeps the block's origin (rule 4), and any tool it makes the model call asks for approval as usual. A long label is cut by the schema (40 characters) |
| A form that harvests data | A form can only send its answers back into this chat as a message. It cannot post anywhere. Field kinds are limited (no password, no file). A text field labelled "PIN" is still possible, and the answer goes to whatever backend runs the chat, a cloud one included: the same cloud-consent and origin rules apply to the message as to any typed one, and the form block draws a fixed line "This goes to the chat's model" above its button |
| Oversized or deeply nested block (cost, hang) | 32 KiB cap before parsing; closed schema with no recursion; item caps per component |
| A block that imitates a system dialog or an approval card | Blocks draw inside the message bubble with the AI-generated marking (`docs/ai-literacy.md`), in the block frame; approval prompts and permission dialogs are a different surface and are never a block |
| Chart or table that misleads | A legend and table carry the same numbers as text; the person can copy them. Charts show what the model gave, as the model's output, like any message |
| Supply chain through a renderer package | Our renderer adds no npm dependency (§9) |
| Link or image exfiltration | There is no link, image or URL field in v1 |

## 6. Spike (draft pull request, not for merge)

Done on a branch, with numbers: the crate `dn-blocks` (schema, validator, 9 tests), a Tauri command, an `InlineBlock` component that draws all six blocks (light and dark), 10 UI tests, and `evals/inline-blocks` (20 prompts, constrained and unconstrained, Rust as the judge).

**Generation, Llama 3.2 3B Instruct Q4_K_M, Apple M3, temperature 0, one run per prompt, same prompt in both modes:**

| Mode | Valid | Right component | Mean time | Mean tokens |
|---|---|---|---|---|
| Unconstrained | 10 / 20 | 10 / 20 | 0.86 s | 92.5 |
| Constrained | 20 / 20 | 20 / 20 | 0.72 s | 78.2 |

Without the grammar, 10 outputs failed: 2 broken JSON, 2 invented table shapes (`{"cell": …}` rows), 3 buttons with a handler the app does not have, and 3 forms with a wrong handler or shape. Constrained decoding is both safer and faster (the model cannot ramble). This is one small model on one prompt template; it says the approach works, not how well it will do with every model or with ambiguous requests. Limits of this trial: every prompt names its component ("show a bar chart of…"), so it does not test choosing; the schema was revised after a first constrained run scored 15 / 20 on the same prompts, so the 20 / 20 is partly tuned to them; timing is from one run on a busy machine and moves between runs. The implementation PR needs a held-out prompt set written before the schema is changed. Not measured: remote models, structured output on a provider, the retry path, and prompts that should not produce a block (the false-positive rate).

**Screenshots** of each block in light and dark are attached to the spike pull request for the Design System review.

## 7. Later uses (listed, not designed)

- Approval and action cards (a tool's approval rendered from a block, with the same gate).
- Add-on and MCP UI: a server or add-on returns a block for its result instead of text; hosting MCP Apps (option B) for servers that ship a full UI is a separate, later decision.
- The phone companion and Open Model Link apps ([ADR-0019](0019-iphone-app.md), [ADR-0030](0030-open-model-link-host.md)): a native renderer per platform over the same catalog, which is the reason to keep blocks as data.
- "Ask the user" forms in automations and background jobs, with the answers returned to the job.
- Role output formats: a role or skill that declares its answer shape (a report, a checklist, a form) as blocks.
- A later catalog version: containers (`Column`, `Row`), data binding and an `updateDataModel` stream for live blocks, and more block types.

## 8. Options considered

| Option | What it is | Why not (or why) |
|---|---|---|
| **A. A2UI v1.0 with our catalog (chosen)** | Model writes JSON for host-defined components; host validates and draws | Data not code; schema-constrained decoding works with a small model (spike); same payload can be drawn natively on the phone; Apache-2.0; the catalog is ours so the Design System decides the look |
| B. MCP Apps (`modelcontextprotocol/ext-apps`, spec 2026-01-26) | An MCP tool points at a `ui://` resource of type `text/html;profile=mcp-app`; the host renders it inline in a mandatory sandboxed frame and the page talks to the host over a bridge. It is built for charts, forms and dashboards from MCP servers | It overlaps our need, and it is the right path for rich third-party tool UIs ([ADR-0006](0006-tools-mcp-capabilities.md)). But the UI is HTML and script written ahead of time by a server author, run in a frame: closer to our artifacts than to a block, and not something a 3B model writes mid-answer under a grammar. It also needs an MCP tool behind every UI, where a block needs none. Complementary: we may host MCP Apps later (§7). Licence: Apache-2.0 for new contributions, with some earlier contributions still MIT (its LICENSE says so) |
| C. OpenAI Apps SDK | UI components for ChatGPT, served with an MCP server (`openai-apps-sdk-examples` is MIT) | Same HTML-component-behind-an-MCP-server model as B, with a bridge specific to that host; its components are examples for one product's host. Nothing for a model to write inline |
| D. A home-grown block format | Our own JSON, our own schema | Cheapest to start and the same renderer work, but we would design and maintain a protocol with no other implementations, and the phone and Open Model Link renderers would be ours to write against a private spec. A2UI's value is the pinned spec, its schema and its action and function rules, which we would otherwise reinvent. If A2UI stops being maintained, our catalog schema and renderer are already ours, so this option stays as the fallback |
| E. AG-UI | A runtime protocol: a stream of events between an agent and a front end (MIT). Its own README places A2UI and MCP Apps as the generative-UI specs and AG-UI as what carries them | It is the pipe, not the block format. Relevant if we later stream blocks from a remote agent, not for what a block is |
| F. Markdown only | Tables in Markdown, nothing else | No chart, no button, no form; what we have today |

The A2UI choice does not depend on any of the others being worse in general; it is the one whose unit is *data a small local model can write under a grammar*.

## 9. Owner decisions

1. **The renderer dependency.** We read the manifests of `@a2ui/react` 0.17.1 and `@a2ui/web_core` 0.18.0 and resolved them with scripts disabled:

   | | Own renderer (recommended) | `@a2ui/react` + `@a2ui/web_core` |
   |---|---|---|
   | New npm packages | 0 | 26 resolved, of which about 22 are new to the app: the two `@a2ui` packages and `@a2ui/markdown-it` 0.2.6, the Lit stack, `markdown-it` and its helpers, `zod`, `zod-to-json-schema`, `@preact/signals-core`, `validate-color`, `clsx`. (`react`, `react-dom`, `scheduler` and `dompurify` are already in the app.) |
   | Install scripts in the published packages | none | none (the repository's `web_core` has a `prepare` build step, which does not run for a package install) |
   | Licences | ours | Apache-2.0, MIT, BSD-2/3-Clause, ISC, MPL-2.0 OR Apache-2.0 (`dompurify`), Python-2.0 (`argparse`, a `markdown-it` dependency) |
   | Size | about 300 lines of TSX for six blocks | `@a2ui/react` 0.97 MB unpacked; `@a2ui/web_core` 11.5 MB unpacked (npm registry `dist.unpackedSize`, read 2026-12-17) (its source tree holds the earlier protocol versions as well) |
   | `npm audit` on the resolved tree (run 2026-12-17; it changes over time) | not applicable | 4 findings flagged high, all pointing at one advisory in `zod` 3.25.76 (memory use on oversized collections) reached through the package chain |
   | Components we need | We write the six | The basic catalog has none of chart, KPI or table; the one chart catalog (`catalog-vegachart`) is Lit and pulls Vega, a much larger tree |
   | What we get | Exactly the six blocks, drawn with our tokens | A general renderer for the full basic catalog, data binding and the message stream |

   We did not install or run the packages; the table is from registry metadata, the lock resolution and the repository's manifests. The recommendation is the first column: the packages mostly give us things the six blocks do not use. The second column becomes worth it if we later adopt the full basic catalog, streaming updates or the data model.
2. **The catalog contents.** Six blocks, as in §2: chart (bar, line, pie), KPI, table, status, action button, form. Does the owner want to add, drop or rename any? Candidates held back: a list, an image, a progress bar, containers.
3. **Design review.** The six blocks (and the error block) go to the Design System as `InlineBlock` for the owner's review before the implementation PR; the spike's screenshots are the starting point.
4. **Which handlers exist.** Only `send_message` and `submit_form` (both end as a message the person sends). Anything more is a separate decision with its own risk tier.
5. **Fenced block or a tool.** The spike uses an `a2ui` fence in the message text; ADR-0004's amendment removed fenced text for artifacts, so the owner decides whether a fence is acceptable here. A `show_block` tool fits the agent loop and structured output better and is the default if the fence is not approved. Either way, an echoed fence is model output and keeps its origin.
6. **The exception to ADR-0022 §2.** A message sent from a block takes the holding message's origin set, although §2 says the person's own messages never inherit, and its acceptance check says the same. ADR-0022 needs an amendment; this is the owner's call, not the implementation's.

## Consequences

- Chat gains charts, numbers, tables, status, buttons and forms without a sandbox, and the small local model can write them reliably.
- A new crate (`dn-blocks`, schema and validator), one Tauri command, one UI component and its styles. No new third-party dependency in the recommended path.
- The schema is a contract between the model, the engine and every renderer. Changing it is an ADR amendment; the catalog identifier carries the version.
- Blocks stay in the message text, so export, search and the transcript keep working; a client that cannot draw blocks (an older app, a plain-text export) shows the fenced JSON, which is readable.
- The blocks and the catalog are one more thing to keep consistent with the Design System.

## Action items

1. Owner: decide §9 (dependency, catalog, handlers, fence or tool, the ADR-0022 exception). Design review of the blocks in the Design System.
2. Implementation PR after the owner's decisions: promote `dn-blocks` and `InlineBlock` from the spike, add the upstream conformance fixtures, the prompt or tool, the per-provider structured-output tests, and the false-positive measurement.
3. Amend ADR-0022 §2 and its acceptance check ("the person's messages don't") for messages sent from a block, so that implementing 0022 does not reject this behaviour.
4. Add `dn-blocks` and the catalog to the documentation index when built.
