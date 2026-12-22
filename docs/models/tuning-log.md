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
