# AutoFA pilot on small-model artifact failures (#1048)

Measured 2026-12-17/18 on an Apple M3 Ultra (256 GB). Synthetic prompts only; no chats, no app data.
Question: is NVIDIA AutoFA (research preview, Apache-2.0 code) worth adopting to find and explain chat failures?
AutoFA was pinned at commit `6d3cf5c5ee00a071a6411c1759fb3b7a034f38e0`, installed outside every repo with its
own home folder, with nothing published and no library upload.

## What was run

- **Runner:** `dn eval artifacts --cases apps/cli/eval/artifacts.pilot.json --repeats 20 --temperature 0.7 --trajectories DIR`.
  It drives the real agent loop with the real `dn-artifacts` tools and guides. Ten tasks, each with an objective
  grader: artifact created or edited, content checks, run ended without the harness stop.
- **Code baseline:** `dn-artifacts` as on `main` at `74ee8f128` (the #1057 error messages in, tool schemas still
  requiring only `type` and `title`). The local tool-call grammar was also the old one, which wrote `arguments` before the tool `name` (a fix is
  in review as #1086; its author measured the 3B going from 0/10 to 9/10 on artifact creation). So the 3B's 1/100 and
  its guide-name failures here describe the old grammar, not the app after that fix. Results before and after the planned schema fix (each form requires its
  payload) must not be mixed: rerun the same cases after it lands and report it as its own section.
- **Models** (catalogue models, sha256 checked against `crates/dn-models/catalog.json`; not downloaded, because
  the network gave about 30–100 KB/s): Llama 3.2 3B, Llama 3.1 8B, Qwen3 8B, all Q4_K_M, thinking off.
- **Runs: 500 of the 900 asked.** 20 per task for the two 8B models, 10 per task for the 3B (one run takes about
  40 s and the 3B ran slowest; it was stopped at a round boundary).

| model | runs | passed |
|---|---|---|
| Qwen3-8B | 200 | 157 |
| Llama-3.1-8B | 200 | 76 |
| Llama-3.2-3B | 100 | 1 |

Per task and per stop reason: [summary.md](summary.md). Every run with its pass, stop and mechanisms: [runs.csv](runs.csv).

## Known mechanisms (labelled by hand-written checks, `tools/summarize.py`)

Counts are runs showing each mechanism. Missing fields: 54 / 49 / 5 (Qwen3-8B / Llama-3.1-8B / 3B). Extra or
conflicting fields: 39 / 106 / 17. Retry loop until the harness stop: 20 / 81 / 95. Guide name that is a tool
name or unknown: 0 / 18 / about 80 (the 3B). Tool name as the title: 0 / 0 / 1. `rewrite` (models pass `path`
to a one-file artifact) and `needs-the-guide` (models skip `artifact-doc`) fail for every model.

**Grader limits.** Several content checks are loose: `tip-calculator`, `pomodoro-timer`, `todo-list` and `rewrite` accept
words that also appear in the ask or any minimal page, so the pass counts are upper bounds on content quality. The checks
for `rewrite` and `needs-the-guide` were read against failing traces (models pass `path`; models skip `artifact-doc`), so
their 0/20 is genuine. Two known harness gaps: seeded history appears in each trajectory as ordinary agent and tool steps,
and the stop note's exact text is not exposed, so the exporter writes its own "The run was stopped" line.

## What AutoFA did

**Taxonomy classification, local judge, near-zero cost.** Judge: Gemma 4 26B-A4B through llama.cpp on
127.0.0.1, no API keys, second pass off. Classified 105 of 133 sampled failed runs (the rest errored in the
judge). Against the hand labels ([classification.md](classification.md)):

- Retry loops and extra-field runs mostly get "Tool Recovery Failure" (48 of 57 extra-field runs; 45 of 67 retry loops).
- Unknown or tool-named guides get "Tool Hallucination" (14–15 of about 20 for the 3B), which matches.
- Missing fields get "Tool Recovery Failure" (8), "Malformed Arguments" (6) or "no supported failure" (9).
  The label does not say which field was missing.
- It names the failure class well and the exact mechanism poorly. Nothing it labelled was new to us.

**Discovery (Claude Sonnet 5.5, subscription sign-in), capped at one round as agreed up front.** Round 0
did not finish; it was stopped cleanly at 02:00 after 3 h 36 min wall time. Its own accounting at the stop:
2,305 calls, about 250 M tokens (223 M cache reads, 2.1 M output), **estimated $148** at API-equivalent
rates (a subscription estimate, not an invoice; 1,023 calls had no cost data, so the real figure is
higher). Local-judge classification of the same runs cost no money.

It saved five candidate detectors ([detectors.json](detectors.json)); none reached its "good" bar:

| detector | kind | precision / recall (AutoFA's own scoring) |
|---|---|---|
| run stopped by the harness after tool errors (3+ errors, no accepted write) | python | 1.0 / 0.53 |
| no artifact delivered because tool calls are rejected | regex | 1.0 / 0.53 |
| harness stop with unfinished artifact | LLM | 1.0 / 0.55 |
| last artifact omits an explicit request requirement | LLM | 0.76 / 0.34 |
| runaway repetition hits the length limit before any artifact | python | 1.0 / 0.01 |

All five describe mechanisms we already had: the first three are the harness `ToolErrors`/`RepeatedCall` stop
that the grader already reads, and the last two are the existing content check and the existing length stop. The
fourth is the only one that looks at content; I did not hand-check its 0.76.

## Compatibility problems met

- `classify` accepts only declared readers; our generic JSONL was rejected. A NeMo Gym style folder (`tools/to_gym.py`) works.
- The judge preflight sends an image probe and treats only HTTP 400/415/422 as "unsupported"; llama.cpp answers 500, so
  AutoFA aborts. `tools/proxy.py` maps that one answer to 400.
- Discovery needs Claude Code signed in; `autofa new` also needs a terminal, so I used `autofa run --config`.

## Recommendation: adopt for one thing only, and not discovery

- **Use:** taxonomy classification with a local judge, as an occasional triage of failed runs. It is cheap
  (about 40–60 s a run on this machine, no money), runs locally, and puts failures into stable classes.
- **Don't adopt:** discovery. It cost about $148 estimated and 3.6 hours for one unfinished round, and found
  nothing we didn't already know; our own grader and five lines of checks give the same mechanisms for free.
- **Our own regression check:** none added. The detector that held up (3+ tool errors, no accepted write) is
  already the grader's clean-stop check (`StopReason::ToolErrors`) in `grade_task`.
- **Caveat:** one pilot, one task family, three small models, 500 runs; AutoFA is a research preview.

## Plugging in another setup (for later setup comparisons)

- **Tasks:** a cases JSON (`dn.eval-artifacts.v1`) with `ask`, optional `seed` and a `task` block (`contains`,
  `any_of`, `absent`, `used_tool`, `guide`). New check kinds are one more branch in `grade_task`
  (`apps/cli/src/eval/artifacts.rs`).
- **Setups A/B/C:** a setup is a different tool/skill set or system prompt passed to the same loop; select cases with `--only`, models with `--model`.
- **Recorded per run now:** tool, arguments, error, outcome, stop reason, pass. **Not yet:** which skill or
  guide was picked as its own field, tokens and time per run, and a planted-instruction fixture with a
  risky-tool check. Each is one more field in `Trace`/`trajectory` and one more `task` check.
- Record the `dn-artifacts` commit with each run (here: `74ee8f128`).
