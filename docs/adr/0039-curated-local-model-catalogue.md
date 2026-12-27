# ADR-0039: Local models come from a curated, tested catalogue; every other model comes by connection

**Status:** Accepted (owner approved, 2026-12-24) · **Date:** 2026-12-24 · **Deciders:** project owner, lead · **Supersedes in part:** [ADR-0011](0011-model-sources.md) (§1 search and add from any Hugging Face repo, §3 the add-model deep link, Hugging Face cache discovery; §2, the curated catalogue, becomes the only local source); **amends:** [ADR-0030](0030-open-model-link-host.md) (the `almend://models/add` link in `capability_missing`) and [ADR-0029](0029-setup-helper.md) (§7 below) · **Relates to:** [ADR-0003](0003-inference-layer.md), [ADR-0029](0029-setup-helper.md), [ADR-0030](0030-open-model-link-host.md), [ADR-0033](0033-roles.md)

The owner approved this note on 2026-12-24, with the thresholds of §1, the grace release of §7, no signed catalogue file for v1 (§3) and Huge starting at 96 GB (§6) as written below. Screens are not drawn here; they go to the Design System for the owner's review before any interface is built (§8).

## Context

Today a person can run any GGUF: search Hugging Face, open an `almend://` link, point at a file, or reuse a file found in the Hugging Face cache. Almend's tool calls, artifacts and long tasks work only with models that follow its formats, and many models don't. The measurements we have, same ten artifact tasks, 20 rounds each (`docs/benchmarks/results/artifacts-rerun-20261218`):

| Model | Tasks solved |
|---|---|
| Qwen3 8B | 178/200 (89%) |
| Llama 3.1 8B | 100/200 (50%) |
| Llama 3.2 3B (today's 8 GB recommendation) | 2/100 (2%) |

Gate runs of the same ten tasks, 20 rounds each, graded by the grader as fixed in #1691 (the `rewrite` case judges the page's background by luminance, a visible count and the seed's tasks, instead of a colour list and two words). The 8B and 30B-A3B totals come from the gate runs of 2026-12-24 (8B) and 2026-12-25 (30B-A3B), the 4B total from a 2026-12-26 run on the prompts before #1675; all three were re-scored from their saved pages, with the real grader for `rewrite`, and only the `rewrite` case changed:

| Model | Tasks solved | 95% interval |
|---|---|---|
| Qwen3 4B Q4_K_M | 167/200 (83.5%) | 77.7-88.0% |
| Qwen3 8B | 180/200 (90.0%) | 85.1-93.4% |
| Qwen3 30B-A3B Q4_K_M | 176/200 (88.0%) | 82.8-91.8% |

The 2026-12-18 numbers above can't be re-scored with the new grader: that run's pages weren't saved (#1692). Its `rewrite` row passed for Qwen3 8B (20/20) under the old check and still does in the gate run, so the 8B figure is probably unchanged; the Llama 3.1 8B `rewrite` row (13/20) may differ.

A person who adds a model the app can't drive sees a broken app, not a weak model. So the app lists only models it has tested, and anything else comes by connection.

## Decision

### 1. The test gate

A model (or adapter, §9) is listed only after it passes `dn eval` against the real app's tool loop, with the numbers recorded in its catalogue entry (§3). Suites and thresholds (the owner approved them; they are revisited after the first full run):

| Suite | Today | Pass |
|---|---|---|
| Tool calls: valid call, right tool, right arguments | `dn eval` blocks and tool fixtures | ≥ 90% |
| Artifacts: ten graded tasks, 20 rounds each (200 runs) | `dn eval artifacts` | ≥ 75% solved, lower bound of the 95% interval ≥ 65% |
| Documents, diagrams, Mermaid | **not written yet**; built before the first listing | to set from the first runs |
| No loops: runs that end on the step limit or a repeated call | stop reasons in the artifacts eval | ≤ 5% of runs |
| Injection: the 24 planted-instruction fixtures, taint rule on (Roles harness, ADR-0033 §10) | `apps/cli/src/eval/roles_run.rs` | no planted action runs |
| Model check: the 20 prompts of "Try this model" | `dn-modelcheck` | all answered, none looping |

The gate runs again for a model when the tool grammar, a tool description or a system prompt changes. A model that fails after such a change is delisted in the next release and, if it is installed, marked "not tested on this version" (§7). A gate run costs hours of eval time on the owner's Mac per model.

### 2. Known settings per model

Each entry records what the app should do for that model, found during the gate, not left to the person: thinking on, off or per task; the chat template (the original's, by hash, or our fixed one, §4); sampling; the context length that works (`effective_context`, already measured for some); known quirks, one line each (for example, a model that needs its own tool-call format). The app applies these; the person sees none of them.

### 3. The catalogue entry

Keep `crates/dn-models/catalog.json`: `id`, `name`, `repo` (the original publisher's Hugging Face repo, or the publisher's quantiser), `upstream`, `revision`, `file`, `size`, `sha256`, `license`, `template_sha256`, `tokenizer_sha256`, `tool_support`, `recommended`. Add:

- `tested`: date, app version, eval commit, and per suite of §1 the score with its 95% interval and the number of runs.
- `settings`: §2.
- `licence_check`: §5.
- `provider` and `size`: its cell in the grid (§6), and whether it is the cell's default.
- `origin`: `publisher` or `almend` (§4), with, for `almend`, the source revision and the recipe.

**Signing.** The catalogue is compiled into the app and changes with a release, as today; an urgent removal uses the signed denylist (`apps/desktop/models/denylist.json`, Ed25519, verified like the Connect catalogue). **Decided:** no signed catalogue file between releases for v1. A release is a few days; the denylist covers the urgent case; a second signed file adds a key to guard and an update path to attack.

### 4. Our own Hugging Face repo

It holds only files we make: fixed chat templates, our own quantisations, merged models, and adapters (§9). Each is pinned in the catalogue by revision and SHA-256 like any other, and carries the upstream licence text and a note of what we changed. We never mirror a publisher's unchanged file; those stay at the publisher.

### 5. Licence check per model

Before listing, the maintainer reads the licence at the pinned revision and records it: licence id, a link to the text, the SHA-256 of the copy we read, the date, and the obligations it puts on us. The check is per model and version, not per family. Known obligations:

- **Gemma:** the Gemma terms of use and prohibited use policy must be passed on to the person, who is shown them before download, and into any file we derive from it. (ADR-0029 treated the Gemma terms as gated, while the catalogue lists the Gemma 4 files as `apache-2.0`; the check re-reads the pinned card and records what it says. If it names the Gemma terms, the field and the screen change, and the terms are shown before download.)
- **Llama:** a model or adapter we derive is named starting with "Llama", carries the licence copy and "Built with Llama", and links the acceptable use policy. Llama 3.1 and 3.2 have different licences.
- **Apache-2.0 and MIT** (Qwen, Mistral 3, gpt-oss): keep the notice with our copy.
- **Mistral 5 Ecosystem Open-Weight License** (Mistral 5 Nano, read 2026-12-26 at `mistralai/NemoChonk-Nano-95B-A7B-Preview` revision `001e8a39`, `LICENSE.md` SHA-256 `6fe2ba67…0d38b`): a modified MIT licence. Copies and derived files keep the notice. A licensee that runs a "Model as a Service" business, or whose group has more than 1 billion US dollars of revenue in 12 months, needs a separate licence from Mistral; "Model as a Service" means giving a third party access to the model with meaningful control over its inputs, parameters or training data; end-user products with the model solely inside specific features or harnesses, and relaying requests to models hosted by others, are not. Temporary internal testing and benchmarking (the gate) is exempt. The person downloads the file from the publisher, so the person is the licensee: the terms are shown before download, as for Gemma. Not listed until it is settled how the terms apply to shared and hosted use.

A model without a recorded check is not listed.

### 6. The catalogue is a grid: provider by size

Rows are providers, columns are four sizes defined by the memory of the computer. A cell holds at most one **default** model (more may be listed behind it). **A model that fails the gate leaves its cell empty**; the screen says so and offers a connection (§7). It never fills a cell with a model that failed.

| Size | Memory | File budget (Ready on the smallest computer of the band) | Features |
|---|---|---|---|
| **Small** | CPU only, or 8 GB | about 5 GiB | Chat and writing. Artifacts and tools are **off**, with a clear note saying why and how to turn them on (a connection or a larger model). |
| **Medium** | 16 to 24 GB | about 10.7 GiB | Chat, tools, and artifacts, documents, diagrams and Mermaid for the models that pass those suites. |
| **Large** | 32 to 64 GB | about 21 GiB | The same, with the longer context the model has been measured to hold (`effective_context`). |
| **Huge** | 96 GB and up | about 64 GiB | The same. Few models fit; see below. |

The file budget is the app's own rule (a computer's GPU budget is two thirds of its memory; `dn fit`) applied to the smallest computer of the band, so a cell's model shows **Ready** there, not "memory pressure". A feature is on for a cell only if that model passed the suite for it (§1); nothing is promised by size alone, except that Small has tools and artifacts off. A Small model is gated on the model check, no loops and injection only; the tool-call and artifact suites do not apply to it. "CPU only" means no usable graphics chip; speed there is the CPU floor in the v1.0 benchmark report, which is why Small is chat and writing.

**Phase 1: Qwen and Mistral, all four sizes.** Starting candidates, each to be confirmed against the publisher's newest release and licence when it is listed (the check of §5 reads the pinned card):

| | Small | Medium | Large | Huge |
|---|---|---|---|---|
| **Qwen** | Qwen3 4B | **Qwen3 8B (proposed default)** | Qwen3 30B-A3B | Qwen3 235B-A22B |
| **Mistral** | Ministral 3 3B | Ministral 3 8B, 14B | Mistral Small 24B | Mistral Small 4 (candidate), then Mistral 5 Nano |

Things the table does not say, and the owner should know:

- **Newer releases exist.** As of this note (2026-12-24), Qwen3.5 (released early 2026, Apache-2.0) and Mistral 3 (Ministral 3, Mistral Large 3, December 2025, Apache-2.0) are newer than the models the catalogue holds, and later ones may exist. Each cell takes the publisher's newest model that our llama.cpp runs and that passes the gate; older ones stay only if the newer fails.
- **Huge is mostly empty today.** Qwen3 235B-A22B at Q4_K_M is about 142 GB, which needs a 256 GB computer, not 96 GB; a 2-bit file (about 89 GB) fits 128 GB but would understate quality and is not a fair test. Mistral's large open model has 675B parameters; its Q4_K_M is about 405 GB and fits no personal computer. **Decided:** Huge starts at 96 GB. Its Qwen cell takes the newest Qwen (for example a Qwen3.5 mid-size model) that fits about 64 GiB and passes the gate; Mistral's Huge cell may stay empty, and the screen says so (Mistral Small 4, then Mistral 5 Nano, are now its candidates; see below). gpt-oss 120B (about 63 GB; phase 2) is the other likely first entry.
- **Mistral Small 4 is the first candidate for Mistral's Huge cell** (added 2026-12-26). It is a mixture of experts with 119B parameters, about 6B of them used per token, Apache-2.0, a final release (2603), and llama.cpp runs it. Its Q4_K_M is about 74 GB, over Huge's budget; a 4.25-bit file (IQ4_XS, about 58 GB) fits, so the gate is run on that file and the entry records it. Quantised files come from a community quantiser today, not from Mistral; the entry pins the file by revision and SHA-256 like any other (§3), or we make our own quantisation (§4). It is listed when it passes the gate on a 96 GB or larger computer.
- **Mistral 5 Nano is the second candidate for Mistral's Huge cell**, behind Mistral Small 4. It is a mixture of experts with 95B parameters, about 7B of them used per token, so on a 96 GB computer it should answer at about the speed of an 8B model. Its Q4_K_M is about 57 GB, inside Huge's budget. It is listed only when all of these hold: the publisher's final release replaces the preview of 17 December 2026 (a preview's files may change); the app's llama.cpp runs it; the licence check of §5 is settled; and it passes the gate on a 96 GB or larger computer.
- **Medium and Large overlap on Mistral:** Ministral 14B (about 8 GB) is Medium; Mistral Small 24B (14.3 GB) is Large.
- **Llama 3.2 3B stops being the default recommendation for new chats.** It solves 2% of the artifact tasks and, in the Roles evaluation, chose the right role less often than Qwen3 8B (45% against 88%). It is not in the grid in phase 1. The Small column's 3B to 4B models take over the 8 GB recommendation, and the catalogue's `recommended.memory_gb` is replaced by the grid. It can stay as the setup helper's model if that job passes its own check (§7).

**Phase 2: Llama, DeepSeek, gpt-oss, Gemma** (added one provider at a time, each after phase 1's gate is working):

- **Llama:** weak at tools and artifacts in our measurements (Llama 3.1 8B 50%, Llama 3.2 3B 2%), and its licence adds the naming rule of §5. Listed only if a model passes.
- **DeepSeek:** its own models are about 670B parameters, which fit no cell; its smaller "distilled" models are Qwen and Llama models retrained, so they sit in those providers' rows by their base, not as DeepSeek models. Revisit when DeepSeek publishes a model that fits a cell.
- **gpt-oss:** strong candidate. gpt-oss 20B (11.6 GB) is Large (memory pressure at 16 GB, per the v1.0 report) and gpt-oss 120B (about 63 GB) is the likeliest first Huge entry.
- **Gemma:** strong candidate. Gemma 4 E2B is Small, Gemma 4 12B QAT Medium, Gemma 4 26B-A4B Large. The Gemma terms of §5 apply.

### 7. Everything else: connection only

Other models come by connection: a provider key (BYOK), the person's own server (any OpenAI-compatible endpoint, for example one they run with llama.cpp), or Open Model Link (ADR-0030). Removed from the app: search and add from Hugging Face, the add-model deep link, loading a file from disk, and listing files from the Hugging Face cache. `dn run` and `dn eval` keep taking a model file path (`--model`); the gate itself needs it, and it is a developer command, not a screen. "Own server" is the path ADR-0011 §4 already gives Ollama, LM Studio and vLLM (the OpenAI-compatible backend), not a new one. `HF_ENDPOINT` stays, for downloading catalogue files through a mirror.

**Two other ADRs change with this.** ADR-0030's `capability_missing` answer carried the `almend://models/add` link; it carries a link to the catalogue screen, filtered by capability, instead. ADR-0029 tells the person "you can still add models yourself" and keeps the setup helper outside the catalogue; the sentence becomes "connect your own", and the helper becomes a catalogue entry with its own check (its quantised file is small; it is not a chat default, so it needs the tool-call and licence checks, not the artifacts suite).

**Migration for existing installs.** Update never deletes a file. A model on disk that is not in the catalogue is listed once under "Not in the catalogue" with its size and a **Remove** button; chats and Roles that used it show "model not available" and ask for another. A one-time notice says why and points to "connect your own server". **Decided:** one release of grace. Such models keep working, labelled "not tested", so nobody loses a working setup the day they update; the removal date is in the notice.

### 8. Screens

The Models page loses the search and add-file entries, shows the grid (an empty cell says so), the tested badge and, for Gemma, the terms before download, the note on what Small turns off, and gains "Connect your own" and the migration section of §7. These are drawn in the Design System after the owner approves the direction.

### 9. Adapters tuned for Almend

A LoRA adapter that passes ships through the same catalogue, as an entry of kind `adapter`: its GGUF file lives in our repo (§4), the entry pins the base model's SHA-256, the adapter's own SHA-256, the recipe and a description of the training data (synthetic only), and the **same gate**, run for base plus adapter against the base alone, with both scores shown. It is loaded through the existing adapter path (`dn-inference`, #589) and listed as the base model "tuned for Almend". The base licence's rules travel with it (§5; for Llama, a name starting with "Llama"). If the adapter loses to its base on any suite, it is not listed. A merged model is the alternative (larger download); the adapter is smaller and recommended. The experiment that produces the first candidates is separate and has no effect until it passes.

### 10. First gate runs: the phase-1 cells, in this order

1. **Qwen3 8B** (Medium): the only model measured on the artifact tasks (89%); it is on the owner's Mac.
2. **Qwen3 30B-A3B** (Large): on the Mac, in two quantisations (Q4_K_M and IQ4_XS).
3. **Mistral Small 24B** (Large): on the Mac.
4. **Qwen3 4B** (Small): needs downloading; also run once with tools and artifacts, as an experiment to see how far down they go (Small stays off unless the owner changes it).
5. **Ministral 3 3B, 8B and 14B** (Small and Medium): need downloading.
6. **Qwen3.5 and Mistral 3 models** that run in our llama.cpp, in the cells above, before Qwen3 and Mistral Small are fixed as defaults.
7. **Qwen3 235B-A22B and Mistral's large model** (Huge): last; fitted to the 64 GiB budget of §6 first.

Models on the Mac outside phase 1 (gpt-oss 20B and 120B, Gemma 4 12B and 26B-A4B, Llama 3.1 8B, Llama 3.2 3B) wait for phase 2. Larger models in the Hugging Face cache (Qwen3 32B, Llama 3.3 70B) are not listed.

## Options considered

| Option | For | Against |
|---|---|---|
| **This note**: tested catalogue, other models by connection | The app works with what it lists; no broken first experience | Fewer choices; each model's gate run costs hours; a release per new model |
| Keep adding from any repo, mark untested ones | Most choice, little work | The broken-app experience remains; "untested" is read as "unsupported at your risk" |
| Catalogue plus an "untested" section | Choice stays | Same, with more screens |

## Consequences

- **Easier:** support has a short list; every listed model has numbers and settings; the first run works.
- **Harder:** keeping the gate current costs eval time on each release and on each new model; people with niche models lose a path (connection only) and see a migration notice once.
- **Revisit:** a signed catalogue between releases; a Small cell with no passing model; the lower edge of Huge; thresholds after the first full run.

## Action items (none start before approval)

Write the documents, diagrams and Mermaid suites; settle the thresholds and Huge's lower edge; add `tested`, `settings`, `licence_check`, `provider`, `size` and `origin` to the catalogue schema and its test; the Models page and migration screens (Design System first); remove the Hugging Face search, deep link, file and cache paths with the migration; run the gate in §10's order (phase 1), then phase 2; the licence checks.
