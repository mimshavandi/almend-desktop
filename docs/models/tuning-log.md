# Model tuning log

A shared record of how per-model behaviour was tuned: what went wrong, what we changed, what we
**predicted** and what we **saw**. It's grouped by recurring problem, not by model or date, so a
fix found for one model is the first thing to try on the next.

The approach follows "Self-Improvement Memory" (arXiv 2611.18856, CC BY 4.0). In that paper, a
harness tuned on one model and moved to another kept more of its gains with this kind of memory
than without.

## The rule

1. **Before tuning a model new to the catalogue,** read this log. Look for problems that sound
   like what you see.
2. **Before changing a per-model setting,** add or extend a problem entry and write the
   **prediction first**: which `dn eval` cases or suites should improve, and roughly by how much.
   Per-model settings include the chat template, reasoning level per request kind, tool-call
   format, output or length limits, and sampling (temperature, top-p, top-k, min-p).
3. **After the run,** fill in what you observed: fixed, missed, regressed and the scores. Mark
   the attempt accepted or reverted, and link the PR.
4. **Never delete an attempt.** Reverted and failed attempts stay: knowing what didn't work is
   half the value.
5. **Use only facts.** Leave a field as "not measured" rather than guess. No real names, and no
   personal data in examples.

## Format

Append an attempt under its problem, newest last. Start a new problem when the root cause is new.

```markdown
### <Problem: one sentence naming the root cause, e.g. "gpt-oss stops before calling the save tool">
Seen on: <models> · First logged: <date>

#### <YYYY-MM-DD> · <model> <quant> · <short name of the change>
- **Change:** <files or setting>
- **Why:** <the reasoning>
- **Predicted (before the run):** <dn eval suite/cases expected to improve, and by roughly how much>
- **Observed:** <fixed / missed / regressed, scores, run command> (or "not measured yet")
- **Result:** accepted | reverted | open · <PR link>
```

**Size.** When a problem grows past about ten attempts, summarise its older attempts into one
line each (date, change, result, PR link), and keep the full text of the last few.

---

## Problems

### A turn can write until the context window is full, and the person gets nothing back
Seen on: gpt-oss-20b (Q4_K_M) · First logged: 2026-12-19

A chat request named no output limit, so the model could reason and write until the window was
full. In the preview build that prompted the fix, a `chat.reply` turn on
`local:gpt-oss-20b-q4_k_m` stopped on `length`: 6,793 input and 25,975 output tokens (the whole
32,768-token window), in 357 s. On a length stop, the agent loop drops a half-written tool call,
and the UI showed only a fixed line.

#### 2026-12-19 · gpt-oss-20b Q4_K_M · default output limit, and a length-stop note
- **Change:** a request with no output limit gets half the context window (at least 8,192 tokens,
  never more than is left); a named limit is unchanged. A step that ends on the length limit
  carries a plain note that the chat shows (`worker.rs`, the stop note in the chat UI).
- **Why:** reasoning and a whole-file artifact call (4–8k tokens) share the limit; a quarter of
  the window would cut honest turns short. The PR calls half "a first value, not a measured one".
- **Predicted (before the run):** not written down; this log didn't exist yet.
- **Observed:** not measured on a real model in the PR. Unit tests and workspace tests passed.
  The value was to be re-set from one real gpt-oss artifact turn.
- **Result:** accepted · #1161

#### 2026-12-20 · gpt-oss-20b (harmony) and OpenAI · reasoning level per request kind
- **Change:** a `Low` reasoning level. `artifact.*` callers, and a chat turn with artifact tools
  on in a conversation that already holds an artifact, reason at the lowest level; prose callers
  stay at medium. gpt-oss's harmony prompt asks for "Reasoning: low"; OpenAI gets
  `reasoning_effort: low`; backends with only on/off still reason. Reasoning tokens are counted
  per run (`app_runs.reasoning_tokens`).
- **Why:** such a turn mostly rewrites the file, and reasoning shares the output limit with it.
  The failing turn behind #1161 was one of these.
- **Predicted (before the run):** not written down; this log didn't exist yet.
- **Observed:** not measured on a real model in the PR. The worker's reasoning-token count was
  left for the gpt-oss run that re-sets the output limit.
- **Result:** accepted · #1178

### Every local model sampled with the same settings, not its publisher's
Seen on: every local catalogue model · First logged: 2026-12-23

A chat request sets no temperature, so the in-process engine used 0.7 with top-k 40, top-p 0.95
and min-p 0.05 for every model (#1364). Publishers recommend other settings. The table is in
#1364: Mistral Small 0.15; Gemma 4 1.0 / 0.95 / 64; gpt-oss 1.0 / 1.0; Llama 3.x 0.6 / 0.9; Qwen3
0.7 / 0.8 / 20 / 0 without thinking and 0.6 / 0.95 / 20 / 0 with it; Qwen2.5 0.7 / 0.8 / 20.

#### 2026-12-23 · all local catalogue chat models · publisher sampling from the catalogue
- **Change:** an optional `sampling` per entry in `crates/dn-models/catalog.json`, used by
  dn-inference when a request sets no temperature. Phi-4 mini has none, because its publisher
  gives none.
- **Why:** these are the settings the publishers tuned and evaluated with. A request that sets its
  own temperature (extraction, the evals) is unchanged.
- **How it's measured:** `dn eval artifacts --cases evals/artifact-tools/cases.json --repeats 3`
  (20 prompts) with reasoning off, before (`--temperature 0.7`, the old settings exactly) and
  after (`--model-sampling`). Scores: prompts that made an artifact, and artifact calls accepted.
  A model *regresses* when its mean made-an-artifact count after is below its lowest single
  repeat before. It ships only if it doesn't regress. (The first try used the built-in set: one
  prompt, which no run of Llama 3.2 3B or gpt-oss 20B passed, before or after, so it couldn't
  tell the settings apart. Changed before any comparison was made.)
- **Predicted (before the run):**
  - Llama 3.2 3B, Llama 3.1 8B, Qwen2.5 0.5B, and the Qwen3 models without thinking: no change
    beyond noise (within ±1 case).
  - Mistral Small 24B (0.15): as good or better, steadier across repeats.
  - Gemma 4 (1.0, top-k 64) and gpt-oss 20B (1.0, top-p 1.0, no min-p): more varied output;
    pass rate the same or slightly lower, a drop of up to 1–2 cases. These are the most likely
    to regress.
- **Observed:** prompts that made an artifact, per repeat (of 20), before → after:
  | Model | Before | After | Verdict |
  |---|---|---|---|
  | Qwen2.5 0.5B | 13, 9, 13 | 9, 10, 14 | ships |
  | Llama 3.2 3B | 19, 19, 19 | 18, 18, 19 | **regresses** (mean 18.3 < 19) |
  | Qwen3 4B | 19, 20, 20 | 19, 19, 19 | ships (mean 19 = lowest before) |
  | Gemma 4 E2B | 9, 14, 9 | 14, 9, 9 | ships |
  | Llama 3.1 8B | 20, 20, 19 | 19, 20, 19 | ships |
  | Qwen3 8B | 19, 20, 20 | 19, 20, 20 | ships |
  | Gemma 4 12B QAT | 6, 8, 6 | 5, 8, 8 | ships |
  | gpt-oss 20B | 19, 20, 20 | 19, 18, 20 | ships (mean 19 = lowest before) |
  | Mistral Small 24B | 20, 20, 20 | 20, 20, 20 | ships |
  | Gemma 4 26B A4B | 0, 0, 0 | 0, 0, 0 | ships, unmeasured: no tool calls under either setting |
  | Qwen3 30B A3B (Q4_K_M, IQ4_XS) | 20, 20, 20 | 20, 20, 20 | ships |
  The predictions held except Llama 3.2 3B, which lost about one case; Gemma 4 and gpt-oss did
  not drop. Gemma 4 26B makes no artifact calls at all here, a separate problem.
- **Result:** accepted for every model but Llama 3.2 3B, which keeps the general settings.

### Mistral 4 writes its tool calls as control tokens the app drops, so no tool call is read
Seen on: Mistral Small 4 119B (UD-Q4_K_M) · First logged: 2026-12-30 · Issue: #1904

The model writes a call as `[TOOL_CALLS]name[ARGS]{json}`. Both markers are control tokens, which the llama.cpp reader hides unless they are one of the tags the tag parser reads, so the call reached the chat as text (`artifact_create{...}`) and `dn eval artifacts` made no artifact.

#### 2026-12-30 · Mistral Small 4 UD-Q4_K_M · read the two markers as a `<tool_call>` call
- **Change:** `crates/dn-inference/src/mistral_calls.rs` and its use in the llama.cpp worker: for a model whose template and vocabulary have `[TOOL_CALLS]` and `[ARGS]` as control tokens, the two ids are rewritten into the `<tool_call>{"name":…,"arguments":…}</tool_call>` form the tag parser reads. Recognised by token id only.
- **Why:** the call text was correct and complete; only the markers were lost.
- **Predicted (before the run):** not written before the run; the failure was first seen in a run of `dn eval artifacts --only todo-list` (0 of 1: "made no artifact"). Expected after the change: the case makes an artifact.
- **Observed:** `dn eval artifacts … --only todo-list --repeats 1` with `--accept-model-warnings --accept-template d579fedf…`: pass, completed calls `artifact_create`. One case, one run; not a gate score.
- **Result:** open (the template is still refused without the two flags, #1904) · #1905.

#### 2026-12-30 · Mistral Small 4 UD-Q4_K_M · end the call at the brace that closes its arguments
- **Change:** `mistral_calls.rs`: in a call's arguments the rewrite follows the JSON object and writes `}</tool_call>` at the brace that closes it; what comes after is ordinary text.
- **Why:** a teacher pilot (200 cases) ended 78 runs (39%) in "The model wrote a tool call that could not be read". Token by token, the model writes the full `artifact_create` arguments, then `\n</art`, then its end-of-turn token. The converter kept that `</art` inside the arguments, so the JSON no longer parsed.
- **Predicted (before the run):** not written before the run. After the change the case `p2-0147-checklist` should never end in "could not be read" (before: 1 of 3 runs in the first repeat set).
- **Observed:** 10 runs of `p2-0147-checklist` with `--model-sampling --reasoning off`: 0 "could not be read" (before: 1 of 3 in the first set, 78 of 200 in the pilot). Task checks still fail in 9 of 10 (none of the words `paint`/`clean`/`photos` in the page; 2 runs "made no artifact"): not this problem. One case; not a gate score.
- **Result:** fixed for this cause · test from the real call (`crates/dn-inference/tests/fixtures/mistral4-artifact-create-args.txt`).

#### 2026-12-30 · Mistral Small 4 UD-Q4_K_M · a `{` after the name starts the arguments
- **Change:** `mistral_calls.rs`: when the name is made only of letters, digits and `_ . -` and a `{` follows (blanks around the name dropped), the arguments start there as if `[ARGS]` had been written.
- **Why:** with #1914 in, a re-run of the failed pilot cases still ended 8 of 27 in "could not be read". Raw calls of three of them: (1) `[TOOL_CALLS]artifact_create`, a line break, then the JSON, with no `[ARGS]` token, so the JSON was swallowed into the name; (2) a call to `file_create` (not a tool) whose JSON closes a list with `}`: invalid, correctly refused; (3) page text, then a bare `[TOOL_CALLS]` as the last token: correctly refused.
- **Predicted (before the run):** not written before the run. Only form 1 is changed; forms 2 and 3 should still be refused. Not yet measured on the real model (the GPU was in use).
- **Observed:** unit test with the real form-1 call. Real-model result: pending.
- **Result:** open · measure on the failed pilot ids.

#### 2026-12-30 · Mistral Small 4 UD-Q4_K_M · unreadable calls are a model limit, not temperature, escaping or the prompt
- **Change:** none to the model's settings. Findings only; the app change is #1935 (the model is told why a call didn't run and writes it again, up to twice).
- **Why:** after #1914 and #1916, a re-run of 78 failed pilot cases (`--model-sampling --reasoning off`, temperature 0.7 as no catalogue entry exists) still ended 46 in "could not be read" (doc 24 of 33, markdown 10 of 15, checklist 7 of 17, app 5 of 11, chart 0 of 2; 0 passes among docs). Raw output of 8 of them: 20 valid `[TOOL_CALLS]name[ARGS]{json}` calls and 1 valid `<tool_call>` call; 4 failed calls were JSON that stops early (the `]}` of a `files` list missing, a doc ending `}]`, a tag-form call ending `"}`) or has one slip in nested blocks (`{"type": "text": "…"}`). No bare `[TOOL_CALLS]`, no call to a name that isn't a tool, no bad escapes in the 22 calls. Qwen3-235B on the same 200 cases and prompt: 0 unreadable.
- **Predicted (before the run):** temperature is the cause (Mistral recommends about 0.15, the app used 0.7); at 0.15 unreadable doc calls should fall from about 70% to under 20%.
- **Observed:** the 6 doc cases that failed at 0.7, one run each at `--temperature 0.15`: 5 of 6 still ended "could not be read" and the sixth made no artifact. 3 checklist cases that failed unreadable at 0.7: none ended unreadable at 0.15, none passed.
- **Result:** hypothesis refuted. No catalogue sampling entry. Mistral Small 4 at this quantization can't reliably write the long nested `artifact_create` JSON that `doc` needs; claim no more than "its tool calls are read, but doc artifacts mostly fail" until the retry (#1935) has been measured.

### Muse Glimmer writes addressed messages the app shows as text, with its reasoning mixed into the answer
Seen on: Muse Glimmer 1.5 · First logged: 2026-12-30

The model writes `<|start|>assistant to=RECIPIENT<|message|>…<|eom|>` (more follows) or `<|eot|>` (the turn ends): `to=self` is reasoning, `commentary` and `user` are text, a tool's name is a call. Its template has no `<|channel|>`, so the app read it as tag-format text and showed the markers, with the reasoning ahead of the answer.

#### 2026-12-30 · Muse Glimmer 1.5 INT4 (Q4_K) · read the messages by marker id
- **Change:** `crates/dn-inference/src/muse_messages.rs` and its use in the llama.cpp worker: the four markers (by token id) become `<think>…</think>` around `to=self` messages and `<tool_call>` tags around a call's JSON; the tag parser reads the rest.
- **Why:** reasoning counted as reasoning, text as text, calls as calls, without a second parser (as #1905 did for Mistral 4).
- **Predicted (before the run):** a one-sentence prompt should print only the answer, with the reasoning counted as reasoning; `p2-0147-checklist` should make an artifact (the model followed the app's `<tool_call>` prompt in the one early run, before any reader: a JSON call after `to=tool_call>`, which the reader had dropped).
- **Observed:** `dn eval artifacts --cases <the case> --repeats 2 --max-tokens 6000`: run 1 pass (`artifact_guide`, `artifact_create`; reasoning 185 characters, then the text), run 2 ended in the middle of the artifact call at the 6000-token limit and nothing ran. The call is written in two shapes (JSON after `to=tool_call>` with no `<|message|>`, and `<tool_call>` tags after `to=artifact_create<|message|>`); both are read. The model never wrote its native `<atem:…>` call, as the app's tool prompt asks for the tag form. One case, 2 runs; not a gate.
- **Result:** open · tests from the real turns (`crates/dn-inference/tests/fixtures/muse-glimmer-checklist-turns.txt`).

### Local models repeat the same line or row in lists and tables
Seen on: not measured yet (the base local models in the catalogue) · First logged: 2026-12-30

The question: does a presence penalty (a flat amount off the score of every token already written in this answer, once per token) make a local model write fewer repeated lines, without costing the cases that need repeated syntax (table pipes, list markers, JSON keys, code)? The catalogue's `presence_penalty` (#1956) and `dn eval … --presence-penalty` set it per model; the window is the last 256 written tokens.

#### 2026-12-30 · base local models · presence penalty 0, 0.5 and 1.0 on the artifact, tool-call and table/list cases
- **Change:** `Sampling.presence_penalty` in the catalogue and the engine; `--presence-penalty` on `dn eval` for a model loaded in-process. No catalogue entry sets it yet.
- **Why:** maintainers asked to test whether a presence penalty helps list- and table-heavy answers of the base local models. Whether it does, and at which value, has not been measured.
- **Predicted (before the run):** on table- and list-heavy cases, 0.5 raises the score of at least one model by 5 or more points of the case pass rate over 0; 1.0 does no better than 0.5 and loses points on the code, JSON and tool-call cases, because it discourages reusing the same syntax tokens. Tool calls under the grammar should not change (the grammar leaves one choice). A value is kept for a model only where its scores rise and no suite regresses. This is a guess, not a measurement.
- **Observed (2026-12-31, first round):** two base models only, Llama 3.2 3B Instruct Q4_K_M and Qwen3 4B Q4_K_M, each at 0, 0.5 and 1.0, greedy, one round: `dn eval artifacts` on the 12-case pilot set (`apps/cli/eval/artifacts.pilot.json`), `dn eval blocks`, `dn eval tools`. The penalty reached the model (the saved pages differ between values).
  - **Qwen3 4B:** no change at any value. Artifacts 8/12 at 0, 0.5 and 1.0; blocks right 10/14, first call accepted 14/14, false positives 0/12 at all three; tool choice 39/40 at all three.
  - **Llama 3.2 3B:** artifacts 1/12 at all three values (it ends on the step limit or on a repeated call in 11 of 12 runs; the repeated-call stops rise from 3 to 4 at 1.0). Blocks: first call accepted 12/14 at 0, 10/14 at 0.5, 7/14 at 1.0, and refused calls 9, 17, 20; right 10/14 at all three, and at all three it used a block in all 12 of the 12 cases where plain text was better (false positives 12/12). Tool choice 35/40 at all three.
  - **Against the prediction:** no model rose by 5 points or more on any table- or list-heavy case at 0.5, so the first part is not confirmed. The loss at 1.0 appeared only on Llama's block calls, not on code or tool calls. The grammar left tool choice unchanged, as predicted. One round of greedy runs on two small models is not enough to rule a penalty out: larger models (Qwen3 8B, Llama 3.1 8B) and repeated runs with the app's own sampling (`--model-sampling`) were not run.
- **Result:** no model gets a presence penalty in the catalogue from this round; open for the 8B models and sampled runs · #1956.

### Which open-weight model to start a screen's translation draft from
Seen on: Qwen3-30B-A3B-Instruct-2507 (Q4_K_M), Mistral Small 3.2 24B Instruct 2506 (Q4_K_M) · First logged: 2026-12-31

`apps/desktop/scripts/i18n-draft.mjs` asks a model on this computer for one message at a time and accepts an answer only if its message has the English's placeables, selects and plural forms. The question is which model to start from, per language, before a person corrects the draft. Both are Apache-2.0 on their model cards. This is not a per-model setting of the app: no catalogue entry changes.

#### 2026-12-31 · Qwen3-30B-A3B-Instruct-2507 and Mistral Small 3.2 24B Q4_K_M · draft the first-run tour in seven languages, each checked by the other
- **Change:** none in the repository. A measurement script outside it drafts the tour's `en.ftl` into de, fr, es, it, ar, fa and ja with `i18n-draft.mjs` (temperature 0, up to three tries), counts the requests, translates each accepted message back to English with the other model, and compares word overlap with the English.
- **Why:** to choose the model a draft starts from, and to see how large the back-translation drift is before the checker step is built into the tool.
- **Predicted (before the run):** Qwen3 gets at least 90 % of the messages through on the first try in de, fr, es and it, and at least 75 % in ar, fa and ja; Mistral Small gets at least 90 % in fr, de, es and it and at most 75 % in ar, fa and ja. Both use 1.3 requests or fewer per message in the European languages. The glossary terms of each guide appear in at least 85 % of the messages that contain the English term, for both. Qwen3 drafts a language in at most half the time Mistral takes (3 B active parameters against 24 B). Back-translation keeps 60 % or more of the English words in most European messages, less in ar, fa and ja.
- **Observed:** all 57 messages × 7 languages were drafted by each model, on one Apple M3 Ultra, one model loaded at a time, with the cross-checks run afterwards (each model translated the other's drafts back).
  - Accepted on the first try (of 399): Qwen3 398 (one Italian message needed a second request); Mistral Small 390. After up to three tries Qwen3 had all 399, Mistral 396: one Arabic message (a syntax error) and two Persian ones (an invisible U+200D in a path, and a `PLURAL` function written into a text) were never accepted. Requests per message: Qwen3 1.00 to 1.02 in every language; Mistral 1.00 to 1.04, and 1.12 in Persian.
  - Time to draft all seven languages: Qwen3 205 s (25 to 29 s a language, 42 s in Persian), Mistral 577 s (66 to 76 s, 161 s in Persian with its retries), about 2.8 times as long. Persian took the most tokens for both.
  - Back-translation (share of the English's words kept, mean; Qwen3's drafts as checked by Mistral / Mistral's as checked by Qwen3): de 0.71 / 0.79, fr 0.71 / 0.70, es 0.80 / 0.86, it 0.71 / 0.80, ar 0.56 / 0.67, fa 0.55 / 0.63, ja 0.64 / 0.68. The checker differs for each drafter, so these numbers do not rank the two drafters; they show that drift is largest in Arabic, Persian and Japanese.
  - Glossary terms present in the draft (42 occurrences per language): 38 to 42 in de, fr, es, it, fa and ja for both; Arabic 35 (Qwen3) and 34 (Mistral), the lowest, which is 83 % and 81 %. A term is counted by its listed form, so an inflected Arabic form is missed.
  - A defect in the tool, found by this run: when an answer is rejected, `i18n-draft.mjs` asks again with two user turns in a row and without the model's rejected answer between them. Mistral's chat template refuses that (HTTP 500), which stopped the Mistral run at its first retry (Spanish). For this measurement the script outside the repository put the model's own answer between the two turns, so only Mistral's retries and not Qwen3's one retry used that form. The tool itself was not changed.
  - Not measured: whether a person would accept the drafts. Nobody read them; the word-overlap numbers come from a model's own back-translation.
- **Result:** the prediction held for first-try acceptance, requests per message, speed and glossary (but not for Arabic, at 81 to 83 %). It missed on Mistral in ar, fa and ja, which it expected at 75 % or less and which reached 98 %, 91 % and 100 % on the first try. Qwen3 was cleaner and faster in these seven languages. This gives no ranking of the quality of the drafts. Open: the tool's retry should include the rejected answer · #2015.
