# ADR-0034: Inline blocks in chat as data: A2UI v1.0 with our own catalog

**Status:** Accepted 2026-12-18 (all six owner decisions of §9 are settled; the implementation PR waits for the design review, §9.3) · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0004](0004-artifacts-runtime.md) (which planned inline blocks and never built them) · **Relates to:** [ADR-0003](0003-inference-layer.md), [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0009](0009-security-baseline.md), [ADR-0010](0010-design-system.md), [ADR-0013](0013-plugin-api.md), [ADR-0020](0020-agent-runtime.md), [ADR-0024](0024-artifacts-target-architecture.md)

This is a design with a spike. The spike is a separate draft pull request (see Spike); the owner has decided the dependency question (our own renderer, §9.1), so the spike is a reference for the implementation PR, not a pull request to merge. The blocks go to the Design System for review before the implementation PR (§9.3).

## Context

[ADR-0004](0004-artifacts-runtime.md) says chart, KPI, table, status and action blocks "stay as lightweight in-message blocks — not artifacts". Nothing was built. Today a model that wants to show five numbers has two choices: a Markdown table (no chart, no buttons, no form), or an artifact (a sandboxed page in a side pane, written as code, slow for a small model, and heavy for a number).

The need is real and small: a cost breakdown as a chart, a headline number, a table, a list, a progress bar, a status line, a button that asks for the next step, a form that asks for two facts. These should appear in the message, be safe by construction, and be writable by a 3-billion-parameter model on a laptop.

**A2UI** ([a2ui-project/a2ui](https://github.com/a2ui-project/a2ui), Apache-2.0) describes "UI as data": the model emits JSON that picks components from a catalog the host defines, and the host draws them with its own components. We read v1.0 (`specification/v1_0`, marked current in `specification/versions.json`) at commit `e2f96e735fae`. Four properties matter here:

1. **The catalog is the host's.** A surface names a `catalogId`; every component and function is validated against that catalog's JSON Schema. The shipped "basic" catalog has text, layout and input components but no chart, KPI or table, so we need our own catalog whatever else we choose.
2. **The messages are plain JSON with a published schema** (`agent_to_renderer.json`). Validation does not need a renderer.
3. **Actions are named events.** A button carries `{"event": {"name": ..., "context": ...}}` (or a `functionCall`); the host decides what a name does (`event` also has an optional `userMessage`, a readable line the renderer sends with the action; it is close to our "the label is the message", and a conforming catalog could require it). Upstream, an event goes to the agent as a `renderer_to_agent` `action` message; **ours differ on purpose**: a handler of ours ends as a chat message from the person (§5), so a third-party A2UI renderer would not behave the same way as ours for the same block. Functions that touch the world (`openUrl`) must run only from a user gesture and may not be called by the agent directly.
4. **v1.0 has no executable content:** no script, no HTML, no styles from the model. (The basic catalog's `Text` allows simple Markdown; our catalog does not, §5.)

## Decision

1. **Inline blocks are A2UI v1.0 data with an Almend catalog, written by the model through a `show_block` tool, not through fenced text** (owner decision, §9.5). The tool's argument is one block, validated against the catalog schema (§3); an invalid call comes back to the model as a tool error with the problem list. [ADR-0004](0004-artifacts-runtime.md)'s 2026-11-25 amendment removed fenced text for artifacts, and this follows it: nothing in a message's text is parsed into a block, so text a model copies out of a tool result or a user message can never become one. A block exists only as the argument of a `show_block` call made in an assistant turn, and it keeps the origin set of the turn that made it (§5 rule 4). The spike used an `a2ui` fence to measure the schema; the implementation PR replaces it. Blocks do not replace TSX artifacts ([ADR-0024](0024-artifacts-target-architecture.md)). Blocks are for a number, a list, a small chart, a button or a short form inside the conversation; anything that needs layout, logic or state stays an artifact. A "simple artifact" level between the two (a block that grows into a pane) stays an open option; this ADR does not decide it.
2. **Pin the spec.** v1.0 at `a2ui-project/a2ui@e2f96e735fae`. We bundle our schema as a strict subset of its `createSurface` message and the catalog identifier `almend.app:inline-blocks/v1`. Moving to a newer spec version is a new ADR amendment with the conformance tests re-run.
3. **The catalog has eight blocks:** chart, KPI, table, status, action button, form, list and progress bar (§2). Image and containers come after these are working (§7).
4. **The Rust engine validates; the UI draws only what passed** (§3). An unknown component or an invalid block shows a clear error block listing the problems. There is no repair step and no fallback to the raw text.
5. **Generation uses the strongest guarantee the model's backend offers** (§4): schema-constrained decoding for local models, provider structured output where it exists, and validation plus one retry otherwise.
6. **Security:** data only, text only, actions map to host-defined handlers that end as a message the person sends (§5). A threat table is in §5.
7. **The renderer is ours, not a package** (owner decision, §9.1): our own drawing code over the spec, no new npm dependency, one Rust dependency we already approved (`jsonschema`).

## 2. The catalog

One block is one A2UI `createSurface` message with one component, `id: "root"`. The spike's schema is `crates/dn-blocks/schema/inline_blocks_v1.json`; it has the first six components, and the implementation PR adds `List` and `ProgressBar` with the limits below. All values are literals; there is no data binding, no function call and no child list in v1 (§7 lists what a later version may add).

| Component | Fields | Draws as | Design-system mapping |
|---|---|---|---|
| `Chart` | `kind` bar, line or pie; `title`; `unit`; `points` of `{label, value}` (1–50) | An SVG chart with a text legend that carries the same numbers | Chart colours from the accent and status tokens; the legend is the accessible form |
| `KPI` | `label`, `value`, `unit`, `delta`, `trend` up, down or flat | A large number with a label and a coloured change | Success and danger tokens for the trend; the arrow is also text, never colour alone |
| `Table` | `title`, `columns` (1–12), `rows` (≤100, one cell per column) | A table that scrolls sideways when wide | Styled like the Markdown tables in chat; the Design System unifies them |
| `Status` | `level` ok, warning, error or info; `title`; `text` | A bordered message | The same four tones as `InlineMessage` |
| `ActionButton` | `label` (≤40 characters), `action.event.name` = `send_message`. No `context` in v1 | A small button. A click sends the **label** as the person's message, so what the person reads is what is sent | The existing `Button` |
| `Form` | `title`, `fields` of `{name, label, kind text, email, number or choice, required, options}` (1–10), `submitLabel`, `action.event.name` = `submit_form` | Labelled inputs and one button | The existing input and select styles |
| `List` | `title`; `kind` bullet or numbered; `items`: plain strings (1–50, at most 200 characters each) | A bulleted or numbered list, one line of text per item | Styled like the lists in chat messages; the Design System unifies them |
| `ProgressBar` | `label`; `value` and `max`, numbers with `max` > 0 and 0 ≤ `value` ≤ `max`; `unit` | A bar with the label and the numbers as text (for example "7 of 10 steps") | The accent token for the fill on the neutral track; the figures are text, never the bar alone, and the bar carries `role="progressbar"` with its value, minimum and maximum |

**Against A2UI's basic catalog.** Our components sit under our own catalog id, so none has to be a subset of a basic one, and the first six are not subsets either. For the two new ones: `List` has a namesake in the basic catalog, but that `List` is a layout container whose `children` are component ids or a template over a data list, not a list of text items, so ours is **not** a subset of it; the catalog id keeps the two apart, and if a surface ever mixes both catalogs ours is renamed `ItemList` first. `ProgressBar` has **no equivalent** in the basic catalog (the nearest, `Slider`, is an input with a changeable value); it is our own component, read-only, with literal values like the rest. Neither is built from the basic catalog's text or layout components, since v1 has no child lists (§7).

Text rules: no invisible characters (§5 rule 1). Limits: text fields are at most 200 characters (a status body 1,000) and every list has a maximum, all in the schema; the 32 KiB cap on a whole block is checked in code before parsing. No field accepts anything but plain text.

## 3. Validation

- **Where:** the Rust engine, before the UI sees a block. The UI asks the engine to check a block and draws the component it gets back. A block that fails is never handed to the renderer.
- **Against what:** the pinned JSON Schema (bundled in the binary; no network, no remote `$ref`) through the `jsonschema` crate the workspace already uses for manifests ([docs/dependencies.md](../dependencies.md)), then the rules a schema cannot say (a table row has one cell per column).
- **Everything a grammar can express goes in the schema; the rest is listed here** (row-cell count, duplicate names, pies that cannot be drawn, the character rules, the size cap). The spike's first schema left the handler name and the form's choice options to code; a model under constrained decoding then wrote 5 of 20 blocks that the grammar allowed and the app refused (the first constrained run scored 15 / 20). Putting both in the schema (a `const` per handler, two field shapes) fixed all five (see Spike). The constrained decoder can only write what the schema says, so the schema must say everything.
- **3a. We publish a real A2UI catalog.** Our schema today is a merged message schema with the components under `$defs`, which is not an A2UI catalog (the spec's catalog schema requires a `catalogId`, and `anyComponent` and `anyFunction` in `$defs`; components belong under a top-level `components`; `protocolVersion` is optional and defaults to 0.9, so ours must set "1.0" explicitly). The implementation PR publishes `catalog.json` for `almend.app:inline-blocks/v1`, checks it against upstream `catalog_definition.json`, and **generates** the validation schema from it, so that a phone or Open Model Link renderer gets the same catalog we validate with. Until then the portability claim in §7 is a goal, not a fact.
- **`surfaceId`.** Upstream makes it an error to create a surface whose id is still active. Models reuse ids across messages, so each block is its own isolated surface and its `surfaceId` is ignored for conflicts (the block is not updated or deleted by later messages). A later streaming version needs unique ids per chat.
- **What the person sees on failure:** an error block with the first problems (path and reason), nothing from the block drawn, and the message's other content unchanged. A `show_block` call whose arguments are still being streamed draws nothing yet; the block appears when the call is complete. If generation ends before it is, the message shows an incomplete-block marker, not raw JSON.
- **Conformance:** a follow-up adds the upstream `agent_to_renderer.json` and `common_types.json` (about 23 KB, Apache-2.0) as test fixtures and checks that every block our schema accepts also validates against them. That alone proves little, because upstream's `Component` checks only the envelope (`ComponentCommon`, `component` not `Surface`); the stronger check is §3a.

## 4. Generation

| Backend | Mechanism | Why |
|---|---|---|
| Local, llama.cpp | The block schema as a constrained-decoding grammar (`response_format` JSON schema, converted to a grammar) | The schema part is always valid, so no retry for it. The rules only code can check (cells per row, the character rules, duplicates, the 32 KiB cap) or a `max_tokens` cut can still produce the error block. The spike measured it (below). |
| Remote with structured output (JSON schema mode) | Pass the schema | Same guarantee, provider-enforced. Support differs by provider and by keyword (`oneOf`, `pattern`), so each provider is tested against the schema before it is turned on |
| Remote without it | Validate; on failure one retry that returns the engine's problem list to the model; then the error block | Bounded cost, visible failure |

A model is asked for a block through the `show_block` tool (§9.5), whose argument is the schema; this fits the agent loop and the structured-output paths. For a local model the tool-call grammar is built from the tool's schema, so the tool's schema must require every field a valid block needs (the artifact tools learned this: a schema that did not require content let a local model call the tool with none). The spike used a system prompt and an `a2ui` fence; the implementation PR measures the tool form against the spike's numbers (§6) on a held-out prompt set before turning it on.

## 5. Security

**Rules.** (1) A block is data: JSON, validated, drawn with React text nodes. **Invisible characters are refused:** a label or any text field may not hold a control character (except line breaks in a status body), a direction mark, or any Unicode format or private-use character (unassigned code points need a Unicode table the workspace does not carry, so the implementation PR decides on one), including tag characters U+E0000–E007F, zero-width characters, U+2060, U+FEFF, the soft hyphen and variation selectors, and a label may not be only white space. Otherwise a "Yes" button could send text the person never sees. The check is in code (a grammar cannot carry it) and the spike has a test with a tag-character label. No HTML, no `dangerouslySetInnerHTML`, no URL, no image, no style or class from the block. (1b) **Where blocks are drawn:** only from a `show_block` call in an assistant turn, never from text in user, tool, system, imported or shared content; fenced JSON in any message is plain text. (2) Text in a block is plain text. If a later version allows inline Markdown in a status body, it goes through the same DOMPurify path as chat messages (`apps/desktop/ui/src/markdown.ts`, owns rendering, with DOMPurify); links open only through the existing link handler. (3) An action names a handler; the handler list is the app's, in the schema. The spike has two, and both end as a message the person sends: `send_message` sends **the label the person clicked**, nothing hidden (there is no text field the block could send instead of what is shown), and `submit_form` sends the form's visible labels and the values the person typed as one message. Nothing runs without the person's click, and what runs afterwards goes through the normal chat and tool-approval path ([ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0013](0013-plugin-api.md) §9, [ADR-0020](0020-agent-runtime.md)). A handler that does more (opens a link, calls a tool, writes a file) must be its own entry in this ADR's catalog with its own risk tier and approval, never a free-form name. (4) Block content is model output, never an instruction to the app. **Whenever a block is clicked, the sent message takes the origin set of the message that held the block** ([ADR-0022](0022-data-origin-and-retention.md): text written after a tagged tool result inherits that origin). This is a deliberate **exception to ADR-0022 §2, "the person's own messages never inherit"**, and it covers typed form values too, because a form's labels are model-written and sit next to what the person typed. Without this a block written after, say, a mail result could carry that mail's content in a label and one click would turn it into an untagged message from the person that escapes expiry and revocation. **Trust, not only origin.** Labels and button text are model-written, yet a message sent from a block enters the history as the person's own, so an injected model could reach top-trust paths ("remember …", [ADR-0020](0020-agent-runtime.md)). So: a block-sent message is stored with a `from_block` marker and the history shows it; the model-written parts (button label, form labels) are passed to the model as quoted, untrusted text through the one untrusted renderer ([ADR-0020](0020-agent-runtime.md) §1), and only the typed values count as the person's; and a block-sent message never triggers a top-trust path (memory writes, approvals, settings). Cloud consent still applies to the message ([ADR-0022](0022-data-origin-and-retention.md) §4). The spike implements none of this (origin, `from_block`, untrusted quoting of labels, the top-trust block); the implementation PR must, with tests. **Old blocks:** a block in an earlier message stays clickable, and clicking it again sends again (a re-ask is a normal use). The spike's "sent" flag lasts only while the message is on screen and resets on reload; persisting it is not required, but the implementation PR states the choice in the UI (a sent block shows as sent until reload).

| Threat | How it is met |
|---|---|
| Model (or injected text it read) writes HTML or script into a field | Text nodes only; the spike's test renders `<img onerror>` as text and asserts no element is created |
| Unknown component or extra property to smuggle behaviour | The schema is closed (`additionalProperties: false`, one `oneOf` over the catalog's components (six in the spike, eight in the implementation)); unknown means refused |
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

The spike has the first six blocks and the `a2ui` fence; the two new blocks and the `show_block` tool are for the implementation PR.

**Screenshots** of each block in light and dark are attached to the spike pull request for the Design System review.

## 7. Later uses (listed, not designed)

- Approval and action cards (a tool's approval rendered from a block, with the same gate).
- Add-on and MCP UI: a server or add-on returns a block for its result instead of text; hosting MCP Apps (option B) for servers that ship a full UI is a separate, later decision.
- The phone companion and Open Model Link apps ([ADR-0019](0019-iphone-app.md), [ADR-0030](0030-open-model-link-host.md)): a native renderer per platform over the same catalog, which is the reason to keep blocks as data.
- "Ask the user" forms in automations and background jobs, with the answers returned to the job.
- Role output formats: a role or skill that declares its answer shape (a report, a checklist, a form) as blocks.
- A later catalog version: the image block and containers (`Column`, `Row`), which the owner wants after the eight blocks work (§9.2), then data binding and an `updateDataModel` stream for live blocks, and more block types.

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

Answered by the owner on 2026-12-18. The table in 1 is kept as the record of what was weighed.

1. **The renderer dependency. Decided: our own drawing code, no new npm packages.** We read the manifests of `@a2ui/react` 0.17.1 and `@a2ui/web_core` 0.18.0 and resolved them with scripts disabled:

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
2. **The catalog contents. Decided: the six blocks plus `List` and `ProgressBar`** (§2). Image and containers come after these are working. The two new blocks are specified in §2, with their limits and the design-system mapping.
3. **Design review. Decided: yes,** before the implementation PR. The eight blocks (and the error block) go to the Design System as `InlineBlock`; the spike's screenshots are the starting point, and the two new blocks need their own.
4. **Which handlers exist. Decided: only `send_message` and `submit_form`.** Both end as a message the person sees and sends as their own. Any direct action (opening a link, calling a tool, writing a file) would be a separate later decision, each with its own risk tier and approval.
5. **Fenced block or a tool. Decided: a `show_block` tool, not a fence** (Decision 1, §4).
6. **The exception to ADR-0022 §2. Decided: yes.** A message sent from a block takes the holding message's origin set, although §2 says the person's own messages never inherit, and its acceptance check says the same. ADR-0022 gets an amendment (action item 3).

## Consequences

- Chat gains charts, numbers, tables, lists, progress bars, status, buttons and forms without a sandbox, and the small local model can write them reliably.
- A new crate (`dn-blocks`, schema and validator), one Tauri command, one UI component and its styles. No new third-party dependency in the recommended path.
- The schema is a contract between the model, the engine and every renderer. Changing it is an ADR amendment; the catalog identifier carries the version.
- A block is stored with the message that made it (the `show_block` call), so export, search and the transcript keep working; a client that cannot draw blocks (an older app, a plain-text export) writes the block's JSON as text, which is readable.
- The blocks and the catalog are one more thing to keep consistent with the Design System.

## Action items

1. Design review of the eight blocks in the Design System (§9.3), before the implementation PR.
2. Implementation PR after the design review: promote `dn-blocks` and `InlineBlock` from the spike, add `List` and `ProgressBar`, the `show_block` tool (replacing the fence), the upstream conformance fixtures, the per-provider structured-output tests, and the false-positive measurement. Also from #1075: the U+FE0F variation selector in the invisible-character rule, and a test that an `a2ui` fence in a user message stays plain text.
3. Amend ADR-0022 §2 and its acceptance check ("the person's messages don't") for messages sent from a block, so that implementing 0022 does not reject this behaviour (approved, §9.6).
4. Add `dn-blocks` and the catalog to the documentation index when built.

## Implementation notes (2026-12-19, the implementation PRs of #1075)

Decisions the implementation PRs made inside this ADR's frame; none changes a decision above.

- **Catalog and schema (§3a).** `crates/dn-blocks/catalog.json` is the A2UI catalog `almend.app:inline-blocks/v1` (`protocolVersion` "1.0", eight components, no functions). The message schema the engine validates with, and the `show_block` argument schema, are **generated from it** by `dn_blocks::schema()`, so there is one source. `tests/conformance.rs` checks the catalog against upstream's `catalog_definition.json`, runs upstream's own catalog cases (13) under the same set-up, and checks that every block we accept is a valid upstream `agent_to_renderer.json` message. The upstream files are vendored unchanged (Apache-2.0; `crates/dn-blocks/NOTICE`). Upstream's `renderer_to_agent` cases are not used: our handlers end as a chat message from the person (§5), not as an upstream `action` message.
- **`version` is filled in, not asked for.** In the first hosted runs both Claude models wrote `"version": 1.0` (a number) where upstream wants the text `"1.0"` (`agent_to_renderer.json`: `"version": {"const": "1.0"}`), so nearly every first `show_block` call was refused and the second passed. The model-facing schema (`tool_schema()`) and the tool description no longer mention `version`, and `check_value` adds `"version": "1.0"` when it is absent, then validates the strict upstream message as before. This is not a repair under §2: the model-facing schema simply does not ask for a constant, what is validated is still exactly the upstream message, and a `version` that is present and wrong (a number, `"2.0"`, `null`) is still refused. First-call acceptance with Haiku 5.5 and Sonnet 5.5 went from 0 of 14 to 14 of 14 (`evals/inline-blocks`).
- **Invisible characters (§5 rule 1).** The Unicode table is the general-category table of the `unicode-general-category` crate (already in the build through `jsonschema`). Refused: control (Cc), format (Cf), private use (Co), surrogate, **unassigned (Cn, which includes the noncharacters)**, line and paragraph separators, variation selectors (Mongolian, VS1-256), the combining grapheme joiner, the Khmer inherent vowels, the Hangul fillers and the braille blank. A code point assigned in a newer Unicode version than the crate carries is refused until the crate is updated, which is the safe direction. Line breaks and tabs are allowed only in a status body's `text`.
- **U+FE0F after an emoji.** U+FE0F (VS16) is allowed only directly after a character on a hand-kept list of the Unicode emoji that have a text form (ranges in `emoji_base`; not all of category So, so a degree sign or bullet cannot carry a hidden mark), or after a digit, `#` or `*` when U+20E3 follows (a keycap). A second U+FE0F, or one after a letter, is refused. The text-style selector U+FE0E and the zero-width joiner stay refused, so a family or profession emoji written with a joiner is refused for now. Emoji added in later Unicode versions are refused until the list is updated. U+16FE4 (the Khitan filler) is refused as invisible, and `surfaceId` goes through the same character rule.
- **Pie limit.** A pie has at most six slices (the Design System's limit), checked in code with the other rules a grammar cannot carry; a bar or line chart takes up to 50 points.
