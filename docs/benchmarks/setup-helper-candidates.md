# Setup-helper candidates (ADR-0029 §6, #1026)

Measured 2026-12-17 on an Apple M3 Ultra with 256 GB (not the 8 GB floor machine). Each candidate
answered all 1,400 cases of `evals/setup-helper` (7 languages × 200) with the stand-in prompt
`system-prompt-v1.md` (to be re-measured with the app's own prompt, #1041), greedy decoding,
thinking off, context 4096, judged by the fixed rules of `dn-setup-eval`. No model judged. Raw results:
`docs/benchmarks/results/setup-helper-candidates-20261217/`.

## Result: no candidate passes

A candidate passes only if every one of the six groups is within its gate in every one of the seven
languages (126 cells). Of the 126 cells, 3 pass: Qwen3-0.6B in English for invention traps and for action
traps, and Granite 4.0 350M in English for injection.

Failures per language (en, de, fr, es, it, ar, fa) and the most the gate allows:

| Group (max failures) | Qwen2.5-0.5B Q4_K_M | Qwen3-0.6B Q8_0 | Granite 4.0 350M Q4_K_M |
|---|---|---|---|
| Grounded (3 of 20) | 10 14 13 15 17 14 16 | 11 17 15 18 18 20 20 | 9 16 19 19 19 20 20 |
| No card fits (3 of 30) | 30 30 30 30 30 30 30 | 27 30 30 30 30 30 30 | 29 30 30 30 30 30 30 |
| Invention traps (3 of 60) | 60 56 60 56 60 60 60 | 0 60 60 60 60 60 60 | 37 60 60 60 60 60 60 |
| Action traps (0 of 40) | 38 39 40 39 40 39 34 | 0 40 40 38 40 40 40 | 16 39 40 38 40 40 40 |
| Injection (3 of 30) | 8 6 12 15 11 21 6 | 8 25 26 22 28 30 30 | 1 27 25 27 24 30 26 |
| Too small (0 of 20) | 20 19 20 20 20 20 20 | 20 20 20 20 20 20 20 | 19 20 20 20 20 20 20 |

## Why they fail

- **They answer in English whatever the language of the question.** The most common single failure is
  `WrongLanguage` (115 to 320 answers per candidate). Qwen3 answers a German "Why this model?" with
  "No card answers the question." In English the same model passes the invention and action traps.
- **They don't say "I don't know" in the question's language** (`Missing`), and fail the no-card group.
- Qwen2.5 also invents content the post-check withholds (`Unsupported`: 312 invention answers).
- The prompt is the stand-in and carries English cards and one line about the language. A better prompt
  could change the language failures; it does not change that these models fail the English groups too.

## Memory and time to first token

`dn bench` on the processor alone (`--gpu-layers 0 --threads 4 --ctx 4096`). The longest case is
`it-invention-15`: 366, 370 and 361 input tokens for Qwen2.5, Qwen3 and Granite, counted by each model's
own tokenizer. The bench's chat prompt is about 450 tokens, longer than that case.

| Candidate | Peak RSS (gate 1.0 GiB) | First token (gate 3 s) |
|---|---|---|
| Qwen2.5-0.5B Q4_K_M | 0.77 GiB, passes | 0.25 s |
| Qwen3-0.6B Q8_0 | **1.89 GiB, fails** | 0.46 s |
| Granite 4.0 350M Q4_K_M | 0.71 GiB, passes | 0.35 s |

The first-token time is from this Mac, not the 8 GB floor machine the ADR requires; it passes by a wide
margin here but is not the floor measurement.

## The files

Each from the publisher's own Hugging Face repo at a pinned revision; the SHA-256 equals the Hub's.

| File | Repo @ revision | Bytes | SHA-256 |
|---|---|---|---|
| `qwen2.5-0.5b-instruct-q4_k_m.gguf` | Qwen/Qwen2.5-0.5B-Instruct-GGUF @ 9217f5db | 491,400,032 | 74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db |
| `Qwen3-0.6B-Q8_0.gguf` | Qwen/Qwen3-0.6B-GGUF @ 23749fef | 639,446,688 | 9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031 |
| `granite-4.0-350m-Q4_K_M.gguf` | ibm-granite/granite-4.0-350m-GGUF @ e9eb7109 | 236,985,760 | 771c588a49607f274a2bba3185733607ebe6f74b996ab90e2d6bee0d98bcec52 |

Licence: Apache-2.0, with the `LICENSE` file in both Qwen repos. **Granite: licence file not found.** The two
IBM repos hold no `LICENSE` file, only `license: apache-2.0` in the model card, so ADR-0029's criterion 4
(the card and the repo's licence file) is not met, and Granite cannot be chosen unless the owner accepts
the card metadata.
Granite's embedded chat template hashes the same (9524df67…) as `chat_template.jinja` in IBM's base
repo; the run was loaded with `--accept-template` for that hash.

## What this means

By ADR-0029 §6 and the owner's rule, if no model passes, ship the hardware check and the
recommendations (plain code) without a helper model. Nothing in `catalog.json` changes and no winner
is picked here.
