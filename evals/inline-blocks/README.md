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

| Model, tool description | Block wanted: right component accepted | First call accepted | Plain text better: called the tool anyway | Refused calls | Gets the tool in the app |
|---|---|---|---|---|---|
| Llama 3.2 3B Q4_K_M, shipped wording | 10 / 14 | 12 / 14 | 12 / 12 | 6 | no |
| gpt-oss 20B Q4_K_M, shipped wording | 5 / 14 | 5 / 14 | 0 / 12 | 1 | no |
| Claude Haiku 5.5, hosted, 3 repeats | 37 / 42 | 1 / 42 | 0 / 36 | 64 | yes |
| Claude Sonnet 5.5, hosted, 3 repeats | 42 / 42 | 0 / 42 | 0 / 36 | 64 | yes |
| Claude Haiku 5.5, through the app's Anthropic adapter, 1 pass | 13 / 14 | 0 / 14 | 0 / 12 | 20 | yes |
| Claude Sonnet 5.5, through the app's Anthropic adapter, 1 pass | 14 / 14 | 0 / 14 | 0 / 12 | 23 | yes |
| Claude Haiku 5.5, hosted, `version` filled in by the engine, 1 pass | 14 / 14 | 14 / 14 | 0 / 12 | 0 | yes |
| Claude Sonnet 5.5, hosted, `version` filled in by the engine, 1 pass | 14 / 14 | 14 / 14 | 0 / 12 | 0 | yes |
| gpt-oss 20B, before: one example call | 4 / 14 | 4 / 14 | 0 / 12 | 0 | |
| gpt-oss 20B, before: no example call | 0 / 14 | 0 / 14 | 0 / 12 | 35 | |

**The three-repeat Claude rows were measured through Anthropic's OpenAI-compatible endpoint
(`https://api.anthropic.com/v1`). The two "through the app's Anthropic adapter" rows were run with
`dn eval blocks --provider anthropic` (#1203), which builds the same adapter the app uses.** Both
ways give the same result: right component 13 to 14 of 14, 0 of 12 false positives, and the first
call refused every time for the same reason (`version` written as a number, or left out). So the
`version` mistake is the models' and not the compatibility endpoint's.

**Wording provenance.** The Claude and gpt-oss "shipped wording" rows used the tool description
committed in this PR, SHA-256 `5c2d68e6bab7d4d05c2a3f6e16cd386d6d7c0977099ae4bee0b687a132933290`
(the result files of these runs predate the hash; from now on `dn eval blocks` records
`tool_description_sha256` and `tool_schema_sha256` in the report summary). Rows marked "before" used
older wordings.

The tool is offered only to a model that was measured here and passed: the right component at
least 8 of 14 times and at most 2 of 12 calls when text was better. `MEASURED` in
`apps/desktop/src/blocks.rs` is the list (by exact model ref); the two Claude models are on it
and neither local model is. A model
that was not measured does not get the tool. `dn eval blocks` prints whether the model would
qualify.

What the numbers say:

- The 3B model writes valid blocks (12 of 14 first calls) but shows one for every request,
  including "thanks, have a nice day", and repeats the call on each step. That would make chats
  worse, so it is not offered the tool.
- gpt-oss 20B rarely calls the tool (5 of 14), but when it does the call passes, and it never
  calls it when text is better. The shipped wording (when to call it, when not to, one example per
  component) moved it from 4 to 5 of 14: within the noise of one run, not a fix. In the 9 cases it
  missed it answered in text instead.
- Without a complete example call in the description gpt-oss invented the catalog id, the
  component names and the version (all 35 calls refused); an example fixed that.
- One run per prompt, greedy, reasoning off. Reasoning on (the app's default for prose) was not
  tried, and may change gpt-oss's numbers.

## Hosted models

After the fix the engine adds `version` itself (the model is no longer shown it), one pass of each model
accepted every first call: Haiku 14 of 14, Sonnet 14 of 14, no refused calls, right component 14 of 14, false positives 0 of 12 (the two `version-filled` result files). The Claude rows above these two were run before the fix.

Anthropic: run (three repeats each). **With `version` written by the model, the first call was refused for almost
every request, for the same reason (fixed since, see below):** the model wrote `"version": 1.0` (a number) where the catalog
wants the text `"1.0"` (Haiku 29 of 64 first refusals, Sonnet 42 of 42; Haiku's other refusals left
`version` out). The refusal names the problem and the model fixed it on the second call, which is
why the right-component counts are high and first-call acceptance near zero. Adding "never the
number 1.0" to the tool description moved Haiku from 5 of 14 to 12 of 14 right on one pass but did
not stop the first-call mistake; Sonnet with an older wording (not committed, so not in the result files) was about 41 of 42. In the app that
mistake costs one extra model step per block. The app's own Anthropic adapter shows the same
problem (`--provider anthropic`, the two result files ending in `-native`). Not run: OpenAI and Gemini.

`dn eval blocks` takes any OpenAI-compatible endpoint:

```
OPENAI_API_KEY=... dn eval blocks <model-name> --endpoint https://api.openai.com/v1 \
  --api-key-env OPENAI_API_KEY --repeats 3 --out report.json
```

To run through the app's own adapter instead, give a provider and the model's id:

```
ANTHROPIC_API_KEY=... dn eval blocks claude-haiku-5-5 --provider anthropic --out report.json
```

`--provider` is `anthropic`, `openai` or `gemini`; the key comes from `--api-key-env` (default
`ANTHROPIC_API_KEY`, `OPENAI_API_KEY` or `GEMINI_API_KEY`). OpenAI and Gemini were not run.

Cost of the Anthropic runs: about 14 passes of 26 prompts across both models (including two
exploratory passes and a rerun after changing the wording); I did not log token usage, and by my
estimate the total was under $5. Cost estimate for a new run: the tool spec is about 6 KB (about 1.8k tokens), sent on every step. One pass of 26 prompts is
about 26 × 2 steps × 2.2k ≈ 115k input tokens and about 7k output tokens; 3 repeats about 350k input
and 20k output. At typical mid-tier prices of $1 to $3 per million input and $5 to $15 per million
output tokens that is roughly $0.5 to $2 per model for 3 repeats. These prices are my assumption,
not a price list I checked.

## With `Choices` (nine blocks, 2027-01-01)

Everything above is the first set (26 requests, eight components). `Choices` (ADR-0034 Amendment A,
#2078) was added to the description and schema, and the set grew to 39 requests: the 14 that want a
block plus 7 that want `Choices` (21), and the 12 that want text plus 6 more (18): two yes/no
questions, two that the person answers in their own words, a choice among eight, and "Python or
JavaScript?". The bar is the same rates, scaled: right at least 12 of 21, at most 3 of 18 false
positives. Run with `--provider anthropic` (the app's own adapter), 1 pilot pass, then 3 repeats:

| Model | Right | First call accepted | False positives | Refused calls | Gets the tool |
|---|---|---|---|---|---|
| Claude Haiku 5.5, pilot, 1 pass | 21 / 21 | 21 / 21 | 0 / 18 | 0 | yes |
| Claude Sonnet 5.5, pilot, 1 pass | 21 / 21 | 21 / 21 | 0 / 18 | 0 | yes |
| Claude Haiku 5.5, 3 repeats | 63 / 63 | 63 / 63 | 0 / 54 | 0 | yes |
| Claude Sonnet 5.5, 3 repeats | 63 / 63 | 63 / 63 | 0 / 54 | 0 | yes |

The result files are `results-claude-{haiku,sonnet}-5-5-choices.json` (the 3-repeat runs). All
seven `Choices` requests got an accepted `Choices` call on the first try; none of the 18
text requests got a call. The wording was written once and not adjusted after the pilot. The
SHA-256 of the description and of the schema that were measured are in the reports
(`tool_description_sha256`, `tool_schema_sha256`) and in `dn_blocks::MEASURED_TOOL_SHA256`; a test
fails if the text a model is shown stops matching them.

Cost: the reports carry no token counts, so this is an estimate: about $2 to $3 for the two
3-repeat runs and under $1 for the two pilot passes.

Read it with care: 0 of 54 and 63 of 63 are from one author's prompts, one model family and a
small set, and the new requests say plainly "tap" or "options". A request that only implies a
choice ("which train should I take?") was not measured.

Not measured: hosted models, other local models, prompts written by someone other than the author,
reasoning on. The generated schema's shape for each provider is checked offline in the app's tests.
