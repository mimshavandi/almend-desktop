# Inline blocks: can a small local model write them?

`run.py` asks a model (through `llama-server`) for 20 inline blocks, once with the schema as a
constrained-decoding grammar and once without, and has Rust (`dn-blocks`) judge every output.
Spec: ADR-0033. Schema: `crates/dn-blocks/schema/inline_blocks_v1.json`.

Result on Llama 3.2 3B Instruct Q4_K_M, Apple M3, temperature 0, one run per prompt, the same
prompt in both modes (`results-llama-3.2-3b-q4km.json`):

| Mode | Valid | Right component | Mean time | Mean tokens |
|---|---|---|---|---|
| Unconstrained | 10 / 20 | 10 / 20 | 0.90 s | 92.5 |
| Constrained (JSON schema) | 20 / 20 | 20 / 20 | 0.77 s | 78.2 |

Without the grammar the 10 failures were: broken JSON (2), a made-up table shape such as `{"cell": ...}` rows (2), a button handler the app does not have (3), and a form with a wrong handler or a wrong shape (3). (Times differ from an earlier run of the same eval, 2.17 s and 1.62 s, because the machine was busier; the ratio is the point, not the seconds.) A first constrained run of an earlier schema
scored 15 / 20: the 5 misses were handler names and the choice options, which that schema left
open. Writing them into the schema (a `const` for each handler, two field shapes) fixed all five,
so the rule is: anything the app must not accept goes into the schema, where the grammar enforces it.

Not measured: the remote-model path (structured output, or validation plus one retry), other
models, and prompts that should NOT produce a block.
