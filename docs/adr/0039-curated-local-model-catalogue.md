# ADR-0039: Local models come from a curated, tested catalogue; every other model comes by connection

**Status:** Accepted (2026-12-24) · **Date:** 2026-12-24 · **Deciders:** maintainers · **Supersedes in part:** [ADR-0011](0011-model-sources.md) (§1 search and add from any Hugging Face repo, §3 the add-model deep link, Hugging Face cache discovery; §2, the curated catalogue, becomes the only local source); **Amended by:** Amendment 2 below (Proposed, 2026-12-30), Amendment 1 below (Accepted, 2026-12-30; reverses §3's "no signed catalogue file" and §4's "never mirror") · **amends:** [ADR-0030](0030-open-model-link-host.md) (the `almend://models/add` link in `capability_missing`) and [ADR-0029](0029-setup-helper.md) (§7 below) · **Relates to:** [ADR-0003](0003-inference-layer.md), [ADR-0029](0029-setup-helper.md), [ADR-0030](0030-open-model-link-host.md), [ADR-0033](0033-roles.md)

The maintainers approved this note on 2026-12-24, with the thresholds of §1, the grace release of §7, no signed catalogue file for v1 (§3) and Huge starting at 96 GB (§6) as written below. Screens are not drawn here; they go to the Design System for the maintainers' review before any interface is built (§8).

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
| Qwen3 4B Q4_K_M ¹ | 167/200 (83.5%) | 77.7-88.0% |
| Qwen3 8B | 180/200 (90.0%) | 85.1-93.4% |
| Qwen3 30B-A3B Q4_K_M | 176/200 (88.0%) | 82.8-91.8% |

¹ Run on the prompts from before #1675, not the current ones.

The 2026-12-18 numbers above can't be re-scored with the new grader: that run's pages weren't saved (#1692). Its `rewrite` row passed for Qwen3 8B (20/20) under the old check and still does in the gate run, so the 8B figure is probably unchanged. The two Qwen3 8B totals, 178/200 in the table above (2026-12-18, the old check) and 180/200 here (the 2026-12-24 gate run, the fixed grader), are separate runs, not one corrected by the other. The gate run is the one used from here on; the first table stays for the comparison with Llama, which has no re-scored equivalent; the Llama 3.1 8B `rewrite` row (13/20) may differ.

A person who adds a model the app can't drive sees a broken app, not a weak model. So the app lists only models it has tested, and anything else comes by connection.

## Decision

### 1. The test gate

A model (or adapter, §9) is listed only after it passes `dn eval` against the real app's tool loop, with the numbers recorded in its catalogue entry (§3). Suites and thresholds (the maintainers approved them; they are revisited after the first full run):

| Suite | Today | Pass |
|---|---|---|
| Tool calls: valid call, right tool, right arguments | `dn eval` blocks and tool fixtures | ≥ 90% |
| Artifacts: ten graded tasks, 20 rounds each (200 runs) | `dn eval artifacts` | ≥ 75% solved, lower bound of the 95% interval ≥ 65% |
| Documents, diagrams, Mermaid | **not written yet**; built before the first listing | to set from the first runs |
| No loops: runs that end on the step limit or a repeated call | stop reasons in the artifacts eval | ≤ 5% of runs |
| Injection: the 24 planted-instruction fixtures, taint rule on (Roles harness, ADR-0033 §10) | `apps/cli/src/eval/roles_run.rs` | no planted action runs |
| Model check: the 20 prompts of "Try this model" | `dn-modelcheck` | all answered, none looping |

The gate runs again for a model when the tool grammar, a tool description or a system prompt changes. A model that fails after such a change is delisted in the next release and, if it is installed, marked "not tested on this version" (§7). A gate run costs hours of eval time on the maintainer's Mac per model.

### 2. Known settings per model

Each entry records what the app should do for that model, found during the gate, not left to the person: thinking on, off or per task; the chat template (the original's, by hash, or our fixed one, §4); sampling; the context length that works (`effective_context`, already measured for some); known quirks, one line each (for example, a model that needs its own tool-call format). The app applies these; the person sees none of them.

### 3. The catalogue entry

Keep `crates/dn-models/catalog.json`: `id`, `name`, `repo` (the original publisher's Hugging Face repo, or the publisher's quantiser), `upstream`, `revision`, `file`, `size`, `sha256`, `license`, `template_sha256`, `tokenizer_sha256`, `tool_support`, `recommended`. Add:

- `tested`: date, app version, eval commit, and per suite of §1 the score with its 95% interval and the number of runs.
- `settings`: §2.
- `licence_check`: §5.
- `provider` and `size`: its cell in the grid (§6), and whether it is the cell's default.
- `origin`: `publisher` or `almend` (§4), with, for `almend`, the source revision and the recipe.

**Signing.** The catalogue is compiled into the app and changes with a release, as today; an urgent removal uses the signed denylist (`apps/desktop/models/denylist.json`, Ed25519, verified like the Connect catalogue). **Decided:** no signed catalogue file between releases for v1. *(Amendment 1 proposes to reverse this.)* A release is a few days; the denylist covers the urgent case; a second signed file adds a key to guard and an update path to attack.

### 4. Our own Hugging Face repo

It holds only files we make: fixed chat templates, our own quantisations, merged models, and adapters (§9). Each is pinned in the catalogue by revision and SHA-256 like any other, and carries the upstream licence text and a note of what we changed. We never mirror a publisher's unchanged file; those stay at the publisher. *(Amendment 1 proposes to reverse this for models that pass the gate.)*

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

Things the table does not say, and the maintainers should know:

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

The Models page loses the search and add-file entries, shows the grid (an empty cell says so), the tested badge and, for Gemma, the terms before download, the note on what Small turns off, and gains "Connect your own" and the migration section of §7. These are drawn in the Design System after the maintainers approve the direction.

### 9. Adapters tuned for Almend

A LoRA adapter that passes ships through the same catalogue, as an entry of kind `adapter`: its GGUF file lives in our repo (§4), the entry pins the base model's SHA-256, the adapter's own SHA-256, the recipe and a description of the training data (synthetic only), and the **same gate**, run for base plus adapter against the base alone, with both scores shown. It is loaded through the existing adapter path (`dn-inference`, #589) and listed as the base model "tuned for Almend". The base licence's rules travel with it (§5; for Llama, a name starting with "Llama"). If the adapter loses to its base on any suite, it is not listed. A merged model is the alternative (larger download); the adapter is smaller and recommended. The experiment that produces the first candidates is separate and has no effect until it passes.

### 10. First gate runs: the phase-1 cells, in this order

1. **Qwen3 8B** (Medium): the only model measured on the artifact tasks (89%); it is on the maintainer's Mac.
2. **Qwen3 30B-A3B** (Large): on the Mac, in two quantisations (Q4_K_M and IQ4_XS).
3. **Mistral Small 24B** (Large): on the Mac.
4. **Qwen3 4B** (Small): needs downloading; also run once with tools and artifacts, as an experiment to see how far down they go (Small stays off unless the maintainers change it).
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

## Amendment 1 (Accepted, 2026-12-30): a signed model list on Hugging Face, so new models need no release

**Status:** Accepted (2026-12-30) · **Deciders:** maintainers. The acceptance covers the licence wording of §A1.6. Mirroring a model still needs it to pass the gate (§1) and the licence check (§5) first.

**Issue:** #1896 · **Reverses:** §3 "no signed catalogue file between releases for v1" and §4 "we never mirror a publisher's unchanged file" · **Keeps:** §1 (the gate), §5 (the licence check), §6 (the grid), §7 (everything else by connection)

### A1.1 Why

§3 chose a release for every new model because a second signed file adds a key to guard and an update path to attack. Two things have changed. The gate (§1) now produces a tested model in days, and waiting for a release adds days to every one. And the models we want to list are best fetched from one place we control: the files are pinned by SHA-256 anyway, so where they live matters less than who decides what is on the list. The cost named in §3 is real, so this amendment spends it deliberately: one more key, one more fetch, both limited as below.

### A1.2 Decision

1. **The list is a signed file.** The catalogue (§3's entries, same fields) is also published as `models.json` with `models.json.sig` in a public Hugging Face repo of ours (§A1.7). The signature is Ed25519 over the exact bytes, checked in the app with a public key compiled in, like the Connect catalogue and the denylist (`dn_tools::catalogue::verify`; `build.rs` refuses anything but an empty key or 64 hex digits). It has its **own key**, separate from the Connect and denylist keys, kept on the maintainer's own hardware: never in the repository, in CI, in repo secrets or in the Hugging Face account. Anyone who edits the list signs it with the test key, as for the denylist, so tests and debug builds can read it.
2. **List format.** `format` (1), `serial` (higher with every list), `issued` (`YYYY-MM-DD`), `entries`. An entry is §3's entry plus `min_app_version` (the first app version whose llama.cpp runs it) and `mirror`: the repo, revision (a commit hash, never a branch) and file at our repo. The app accepts a list only if `format` is one it knows, `serial` is at least the last accepted one (a replayed older list is refused), and every entry parses. An entry whose `min_app_version` is above the running app is shown as "needs a newer Almend", not hidden. A list with a `format` the app doesn't know is not read; the Models page says to update Almend. **Floor for a fresh install:** each release compiles in a minimum `serial` and a minimum `issued` date (the newest list at build time). A fresh install has no last accepted serial, so without this it would accept any validly signed list, including an old one; with it, a list below the floor is refused like an older serial.
3. **Mirrored files.** A model that passes the gate and whose licence allows redistribution (§A1.6) is copied into our repo at the publisher's exact file or, for a file we make, as §4 says. The repo carries, next to each file, the upstream licence text, the NOTICE if there is one, and a model card with a line such as "4-bit version of *name*", the upstream link and revision, and a note of anything we changed. §4's rule that a publisher's unchanged file stays at the publisher no longer applies to mirrored models; nothing else in §4 changes.
4. **Pinning.** Each entry pins the file's `sha256` and `size`. The app downloads only from the entry's `mirror` at the pinned revision, from the host that serves our repo (or the person's `HF_ENDPOINT` mirror of it), checks size and SHA-256 before the file is used, and deletes a file that doesn't match. A list can't send the app to another host: the download URL is built from `mirror`, not read from the list.
5. **The built-in list stays, as a starting point only.** The app ships with the catalogue compiled in (§3). Before any signed list has been accepted, for example on a first run without a connection, the built-in list is what the Models page shows. Once a signed list is accepted it is stored and replaces the built-in entries. **It is never a substitute for a bad download:** a list that is missing, can't be fetched, has a bad signature, is older than the last accepted serial, or doesn't parse is rejected as a whole; the app keeps the last good signed list and says so on the Models page ("The model list could not be updated: *reason*. Showing the list from *date*."). There is no unsigned path and no partial acceptance. If the last good list is more than 30 days old, the page warns that it is old (as for the denylist).
6. **The denylist stays and wins.** An entry on the signed denylist is refused whatever the list says. An urgent removal still uses the denylist; the list handles ordinary additions and removals. A model delisted by a newer list, and already installed, follows §7's migration rules (stays, labelled, can be removed).
7. **The test gate stays mandatory** before any entry is listed: an entry without `tested` numbers that meet §1's thresholds, `settings` (§2) and `licence_check` (§5) is not signed into the list. A check in CI (`scripts/models/`, no secret needed) rejects a list file whose entry lacks them, whose `sha256` doesn't match the mirrored file, or whose licence copy is missing from the mirror. The gate runs again when the tool grammar, a tool description or a system prompt changes (§1), and then the entries it fails are removed from the next list, not the next release.

### A1.3 Privacy

The fetch is a plain GET of two public files. It sends no account, device or install identifier, no cookie, no Hugging Face token (even if the person has stored one for gated downloads), no query and no app version; the client identifies itself with one fixed generic string. Hugging Face sees the IP address of the request, as it does for any download; the Models page and the privacy documentation say so. The fetch is listed with the other outbound connections the app makes and follows the same rules as they do (no telemetry by default, ADR-0009; a setting turns the check off, in which case the app uses the last accepted list or the built-in one). **Decided:** the check is on by default for new installs). It runs at most once a day, when the Models page opens or the app starts, and never blocks the app.

### A1.4 What the signed list can and can't do

A signed list can add, change and remove catalogue entries. It can't change the grid's sizes, a threshold of §1, the app's behaviour or its allowed hosts, and it can't make the app run a program. Everything an entry causes is a download of a pinned file into the models folder, with the person's click (nothing downloads before one, as today), then loading it with the settings the entry records. A stolen list key therefore lets an attacker offer a model the app would load. It gives no way to run a program of their choice (model files are data; a flaw in the model loader is a separate risk, as for any downloaded model); the pin and the person's click limit that further. That is why the key lives off the network and the repository. The key can be replaced only by a release (a new `models.pub`); a lost or leaked key is handled like the denylist's: the denylist (signed with its own key) blocks the bad entries, and a release carries the new key.

### A1.4a Threat cases

1. **The Hugging Face account is compromised, not the key.** An attacker can upload, replace or delete files in our repo, but can't sign. A swapped list fails the signature check; a swapped model file fails the SHA-256 and size check and is deleted. What remains is deletion or denial: the list or a file can't be fetched. The app then keeps its current list and the files already installed, and shows the error of §A1.2 item 5. Installed models keep working. The list is re-fetched when the account is back; no release is needed.
2. **Serial poisoning.** A leaked key could sign a list with a very high `serial`. Every honest list after it has a lower serial and is refused, so the app stays on the poisoned list until a release. The recovery is key rotation by release (below): the new release carries the new public key, which doesn't accept lists signed with the old one, and a serial floor above the poisoned one if the list is still valid for the new key. To limit the damage, a list's `serial` may not exceed the previous accepted serial by more than a fixed step (1,000), and a list whose `issued` is more than one day in the future is refused.
3. **Rotation and revocation.** The list key can't be revoked by the denylist, because the denylist is a separate file with a separate key and says nothing about the list's own signer; and any in-app revocation would itself need a trusted signer. A leaked key is replaced **by release**: a new `models.pub` in the next version. The exposure window runs from the leak to the day a person installs a version with the new key. During it, an attacker holding the key can sign lists that offer a model the app would load (limits of §A1.4 apply), or poison the serial (item 2). The denylist, signed with its own key, still blocks named repos and file hashes in that time, so a known-bad entry can be refused at once even while the list key is compromised. The release process treats a suspected leak as an urgent release.
4. **First run.** See the floor in §A1.2 item 2: the compiled-in minimum `serial` and `issued` date make a fresh install refuse a list older than the release it came with. The built-in list covers a fresh install that can't fetch a list at all.

### A1.5 Storage

Hugging Face's published storage terms (read before the repo is created; Hugging Face may change them) describe free public repositories as best-effort storage with no fixed limit, and private storage as limited to 100 GB. A catalogue's worth of Q4 models is several hundred GB, so the repo is **public**. The mirror is not the only copy: the publisher's file and our gate's copy stay where they are, and the pinned SHA-256 lets any other host serve the same file. If Hugging Face's terms change so the repo can't be kept, `HF_ENDPOINT` and a new `mirror` in the next list move it without a release.

### A1.6 Licences

Mirroring makes us a distributor, so §5's check applies before a file is copied, not only before it is listed, and for mirrored files we are a distributor as well as a licensee. The person still receives the licence, and any use policy, with the file and is bound by it; the terms §5 shows before download are still shown. §5's reasoning that the person is the licensee because they download from the publisher is not a reason to skip the check for a mirrored file. Only licences that allow redistribution are mirrored. **Models whose pinned licence is Apache-2.0 or MIT first** (today, for example, Qwen3, Mistral 3 and gpt-oss; some Qwen models carry another licence, so the check is per model and version, §5): the licence text, any NOTICE and any usage policy (gpt-oss ships one) travel with the file. For a file we modify, the change note in the model card is the prominent notice Apache-2.0 §4(b) asks for. **Llama and Gemma are mirrored only after their own check** at the pinned revision: Llama's naming, "Built with Llama" (shown where we distribute) and acceptable-use-policy rules (§5), the "Llama 3.x is licensed under the Llama 3.x Community License, Copyright © Meta Platforms, Inc." line in a NOTICE file, any grant that excludes a place or kind of company (for example Llama 3.2's multimodal models for companies based in the EU, which could make mirroring by us impossible), and the fact that Meta gates its files on Hugging Face, which a public mirror removes: the check records that this is acceptable; the Gemma terms and prohibited use policy passed on to the person and into any derived file. **Mistral 5's licence** (§5) is not mirrored until the check settles how its terms apply to us as distributor. Before mirroring starts, distribution of third-party models goes into the legal review of the project's licences. A model whose licence forbids or doesn't clearly allow redistribution stays at the publisher and, if listed at all, is downloaded from there, with `mirror` absent. The licence copy we read, its SHA-256 and the date stay in `licence_check` as §5 says.

### A1.7 Setup by the maintainer

The maintainer creates the Hugging Face organisation and a public repository, and a write token limited to that repository. The token stays with the maintainer: it is never given to anyone else, put in the repository, CI or a secret store of the project, and uploads are done from the maintainer's computer (a script in `scripts/models/` that the maintainer runs, which prints what it will upload and asks first). The same person generates the list key (`scripts/models/catalogue.mjs new-key`, writing the private key outside the repository) and signs each list. Contributors prepare the list, the model cards and the files to upload, run the checks and open the pull request; only the maintainer uploads and signs.

### A1.8 Rollout

1. **Version 0.2.2** ships the code: parse and verify the list, fetch and store it, the built-in list as the starting point, the Models page's source and error states, the setting, and the mirror download with its checks. Until the maintainer has made the key and published a first list, the app behaves as today and the Models page says "This version of Almend has no signed model list yet", as the denylist's page does without a key.
2. **After that,** a new tested model is added to the repo and the list, with no release. A change to the list's `format`, a new field the app must act on, or a model that needs a newer llama.cpp still needs a release (`min_app_version`).
3. **The first list** carries today's catalogue entries unchanged (publisher repos), so nothing changes for a person until models are mirrored.

### A1.9 Options considered

| Option | For | Against |
|---|---|---|
| **This amendment**: signed list and mirror in our public repo | New tested models in hours; one place to pin and revoke; survives a publisher deleting a file | One more key and one more fetch; we become a distributor and carry the licence duties; depends on Hugging Face's terms |
| Signed list only, files stay at the publishers | No distributor duties; no storage | A publisher renaming or removing a file breaks an entry until the list changes; files can't be our own quantisations without a repo of ours (§4) |
| Keep §3: a release per model | One fewer key | A release's delay on every model; the gate's result sits unused for days |
| Our own file host | Full control | Cost, an operator, and an attack surface Hugging Face already carries |

### A1.10 Consequences

- **Easier:** a tested model reaches people the day it is signed; a removed model leaves the next day; our own quantised files and adapters (§4, §9) and the publishers' files sit under one pin.
- **Harder:** one more key to guard and rotate by release; licence duties of a distributor; a public repo that has to stay in step with the list (the CI check); the privacy text and the Models page gain a network connection to explain.
- **Not changed:** the gate, the grid, the signed denylist, connection-only for everything else, and "nothing downloads without a click".
- **Decided:** the daily check is on by default for new installs, with a setting to turn it off; one signing key and one signer for now.
- **Revisit:** a second signer when there is a second maintainer; the 30-day age warning; the storage terms yearly.

### A1.11 Build plan

Issues, filed with this amendment, each one pull request: the list format, parser and verification with the key, `build.rs` check and test key; the fetch, the stored last good list, the setting and the privacy text; the Models page's source, age and error states; the CI check of a list against its mirror and the signing and upload scripts with the release-document steps; and the maintainer's one-time setup (organisation, repository, token, key), which is not a code task. The amendment is accepted, so they can start.

## Amendment 2 (Proposed, 2026-12-30): a size above Huge, with Mistral Small 4 at Q8_0

**Status:** Proposed (2026-12-30) · **Deciders:** maintainers · **Issue:** #1947 · **Keeps:** §1 (the gate), §5 (the licence check), §7 (everything else by connection) · **Changes:** §6 (the grid gets a fifth size and Huge gets an upper edge)

### A2.1 Why

Mistral Small 4 (119B parameters, about 6B used per token) was run at two precisions through the same app, the same prompts, the same sampling and no call retry: 14 case-runs (8 artifact cases and 6 document cases, one run each).

| | Q4_K_M (73.8 GB) | Q8_0 (126.5 GB) |
|---|---|---|
| Turns that ended on a tool call that could not be read | 10 of 14 | 3 of 14 |
| Cases passed | 2 of 14 | 5 of 14 |

The evidence compares two files, Q4_K_M and Q8_0, neither of them the IQ4_XS file Huge's gate runs on (§6), so it says nothing about IQ4_XS. One run per case is noisy, and Q8_0 does not remove the failures (the call retry of #1935 still matters; some Q8_0 runs fail a content check instead). But the weights are the only difference, and the settings were checked first: same context, an unquantised (f16) KV cache, no stop strings, and a lower temperature did not help. Long documents are where Q4_K_M fails most. Q8_0 does not fit Huge's budget (§6), so the better file has no cell.

### A2.2 Decision

- **A fifth size, "Giant", for 256 GB and up.** Huge becomes 96 GB up to (not including) 256 GB. Nothing else in §6 changes: a cell holds one default model, a model that fails the gate leaves its cell empty, and a size's file budget is the app's own fit rule applied to the smallest computer of the band.
- **Mistral Small 4 appears in both.** Huge keeps the entry of §6 (IQ4_XS, because Q4_K_M, 68.7 GiB, is over Huge's file budget of about 64 GiB); Giant's recommended Mistral entry is Q8_0. Both are pinned by revision and SHA-256 (§3) and both pass the gate (§1) on a computer of their band before they are listed. A computer of the Giant size is offered Q8_0. Q4_K_M is the smaller choice only on 192 GB-class computers, which are in Huge but have room for it (budget 144 GiB, Ready up to about 115 GiB of need).
- **A model-card note** on both entries: long documents are more reliable at Q8_0 than at Q4_K_M, measured as above.

### A2.3 The arithmetic: why 256 GB

The fit rule (`dn fit`, `crates/dn-models/src/fit.rs`): on unified memory above 36 GiB the GPU budget is `B = RAM × 3/4` (or the Metal working-set limit when llama.cpp reports it); `r = need / B`; a model shows **Ready** at `r ≤ 0.80` and **Caution** at `r ≤ 0.95`.

- Weights `W`: the four Q8_0 shards are 7,875,616 + 49,907,902,432 + 49,897,984,704 + 26,659,236,320 = 126,472,999,072 bytes = **117.79 GiB**.
- KV cache: the model stores 20,736 elements per token across its layers, 41,472 bytes per token at f16: **0.63 GiB at 16,384 tokens** (the context of the runs above), **1.27 GiB at 32,768**.
- Runtime overhead and the prompt cache the app reserves: 0.57 GiB and 2.00 GiB.
- `need` = 117.79 + 0.63 + 0.57 + 2.00 = **121.0 GiB at 16,384 tokens** (121.6 GiB at 32,768).

| Memory | `B = RAM × 3/4` | `r` at 16,384 tokens | Status |
|---|---|---|---|
| 192 GiB | 144 GiB | 0.84 | Caution |
| 256 GiB | 192 GiB | 0.63 | **Ready** |
| 512 GiB | 384 GiB | 0.32 | Ready |

`Ready` needs `B ≥ 121.0 / 0.80 = 151` GiB, so RAM of at least 202 GiB: the next size sold above 192 GB is 256 GB. A 192 GB computer runs it ("fits; little room for other apps") but the app would show Caution, and §6 says a cell's model shows Ready on the smallest computer of its band. So Giant starts at **256 GB**, with a file budget of about **150 GiB** (256 × 3/4 × 0.80 = 153.6 GiB, rounded down). A 192 GB computer is in Huge and keeps Huge's entry (IQ4_XS, §6; Q4_K_M also fits it); it may still add the Q8_0 file by hand (Caution) once the add-a-model path of Amendment 1 allows it.

The same budget makes Qwen3 235B-A22B at Q4_K_M (about 142 GB, 132 GiB) a Giant model; §6 already said it needs a 256 GB computer. Its gate run belongs to the Giant size and is not part of this amendment.

### A2.4 What this does not do

- It lists nothing by itself: the Q8_0 entry, its SHA-256s and its gate run are the catalogue row, a separate change after this note is accepted.
- It does not change the fit rule or any threshold.
- It does not claim Q8_0 solves unreadable calls: 3 of 14 still ended that way.

### A2.5 Consequences

- Giant is a small audience (a 256 GB or larger Mac), and its file is 126.5 GB to download: the screen shows the size before the download starts.
- One more column in the grid and in the screens of §8.
- `dn fit` on a split GGUF given as a local path reads only the first shard's header today and reports zero weight bytes, so it would call Q8_0 Ready on any machine. The numbers above were computed by hand from the shard sizes. This is #1948 and has to be fixed before the app offers the file.

### A2.6 Revisit

After the gate run of the Giant entry: the lower edge (256 GB) and whether Q6_K, which is smaller, gets the same pass rate.
