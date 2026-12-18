# Artifact tool calls with a small local model

Twenty prompts through `dn eval artifacts` with the real artifact tools and store: 8 ask for an
artifact of each kind, 6 ask for one and then a full rewrite, 6 ask for one and then a small
edit. `artifact_guide` is hidden (`hide_guide`) so the write tools are measured on their own.
Llama 3.2 3B Instruct Q4_K_M, Apple M3 Ultra, one run per prompt, the app's sampling. One run of
20 prompts is a small sample: differences of a few calls between rows are within what a rerun can
change.

```
dn eval artifacts <model.gguf> --cases evals/artifact-tools/cases.json --out report.json
```

| | Made an artifact | `artifact_create` accepted | `artifact_rewrite` accepted | `artifact_update` accepted | All calls accepted |
|---|---|---|---|---|---|
| main | 3 / 20 | 3 / 4 | 0 / 37 | 0 / 19 | 3 / 60 (5 %) |
| schema forms only, no name-first | 1 / 20 | 2 / 2 | 0 / 0 | 0 / 50 | 2 / 52 (4 %) |
| name-first only (the grammar PR) | 18 / 20 | 36 / 36 | 9 / 36 | 4 / 29 | 49 / 101 (49 %) |
| name-first + schema forms (this PR) | 18 / 20 | 43 / 43 | 16 / 48 | 2 / 25 | 61 / 116 (53 %) |

What the numbers say:

- The schema forms alone did not help. The tool-call grammar wrote `arguments` before `name`
  (llama.cpp writes keys alphabetically), so the first argument key the model picked chose the
  tool for it, and with `id` first it chose `artifact_update` every time. Writing the name first
  (the grammar PR) is what moved the result.
- On top of name-first the schema forms change the mix of refusals: no empty `old_str` (11 before,
  0 after) and no call with an id of the wrong shape or with both `content` and `doc`; rewrite
  accepted 9/36 → 16/48 and all calls 49 % → 53 %, but update accepted went 4/29 → 2/25, and
  with one run each those accepted-rate moves are not reliable. What the forms are for is
  keeping a call without its payload out of the grammar, which the grammar test checks.
- With the default tool set (`artifact_guide` present) the same model made no artifact at all on
  main: it called `artifact_guide` with the name `artifact_create` and ran to the 6,000-token
  limit in 7 of 10 prompts. The grammar PR's description has those numbers.
- What still fails (55 refused calls in the last row, reasons in the results file): `path` sent for
  a one-file artifact (36), an id that looks like a UUID but is not one the store returned (17),
  `old_str` not found in the artifact (2). All three are the model, not the schema; the grammar cannot know whether an
  artifact has several files or which ids exist.
- Not measured: whether the pages work (the eval reads the source only), other models, remote
  providers, prompts where no artifact is wanted. The prompts are one set, written once.

## Refusals the model can fix itself (#1090)

Same 20 prompts and model. The change: (a) on an artifact of one file a `path` is let through, with
a note, only when it names that file (the name its type implies: `index.html`, `index.tsx`, ...);
any other `path` is refused and says so; (b) an id the chat does not have is answered with the
chat's real ids. Results in `results-refusals-llama-3.2-3b-q4km.json` (it also holds the first
version, which ignored every `path`: 99 / 128, 77 %, but it let `logo.svg` replace a whole app).
One run each, so a few calls either way are noise.

| | Made an artifact | `artifact_create` | `artifact_rewrite` | `artifact_update` | All calls accepted |
|---|---|---|---|---|---|
| main | 18 / 20 | 44 / 44 | 20 / 50 | 0 / 27 | 64 / 121 (53 %) |
| with the change | 18 / 20 | 42 / 42 | 37 / 55 | 6 / 28 | 85 / 125 (68 %) |

Refusals left: 10 ids the chat does not have, 6 one-file refusals (4 of them an empty `path`), 3
`old_str` not found, and a few more.
