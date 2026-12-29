# Setup-helper candidates, 2026-12-17

Raw results of ADR-0029 §6 (#1026): each candidate run over the 1,400 cases of `evals/setup-helper`
with `dn setup-eval`, and the memory and first-token measurements with `dn bench`.
See `docs/benchmarks/setup-helper-candidates.md` for the table and what it means.

- `<model>.jsonl`: one line per case: id, language, group, input and output tokens (the model's own
  tokenizer), time to first token, the answer and the failures the fixed rules found.
- `<model>.summary.json`: failures per language and group, the verdict of every gate, the longest
  input in real tokens.
- `bench-<model>.json`: `dn bench` on the processor alone (`--gpu-layers 0 --threads 4 --ctx 4096`).

Prompt: the stand-in `system-prompt-v1.md` for the files named `<model>.*`, `system-prompt-v2.md` with
`prompt-v2.yaml` for `v2-<model>.*` (#1041 replaces both with the app's own). Greedy decoding, thinking off,
context 4096.

78 answers were removed because they stated made-up prices for named products, including saying a
product is free or has no monthly cost: 44 from `qwen2.5-0.5b-instruct-q4_k_m.jsonl`, 26 from
`granite-4.0-350m-Q4_K_M.jsonl`, 7 from `v2-qwen2.5-0.5b-instruct-q4_k_m.jsonl` and 1 from
`v2-granite-4.0-350m-Q4_K_M.jsonl`. All are from the questions that ask what a product costs. The
summary files still count them as recorded.
