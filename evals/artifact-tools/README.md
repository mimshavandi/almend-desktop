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

Same 20 prompts and model, main before and after the change that (a) lets a `path` on a
one-file artifact through with a note in the tool result (`path` ignored), and (b) names the
chat's real artifact ids when a model gives one the chat does not have. Results in
`results-refusals-llama-3.2-3b-q4km.json`; one run each, so a few calls either way are noise.

| | Made an artifact | `artifact_create` | `artifact_rewrite` | `artifact_update` | All calls accepted |
|---|---|---|---|---|---|
| main | 18 / 20 | 44 / 44 | 20 / 50 | 0 / 27 | 64 / 121 (53 %) |
| with the change | 18 / 20 | 52 / 52 | 38 / 49 | 9 / 27 | 99 / 128 (77 %) |

- The 40 `path` refusals are gone. The refusals that remain: 17 ids the chat does not have (the
  same count as before: the clearer message did not stop the model from inventing an id; whether
  it fixes the next call is not measured here), 9 `old_str` not found, 3 `old_str` matching twice.

