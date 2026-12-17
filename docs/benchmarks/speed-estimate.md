# Decode-speed estimate: calibration

`dn_models::speed::decode_speed` estimates decode tokens per second before a model is downloaded (#1000):

```text
seconds per token = METAL_TOKEN_OVERHEAD_MS + bytes_per_token ÷ (bandwidth × METAL_EFFICIENCY)
```

`bytes_per_token` is the active weights (only the active experts for a MoE model) plus the KV cache read at 2048 filled tokens, from the GGUF tensor sizes. Bandwidth is the chip's published figure (`APPLE_BANDWIDTH`, each row cites its Apple page).

## How the constants were set

Eleven GGUF models were run with `dn bench --n-prompt 128 --n-gen 128 --reps 3` (mean of the three measured runs) on one Apple M3 Ultra, 256 GB, all layers on the GPU. A single efficiency does not fit: needed efficiency ranged from 0.19 (0.5 GB model) to 0.79 (24B), because small models are limited by a fixed cost per token, not by bandwidth. A least-squares fit of `time = overhead + bytes ÷ speed` gave an overhead of 3.26 ms and 0.93 of the 819 GB/s datasheet figure.

## Estimate against measurement (M3 Ultra, in-sample)

| Model | Active bytes per token | Measured tok/s | Estimated tok/s | Error |
|---|---|---|---|---|
| qwen2.5-0.5b-instruct-q4_k_m | 0.51 GB | 302.2 | 254.4 | -16% |
| Llama-3.2-3B-Instruct-Q4_K_M | 2.25 GB | 186.0 | 161.0 | -13% |
| Qwen3-30B-A3B-Q4_K_M | 2.30 GB | 132.2 | 159.4 | +21% |
| Phi-4-mini-instruct-Q4_K_M | 2.75 GB | 161.6 | 145.5 | -10% |
| Qwen3-4B-Q4_K_M | 2.79 GB | 151.9 | 144.4 | -5% |
| gpt-oss-20b-Q4_K_M | 2.79 GB | 145.7 | 144.3 | -1% |
| gemma-4-E2B-it-Q4_K_M | 3.15 GB | 122.5 | 135.2 | +10% |
| gemma-4-26B-A4B-it-UD-Q4_K_M | 3.83 GB | 97.8 | 120.6 | +23% |
| Meta-Llama-3.1-8B-Instruct-Q4_K_M | 5.18 GB | 108.0 | 99.4 | -8% |
| Qwen3-8B-Q4_K_M | 5.32 GB | 103.8 | 97.6 | -6% |
| Mistral-Small-24B-Instruct-2501-Q4_K_M | 14.66 GB | 44.4 | 44.4 | +0% |

The largest errors are two MoE models (Qwen3-30B-A3B +21%, Gemma 4 26B-A4B +23%): they have more layers and routing work per byte than the dense models, which the formula doesn't model. The same eleven runs set the constants and are the table above, so the 23% worst error is an in-sample fit, not a held-out result.

**Held-out check (leave one out).** Each model was left out in turn, the two constants were refitted on the other ten, and the left-out model was predicted: worst error 26% (Gemma 4 26B-A4B), mean absolute error 12%; Qwen3-30B-A3B +24%, Qwen2.5-0.5B -19%, Llama 3.2 3B -15%, the rest within 12%. This tests the model on unseen models, not on unseen hardware. No M1 Ultra or other chip was available to run, so no held-out machine check exists yet.

## Limits

- One chip. The overhead and efficiency are measured on an M3 Ultra; other chips may differ. Rows for other chips are added only with their own cited bandwidth, and the constants should be re-checked against a measurement on a second chip before the estimate is shown for it.
- NVIDIA, AMD and Intel GPUs, and CPU-only machines, get no estimate: there is no calibration, and RAM speed cannot be read from the operating system.
- A split between CPU and GPU on unified memory gets no estimate.
- Decode only; prompt processing is not estimated.
- A `dn bench` measurement for the same model and machine replaces the estimate.
