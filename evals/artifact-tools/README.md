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
| schema forms only | 1 / 20 | 2 / 2 | 0 / 0 | 0 / 50 | 2 / 52 (4 %) |
| + tool name written before its arguments | 18 / 20 | 29 / 29 | 19 / 51 | 4 / 35 | 52 / 115 (45 %) |
| + `old_str` not empty, `id` a UUID (final) | 19 / 20 | 38 / 38 | 25 / 49 | 3 / 33 | 66 / 120 (55 %) |

What the numbers say:

- The schema forms alone did not help. The tool-call grammar wrote `arguments` before `name`
  (llama.cpp writes keys alphabetically), so the first argument key the model picked chose the
  tool for it, and with `id` first it chose `artifact_update` every time. Writing the name first
  is what moved the result.
- With the default tool set (`artifact_guide` present) the same model made no artifact at all in
  either build: it called `artifact_guide` with the name `artifact_create` and ran to the
  6,000-token limit in 17 of 20 prompts on main and 15 of 20 with this change (a different case file, not
  kept here).
- What still fails: `path` sent for a one-file artifact (35 refusals) and invented ids that look
  like UUIDs (13). Both are the model, not the schema; the grammar cannot know whether an
  artifact has several files or which ids exist.
- Not measured: whether the pages work (the eval reads the source only), other models, remote
  providers, prompts where no artifact is wanted. The prompts are one set, written once.
