# Artifact tool calls with a small local model

Twenty prompts through `dn eval artifacts` with the real artifact tools and store: 8 ask for an
artifact of each kind, 6 ask for one and then a full rewrite, 6 ask for one and then a small
edit. `artifact_guide` is hidden (`hide_guide`) so the write tools are measured on their own.
Llama 3.2 3B Instruct Q4_K_M, Apple M3, one run per prompt, the app's sampling.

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
- On top of name-first the schema forms add a little: rewrite accepted 25 % → 33 %, no empty
  `old_str`, no call missing its content or sending both `content` and `doc`. They are also what
  keeps a call without content out of the grammar.
- With the default tool set (`artifact_guide` present) the same model made no artifact at all on
  main: it called `artifact_guide` with the name `artifact_create` and ran to the 6,000-token
  limit in 7 of 10 prompts. The grammar PR's description has those numbers.
- What still fails: `path` sent for a one-file artifact (36 of 55 refusals) and invented ids that look
  like UUIDs (12). Both are the model, not the schema; the grammar cannot know whether an
  artifact has several files or which ids exist.
- Not measured: whether the pages work (the eval reads the source only), other models, remote
  providers, prompts where no artifact is wanted. The prompts are one set, written once.
