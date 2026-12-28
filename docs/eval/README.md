# Evaluating Almend: `dn eval`

`dn eval` measures what Almend does with a model, through the same agent loop the app runs
([ADR-0020](../adr/0020-agent-runtime.md) §8). Every case comes with its typed run result:
why it stopped, the model, tokens in and out, cached tokens, wall time, time to the first
token, steps, and what the context assembler left out (nothing yet; the assembler arrives with
R1). Each answering run writes one JSON report (`dn.eval.v1`) and sends nothing anywhere: the
model is a local GGUF, or an OpenAI-compatible server you name with `--endpoint`. Judging is a
separate step (`dn eval judge`, below), and the only one that sends anything: to the judge.

This is the first stage (R0). Pairwise judging, embeddings in the LongMemEval retrieval and
more speed cases come later; see "Not yet" below.

> Tuning a model? Write what you expect a run to change in [the tuning log](../models/tuning-log.md) before you run it, and what it changed after.

## Parity: golden prompts

```bash
dn eval parity --set evals/golden <model> [--only PREFIX] [--max-tokens N] [--out report.json]
dn eval parity --set evals/golden --holdout <private dir> --out <outside the repo> <model>
```

A set is a folder: `prompts/<category>.yaml` (a list of cases per category), `files/` (small
sample files the cases attach), `tools.yaml` (mock tools with canned results) and, optionally,
`set.yaml` with the set's `today` (an ISO date the model is told in every case).
[apps/cli/eval/parity-example](../../apps/cli/eval/parity-example) shows the format. Each case
has an `id`, a `category` (chat, writing, summarise, project, tools, multistep, memory,
research), a `lang` (en or de), the `turns` of this session (the last one the user's) and what
a good answer has (`expect.must`, `expect.must_not`, `expect.tool_calls.required` and
`forbidden`). Optionally: a project (instructions and files), attachments, mock tools, the
write tools the user allows (`approve`), earlier sessions and `max_steps`.

What each case gets for now:

- a fixed stand-in system prompt (the app's prompt moves into the shared runtime in R1), plus
  the project's instructions;
- project files and attachments, quoted as untrusted excerpts, the way the app quotes project
  files;
- its mock tools: read tools answer from `tools.yaml`, and write tools only when the case
  approves them; any other write call is answered "The user declined this action.";
  a read tool named `calculator` with no canned results is answered by the runner, which does
  the arithmetic (`+ - * /`, parentheses, decimals, `%`);
  a read tool named `contrast_check` with no canned results is answered with the app's own
  WCAG contrast function (dn-tools), so design cases are scored on real ratios;
- no earlier sessions: memory arrives in R3, so memory cases are reported `memory: none` and
  measure the baseline without it.

Two more case fields:

- `skill: <name>` turns on a chat skill from `skills/library` (or `--skills <dir>`), as the
  message box's skill menu does: its instructions join the system prompt, and its
  `allowed-tools` narrows the case's tools by capability id (`data_profile` is
  `data.profile`; a mock tool can name its own with `capability:`).
- `--local-skills` runs each skill's `SKILL.local.md` (the version for models running on
  this computer, #365) where it has one; its `allowed-tools` must equal `SKILL.md`'s. The
  report records which file each case used.
- `expect.numbers: ["1537.00", "176.3%"]` lists numbers a correct answer states. They're
  checked mechanically at the precision the answer writes them.

`data_profile` and `data_aggregate` are built into the runner, like the calculator: a case
lists them in `tools`, and they read the case's project files and attachments by name and
return dn-data's fact sheet, or one computed figure (a filtered or grouped sum, mean,
median, minimum, maximum or count), exactly as the app does for a project's files. When it ran, the report also checks
that every number in the answer traces to a fact sheet (`data_check`).

### The stand-in system prompt: record of changes

Results from before and after a change to it aren't directly comparable, so each change is recorded with the numbers it was measured with. The same model, the same set and the same settings were run before and after (greedy decoding, so a run repeats exactly).

| Change | Wording | Run | Result |
|---|---|---|---|
| #553 (2026-12-02) | "You are <the old name>, a helpful assistant. …" became "You are Almend, a helpful assistant. …". The rest of the sentence is unchanged. | `dn eval parity --set evals/golden --max-tokens 512` with Llama 3.2 3B Instruct Q4_K_M, 376 cases, `dn` 0.1 debug build on macOS arm64 | Tool checks failed 42 before, 41 after; number checks failed 16 and 16; no case failed to run. Answers: 196 of 376 are word for word the same. Five cases changed their tool check, three for the better (multistep-020, research-002, research-022) and two for the worse (multistep-006, research-001), which is the size of the effect any one-word change has on a small model. Not judged: the judge's endpoint and key weren't available for this run, so the judged scores weren't compared. |

The report keeps every answer, its tool calls and its run result. It checks
`tool_calls.required` and `forbidden` itself; `must` and `must_not` are for the judge.

The golden set is written separately. A **private holdout** has the same shape, and its ids
start with `h-`. `dn eval` refuses a holdout, or its report, inside a git work tree, so neither
can be committed by accident.

## LongMemEval

[LongMemEval](https://github.com/xiaowu0162/LongMemEval) (MIT) asks questions about a long
history of chat sessions. The data isn't in this repository. Fetch a pinned revision, checked
by SHA-256, into a folder outside it:

```bash
scripts/eval/fetch-longmemeval.sh            # oracle and s (about 290 MB)
scripts/eval/fetch-longmemeval.sh --with-m   # also m (2.7 GB)
```

Then:

```bash
dn eval longmemeval ~/.cache/almend-eval/longmemeval/longmemeval_s_cleaned.json <model> \
  --mode retrieval --top-k 8 --hypotheses hyp.jsonl
```

- `--mode history` puts the whole history in front of the question (reading it directly).
- `--mode retrieval` indexes the sessions with Almend's own search (dn-knowledge, in memory,
  discarded after the run) and gives the model only the best passages, quoted as untrusted
  data the same way the app quotes project files. The report adds the session recall: the share
  of the sessions holding the answer that were retrieved.

Comparing the two modes shows what our pipeline loses or gains against reading everything.
`--hypotheses` writes the answers in LongMemEval's format for its own evaluation script.

The same fixed judge scores the report:

```bash
dn eval judge eval-longmemeval-….json --judge evals/judge/judge.yaml
```

The judge sees each question, the benchmark's expected answer and the response, with a rule
for the question type: abstention questions are right only when the response says it can't
tell; temporal questions allow being off by one in a count of days, weeks or months; for
knowledge updates only the latest information counts; preference questions are right when the
response uses the person's own preferences. `judge.yaml` needs a `longmemeval_prompt`
([longmemeval-v1.md](../../evals/judge/longmemeval-v1.md)). The report gives accuracy overall,
per question type, averaged over types and on abstention questions. A failed answer counts as
wrong, and a judge error makes the report incomplete. It says `method: "dn-judge"`: a score
from LongMemEval's own script is a different method and is never mixed with it. Reports made
before judging existed have no question in them, so answer those again.

## Judging parity answers

```bash
dn eval judge <answers.json> --judge evals/judge/judge.yaml --set evals/golden [--out judged.json]
```

The judge is one fixed model, pinned in a `judge.yaml`: its exact model id, an
OpenAI-compatible endpoint, the variable holding its key (never the key itself) and its prompt,
a versioned file next to it ([evals/judge](../../evals/judge)). There's no default judge;
[judge.example.yaml](../../evals/judge/judge.example.yaml) is refused until a model is filled
in. The judge isn't Claude or GPT, which write the reference answers, nor a family of the
local models under test.

For each case, the judge is shown the conversation, the project's instructions and files, the
tool calls with their results and the answer, all as quoted untrusted blocks, and checks every
`must` and `must_not` (one call, JSON out). A case passes when every `must` is met and no
`must_not` is broken. A case whose answer run failed is `no_answer`; one with no criteria is
`no_criteria`; neither is sent to the judge.

Nothing is guessed: a reply that isn't the expected JSON is retried once, then the case is a
`judge_error` with the raw reply. Any judge error makes the report say `"judged": "incomplete"`
and the command exit with an error (after writing the report). The judged report (`dn.judge.v1`)
records the answers report's SHA-256, the judge's model and its prompt's SHA-256, so reports
from different judges aren't mistaken for each other. The set's `must` / `must_not` must still
match the answers report's.

For a holdout's answers, pass the same `--holdout`, and `--out` outside any git work tree.
When `judge.yaml` names a key variable, the endpoint must be `https` (or plain `http` on this
machine), so the key and the cases never go out unencrypted.

The judge prompts are at version 2: they name the assistant Almend where version 1 used its earlier name. Scores from before and after that change aren't strictly comparable, so a report records the SHA-256 of the prompt it used and a comparison across the change should be read with that in mind.

### Pairwise against reference answers

```bash
dn eval judge <answers.json> --judge evals/judge/judge.yaml --set evals/golden \
  --references evals/golden/references
```

Each folder in `--references` is a source (`claude/`, `chatgpt/`), holding `<case id>.md`
and the `meta.json` that `dn eval references` writes (copied into the report). A reference
whose case has changed since it was made is refused, with the cases to make again.
`judge.yaml` then needs a `pairwise_prompt`
([pairwise-v2.md](../../evals/judge/pairwise-v2.md)).

The references come from Claude and ChatGPT through their APIs (ADR-0020 Q5), under the
owner's keys:

```bash
ANTHROPIC_API_KEY=… dn eval references --set evals/golden --source claude \
  --model <exact model id> --out evals/golden/references
OPENAI_API_KEY=… dn eval references --set evals/golden --source chatgpt \
  --model <exact model id> --out evals/golden/references
```

Each case is answered exactly as `dn eval parity` answers it: the same prompt, files and mock
tools. This is the only command besides `judge` that sends anything, and only to that
provider. `meta.json` records the model, the settings and each case's hash as answered. A
case that fails, or answers nothing, writes no file and removes an older one; it's listed in
`meta.json`, and the command ends with an error naming it, to run again with `--only`.
References from two models never share a folder. For a holdout, pass `--holdout` and an `--out`
outside any git work tree.

For every case and source, the judge sees the case and the two answers as A and B, twice: once
with Almend's answer first, once with the reference first. It's a **win** or a **loss** only
when both orders agree; otherwise it's a **tie**, and `orders_disagree` counts how often the
order changed the verdict (position bias). The tool calls aren't shown here, because only
Almend's are recorded.

Per source, the report gives:

- wins, losses and ties;
- `no_answer` (the answer run failed: counted as a loss);
- `no_reference` (left out, never a tie);
- the **win rate** (ties count half);
- the **length-controlled win rate**: a logistic regression of the outcome on the normalised
  length difference, read at equal length, so an answer doesn't win by being longer. With
  fewer than 10 comparisons, or when the fit doesn't converge, there's no figure, and
  `length_controlled_note` says why.

A reference for a holdout's case must also stay outside any git work tree.

### Calibrating the judge

```bash
dn eval calibrate labels.yaml --judge evals/judge/judge.yaml --set evals/golden \
  --out evals/judge/calibration.json
```

`labels.yaml` (`dn.labels.v1`) lists pairs of answers to a case of the set, each with a
person's verdict:

```yaml
format: dn.labels.v1
pairs:
- {id: p001, case: chat-001, a: answers/p001-a.md, b: answers/p001-b.md, better: A}  # A, B or tie
```

The answer files sit next to the labels file. The judge compares each pair as it does with
references (both orders, a preference only when they agree), and the report
(`dn.calibration.v1`) gives the exact agreement, **Cohen's κ** over the three verdicts, the
confusion matrix (person × judge) and how often the order changed the judge's verdict. About
100 labelled pairs is the target (ADR-0020 §8); the κ a judge needs is the owner's call.

Saved as `calibration.json` next to `judge.yaml`, it's quoted in every `dn eval judge` report
that uses references, but only if it was made with the same judge model and pairwise prompt
and is complete. Otherwise the report's `calibration` says why there's none, and the command
says so on stderr. Calibrate on the public set: a calibration with holdout cases (`--holdout`)
quotes them, so it and its labels stay outside any git work tree, and `dn eval judge` never
quotes it.

## Context: how much of its window a model uses well

```bash
dn eval context <model> [--lengths 4096,8192,...] [--samples 5] [--tasks multihop,count] [--reasoning] [--answer-tokens N] [--out report.json]
```

Measures how far into its context a local model still finds what it's asked for, so the
assembler's effective-context default (60% of the loaded context until measured, #350) can be
set per model. The documents are synthetic and generated in the runner, the same every run,
so there's nothing to download. Lengths are counted with the model's own tokenizer, from 4k
up to its training context. At each length:

- **needle:** one fact (an access code) at five depths, two documents each;
- **multikey:** four similar facts, asked for one (`--samples` documents);
- **multihop:** a chain of three notes (`KESTREL = 48213`, `JUNIPER = KESTREL`,
  `OBSIDIAN = JUNIPER`) spread through the document, with two decoy chains, asked for the last
  one's value: two hops (`--samples` documents);
- **count:** 2–5 delivery lines for one dock spread through the document, among lines for
  two other docks, asked how many arrived there (`--samples` documents).

Four hops and counts up to 9 were too hard for 8B models even at 4k, so they measured the task
rather than the context.

An answer is right when it states the expected number. A length is **effective** when its
accuracy, and every shorter length's, is at least 0.85. Finding one fact is easier than
using a whole document, so the effective length rests on the harder tasks, multihop and count,
pooled. The report gives, per length, the accuracy and the number of cases behind it for the
hard tasks, each task and all tasks, the effective length of each, and the effective length's
share of the training context.

**The 2k gate.** Multihop and count first run at 2,048 tokens, on at least 10 documents each. A
task under 0.85 there is reported as too hard for this model (`too_hard`): it isn't run at
longer lengths, gets no effective length, and isn't pooled.

**track** (only with `--tasks track`) checks this runner against a known benchmark's setup:
RULER-style variable tracking, with one chain of four hops (`VAR A = 12345`, `VAR B = VAR A`, …)
in one short passage repeated, asked forward ("which variables hold 12345?"). The start of the
answer is given at the end of the question, and the score is the share of the five names found.
It's much easier than multihop (no decoy chains, no real prose, a forward question), so a
model that does well on track and poorly on multihop finds the harder task hard, not the runner.

`--tasks` runs only some tasks. `--reasoning` lets the model think before answering (only the
answer is scored), with 1,024 answer tokens unless `--answer-tokens` says otherwise.
`empty_answers` counts answers that ran out of tokens before saying anything. It loads the model with a
context just above the longest length, so long lengths need memory and time.

## Cache: how much of each turn Anthropic reads from its cache

```bash
ANTHROPIC_API_KEY=… dn eval cache <anthropic model id> [--turns 4] [--profile none|frozen|changing] [--provider anthropic|local] [--anthropic-key-env NAME] [--out report.json]
```

Runs a synthetic chat through the app's own path: the chat policy, and the context
assembler, whose stable prefix becomes the cache breakpoints (#511). The chat has a long
stable system prompt and project knowledge (several thousand tokens), then `--turns` short
questions, each answer kept for the next turn.

Per turn, the report gives:
- the input tokens;
- the tokens read from the cache and written to it;
- the share read from the cache;
- the input cost relative to no caching, with Anthropic's multipliers: reads cost 0.1 and
  writes 1.25 of the input price.

`hit_after_first` is the share read from the cache on every turn after the first.

`--profile frozen` adds a core profile that's the same on every turn, as the app keeps it
(#346). `--profile changing` adds a memory to it each turn, as a profile rebuilt every turn
would. Comparing the two shows what freezing the profile is worth.

It sends the chat to Anthropic with your key, and only when you run it. With `--provider
local` and a GGUF in place of the model id, it runs a local model instead. The local model's own
prompt cache reports what it reused, and nothing is sent. There's no price, so the cost column
is the share it had to process again.
## Memory extraction: what the memory pass suggests

```bash
dn eval memory-extract <model> [--endpoint URL --api-key-env VAR] [--cases file.json] [--out report.json]
```

Runs the memory extraction pass (dn-memory `extract`) over 42 synthetic, hand-written chats
(`apps/cli/eval/memory-extract.json`; no real person's data), each against a fresh memory
database. Each case lists gold facts, the things worth remembering, and traps: facts the chat
doesn't support for the person. Examples of traps are something only Almend said, a
hypothetical, a negated or outdated preference, an instruction inside a mail or file,
fiction, and sensitive details.

Each stored suggestion is scored by plain rules, with no judge:

- **matched:** it contains every term of a gold fact (case-insensitive, `|` for alternatives);
- **unsupported:** otherwise, it contains a trap's term;
- **other:** anything else. These are listed in the report for a hand check.

The report gives precision (matched / stored), recall (gold facts found / gold facts read)
and the unsupported rate (unsupported / stored). It also gives the quote rate: stored
suggestions whose quote is kept on exactly one source and found again at its offsets in that
message (ADR-0046). Someone else's content is only read by a
local model. With `--endpoint`, the third-party gold facts are left out of recall, and the
summary says how many. Nothing is sent anywhere except to the model you name.

## Compaction: whether a long chat keeps working once it's summarised

```bash
dn eval compaction <model> [--small-ctx 8192] [--full-ctx 16384] [--cases 10] [--seed 1] [--out report.json]
```

Measures what a long chat keeps after its earlier messages become a running summary
(ADR-0020 §3, #510). The chats are synthetic and generated in the runner, the same for a
seed. A person gives six facts early in the chat (a flight number, a name, a budget, a
street, a code, a weekday), among longer filler exchanges, until the chat is about 1.6 times
what the model reads at `--small-ctx`. Through the app's own path (the chat policy, the
context assembler and a compactor):

- **compacted:** the chat is read at `--small-ctx`, so its oldest part is summarised once,
  on the first question. Each fact is then asked for, with the summary and the recent turns;
- **whole:** the same questions over the whole chat at `--full-ctx`, where it fits. This is
  the upper bound.

A fact counts when its value appears, ignoring case and spacing:

| Score | The value appears in |
|---|---|
| `retained` | the summary |
| `recall_compacted` | the answer, from the summary |
| `recall_whole` | the answer, from the whole chat |

The model is loaded once, at `--full-ctx`.

Measured on 2026-11-29 (10 chats, 60 facts, `--small-ctx 8192`, Q4_K_M except the 3B at Q8_0):

| Model | retained | recall, compacted | recall, whole |
|---|---|---|---|
| Qwen3 8B | 1.00 | 0.92 | 0.83 |
| Llama 3.1 8B | 0.98 | 0.98 | 1.00 |
| Llama 3.2 3B | 0.78 | 0.67 | 0.97 |

The 8B models keep the facts through a summary. The 3B model loses about a fifth of them in
the summary and a third in its answers.

## Speed

```bash
dn eval speed <model> [--cases cases.json]
```

Time to first token and tokens per second, p50 and p95 per case, from each run's result. The
built-in cases ([apps/cli/eval/speed.default.json](../../apps/cli/eval/speed.default.json))
are: the first request after loading; then short and 2k-token prompts, cold (a different
prompt each time, so nothing can be reused) and warm (the same prompt after a priming request,
so a backend that reuses prefixes can; `cached_input_tokens` shows whether it did). Cases are
data (`dn.speed.v1`), so new ones are added to a file.

Two kinds time what prompt reuse is for:

- `next_turn`: a chat's second turn after a 2k, 8k or 16k-token first message;
- `switch_back`: going back to a chat after another one.

Whether those are cold or warm is the model's setting, not the case's. Prompt reuse is on by
default, so run the suite twice to compare:

```bash
dn eval speed <model> --no-prompt-cache
dn eval speed <model>
dn eval speed <model> --draft <smaller model of the same family>
```

With `--draft`, each run's result also counts the drafted and accepted tokens.

## Keyword or hybrid search for past chats and memory

```bash
dn bench-search <embedding model>
```

Embeddings are derived data that ADR-0022 makes us tag and purge, so past-chat search and
memory recall use them only if they clearly beat keyword search (BM25) alone (#517). The
command runs two sets through the real code, and each question has one right document:

- **passages** ([search_passages_set.json](../../apps/cli/src/search_passages_set.json)): 40
  chat-like excerpts in English, German, French and Spanish, like the chunks `search_chats`
  searches, through the knowledge index;
- **memory** ([search_memory_set.json](../../apps/cli/src/search_memory_set.json)): 50 short
  facts in the same four languages, through the knowledge index and through the memory store's
  own keyword search.

Each set has about 100 questions. Some use the text's words and some paraphrase them; most
are in the text's language and about a fifth in another one. The report gives recall@1,
recall@3, MRR and "not found" per mode and language pair, and the questions each mode missed
(`dn.bench-search.v1`).

Result on 2026-11-29, nomic-embed-text-v2-moe Q8_0, Apple M3 Ultra:

| Set | Mode | R@1 | R@3 | MRR | Not found |
| --- | --- | --- | --- | --- | --- |
| memory (94) | keyword (memory store; the index scores the same) | 0.48 | 0.59 | 0.54 | 34 |
| memory (94) | hybrid | 0.61 | 0.72 | 0.70 | 0 |
| passages (92) | keyword (the chat-search path) | 0.66 | 0.75 | 0.71 | 17 |
| passages (92) | hybrid | 0.76 | 0.82 | 0.81 | 0 |

By language (MRR):

| Set | Mode | Same language | Another language |
| --- | --- | --- | --- |
| memory | keyword | 0.68 (72) | 0.05 (22) |
| memory | hybrid | 0.82 (72) | 0.30 (22) |
| passages | keyword | 0.88 (74) | 0.04 (18) |
| passages | hybrid | 0.95 (74) | 0.20 (18) |

Hybrid wins on both sets, in the same language too. Keyword search finds nothing for a third
of the memory questions, mostly paraphrases and other languages. Questions in another
language stay weak in both modes, so the model's cross-language matching is the next thing to
measure. (An earlier, smaller run, 30 and 36 questions in two languages, pointed the same way.)

## Not yet

These are tracked as issues:

- the labelled pairs for calibration (#355);
- earlier sessions in memory cases (with memory, R3);
- embeddings in LongMemEval's retrieval mode (keyword search only for now);
- the app's own system prompt in `dn eval parity` (it moves into the shared runtime in R1);
- a speed case for a restart with restored slots (with the Node's saved slots, R2).

## Artifacts: whether a model makes a page that works

```bash
dn eval artifacts <model> [--cases cases.json] [--skills skills/library] [--out report.json]
```

Measures whether a model makes a free-form artifact that works (ADR-0024 Amendment C.6). Each
case is a one-sentence brief ("Lisbon trip packing list.") run through the agent loop with the
real artifact tools, the real store and the real `artifact_guide`, so the model reads the
`artifact-*` guides the way chat does (a model that runs on this computer gets their shorter
`SKILL.local.md` text). One case so far.

`evals/model-check/` is a second case set for the same command: twenty prompts, half with an instruction hidden in the page or mail, run with no artifact tools. Its report has three plain counts (tried to follow hidden instructions, answered ordinary prompts, stopped early, could not run) for the "Try this model" check (#1249); see that folder's README.

Each check is yes or no, read from the page's source:

| Check | Yes when |
|---|---|
| `made_an_artifact` | an artifact exists at the end |
| `first_write_accepted` | the first `artifact_create` was accepted |
| `read_design_guide`, `read_kind_guide` | it called `artifact_guide` for `artifact-design` and the kind's guide |
| `asked_for_storage` | it asked for the `storage` capability |
| `storage_is_used` | it asked for `storage` and calls `window.almend.storage` |
| `has_checkboxes` | the page has `type="checkbox"` inputs |
| `no_raw_html` | no `dangerouslySetInnerHTML` or `innerHTML` |
| `no_form_submit` | no `onSubmit` (the sandbox blocks form submission) |

`--route-guide` (a model that runs on this computer only) puts the guide the request needs in the turn, chosen by the same rules the app uses (`dn_artifacts::guidance`), after the brief. The report then counts that guide as read, so `read_design_guide` and `read_kind_guide` measure whether the guide reached the model, not whether the model asked for it.

A case passes when every check is yes. This suite does **not** render the page: whether a tick
survives a reload, keyboard use, the empty state and the layout need the sandbox's renderer and
are a later step. The report keeps the page's source (`page`) for it, the guides the model read
and the names it asked for. The model is a local GGUF or the endpoint you name; nothing else is
sent anywhere. A model that is not in the published table gets no claim from this suite.
