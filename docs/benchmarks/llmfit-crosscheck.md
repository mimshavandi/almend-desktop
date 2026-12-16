# Addendum: cross-check against llmfit

llmfit v1.1.26 (MIT, tag commit `b836ce8c42be4b80cde55a31d4427f7f677ba517`) was built from source with `--locked`, run with network access blocked (macOS `sandbox-exec`, `deny network*`) and a private home directory, on the same Apple M3 Ultra (256 GB) as the `dn bench` runs, and then deleted (see the end). Its output is treated as data. We use none of its code or tables.

What was compared: its fit verdict and decode-speed estimate against ours (`dn fit`, and the speed estimate of #1000) and against `dn bench` measurements of the same GGUF files (Q4_K_M, all layers on the GPU, mean of three 128-token runs).

## What it measured about the machine

`llmfit system` reports "RAM Bandwidth: ~366 GB/s (measured)" for this M3 Ultra. Apple publishes 819 GB/s. Its speed estimate used 800 GB/s from its own table (`estimate_basis.gpu_bandwidth_gbps`), so the 366 figure doesn't enter the estimate, but it shows its measured value isn't the GPU's bandwidth.

## Speed

| Model | Measured (Q4_K_M) | Ours | llmfit as reported (its quant) | llmfit formula at our bytes |
|---|---|---|---|---|
| Llama-3.2-3B-Instruct-Q4_K_M | 186.0 | 161.0 (-13%) | 122.0, mlx-8bit (-34%) | 195.6 (+5%) |
| Meta-Llama-3.1-8B-Instruct-Q4_K_M | 108.0 | 99.4 (-8%) | 54.8, mlx-8bit (-49%) | 84.9 (-21%) |
| Qwen3-4B-Q4_K_M | 151.9 | 144.4 (-5%) | 99.7, mlx-8bit (-34%) | 157.7 (+4%) |
| Qwen3-8B-Q4_K_M | 103.8 | 97.6 (-6%) | 53.7, mlx-8bit (-48%) | 82.7 (-20%) |
| Phi-4-mini-instruct-Q4_K_M | 161.6 | 145.5 (-10%) | 114.7, mlx-8bit (-29%) | 160.0 (-1%) |
| gpt-oss-20b-Q4_K_M | 145.7 | 144.3 (-1%) | 161.3, mlx-8bit (+11%) | 157.7 (+8%) |
| Qwen3-30B-A3B-Q4_K_M | 132.2 | 159.4 (+21%) | 118.6, mlx-8bit (-10%) | 191.3 (+45%) |
| Mistral-Small-24B-Instruct-2501-Q4_K_M | 44.4 | 44.4 (+0%) | 18.7, mlx-8bit (-58%) | 30.0 (-32%) |
| qwen2.5-0.5b-instruct-q4_k_m | 302.2 | 254.4 (-16%) | 698.3, mlx-8bit (+131%) | 862.7 (+185%) |
| gemma-4-E2B-it-Q4_K_M | 122.5 | 135.2 (+10%) | 85.9, mlx-8bit (-30%) | 139.7 (+14%) |
| gemma-4-26B-A4B-it-UD-Q4_K_M | 97.8 | 120.6 (+23%) | 84.1, mlx-8bit (-14%) | 114.9 (+17%) |
tok/s on the M3 Ultra; the percentage is the error against the measurement.

- **"llmfit as reported"** is what `llmfit info <model>` prints. It picks its own quantisation (here MLX 8-bit, a different runtime and file than our Q4_K_M), so most of its error is a different model being estimated, not a wrong formula. It is not a like-for-like number.
- **"llmfit formula at our bytes"** is our reconstruction, not llmfit output: its published roofline `bandwidth × 0.55 ÷ model bytes` with its 800 GB/s, applied to our active bytes per token. It isolates its constant efficiency. It over-estimates small models (0.5B: +185%) because it has no per-token cost that doesn't shrink with the model, and under-estimates large dense ones (24B: -32%, 8B: -20%) because 0.55 is below the roughly 0.9 the large models reach here. It over-estimates the Qwen3-30B-A3B MoE by 45%.
- **Ours** was fitted to the same eleven measurements, so its errors are fit errors, not held-out errors (largest: the two MoE models, +21% and +23%). A second machine would be the real test. llmfit's constant was not fitted to this machine.

## Fit verdicts (unified memory, same file, `dn fit --unified --ram-gb N` against `llmfit --ram NG info`)

| RAM | Where they agree | Where they differ |
|---|---|---|
| 8 GB | The 3B and 4B models fit; the 20B to 30B models don't. | 8B models: llmfit says Good; ours says memory pressure at a 2048-token context (5.7 GiB needed). its notes cap the context at 8192 tokens for the estimate; we didn't work out its exact accounting. Ours counts the KV cache, buffers and the prompt cache at the context it recommends. |
| 16 GB | The 3B to 8B models fit. | gpt-oss-20b: llmfit Good, ours memory pressure (12.3 GiB at 2048 tokens). Qwen3-30B-A3B: llmfit Good by switching to a Q2_K file, ours blocked at Q4_K_M (it names a smaller quant instead). gemma-4-26B-A4B and Mistral-Small-24B: llmfit Marginal at MLX 4-bit, ours blocked at Q4_K_M. |
| 32 GB | All models up to 24B fit. | Qwen3-30B-A3B: llmfit Perfect (MLX 4-bit, 18 GB), ours caution at 8192 tokens (20.2 GiB with a context). gemma-4-26B-A4B: llmfit Marginal at MLX 8-bit, ours caution with a 19 GiB need at Q4_K_M. |

The pattern: llmfit rates the best quantisation it can find for the memory, from parameter counts; we rate the file the person would download, from its tensor sizes, with context and the prompt cache. Where they differ at the 16 GB and 8 GB lines, ours is the stricter and counts what the app actually loads. No Mac of those sizes was available to check which verdict is right; the nearest evidence is the earlier tier-8 CI runs, which ran the 3B and 4B models and no larger ones. This is a gap, not a result.

## Where each is wrong, and why

- **llmfit:** one efficiency constant (0.55) for every device and model; a bandwidth table keyed by device with no per-token overhead; memory from parameter-count rules (we did not find the prompt cache in its accounting); quality scores from a leaderboard (not used here); its machine bandwidth probe returned about half of the published figure.
- **Ours:** calibrated on one chip, so no claim for other chips; the two MoE models are about 20% too fast, so routing cost isn't modelled; the table has two rows, so most machines get "no estimate".

## Removal

llmfit's binary, source checkout, build directory, cargo target and private home directory (all under one folder) were deleted after the comparison and the paths confirmed gone. Nothing from it was installed on the PATH. It never had network access; only cargo fetched its crates (from crates.io, checked by the lockfile) into the shared cargo cache.
