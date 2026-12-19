# Inline blocks with local models

`dn eval blocks` (ADR-0034, #1075) runs 26 requests through the agent loop with the real
`show_block` tool: the description and schema the app sends, and the engine's own check as the
tool's answer, so a refused call reaches the model as it does in chat. 14 requests ask for a
block (every component at least once), 12 should be answered in text. One run per prompt, greedy,
the app's tool loop (3 steps). A small sample: differences of a few cases are within noise.

```
dn eval blocks <model.gguf> --out report.json
```

Cases: `apps/cli/eval/blocks.default.json`. Not graded: whether the numbers and labels in a block
match the request.

| Model | Block wanted: right component accepted | First call accepted | Plain text better: called the tool anyway | Refused calls |
|---|---|---|---|---|
| Llama 3.2 3B Q4_K_M | 10 / 14 | 13 / 14 | 12 / 12 | 4 |
| gpt-oss 20B Q4_K_M | 4 / 14 | 4 / 14 | 0 / 12 | 0 |
| gpt-oss 20B, description without the example call | 0 / 14 | 0 / 14 | 0 / 12 | 35 |

What the numbers say:

- The 3B model writes valid blocks (13/14 on the first call) but shows one for every request,
  including "thanks, have a nice day". It also repeats the call on each step. A small model needs
  the choice made for it; this is the false-positive rate that matters for the default.
- gpt-oss 20B rarely calls the tool (4/14), but when it does the call passes. Without a complete
  example in the tool description it invented the catalog id, the component names and the
  version (all 35 calls refused); the example and the list of component names fixed that.
- The description now carries one example call and the component list, because the schema alone
  was not enough for that model. These numbers are for that wording.

Not measured: hosted models (OpenAI, Anthropic, Gemini) with their structured-output modes, which
need paid keys; other local models; prompts written by someone other than the author. The
generated schema's shape for each provider is checked offline in the app's tests.
