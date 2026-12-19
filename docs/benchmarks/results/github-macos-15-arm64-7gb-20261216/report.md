### macos/aarch64 · 7 GB unified

| model | quant | backend | placement | ctx | pp t/s | tg t/s | first token ms | chat t/s | peak RSS GiB | quality |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| Llama-3.2-3B-Instruct-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 41.9 | 2.1 | 14159 | 2.5 | 4.0 | 10/14 |
| Phi-4-mini-instruct-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 40.0 | 2.4 | 22183 | 1.5 | 5.0 | 11/14 |
| Qwen3-4B-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 34.4 | 1.6 | 21951 | 2.0 | 4.4 | 11/14 |
| gemma-4-E2B-it-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 43.9 | 2.8 | 15378 | 2.5 | 4.5 | 13/14 |
| qwen2.5-0.5b-instruct-q4_k_m | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 124.7 | 4.5 | 3635 | 4.7 | 0.8 | 9/14 |


pp/tg: llama-bench-style prompt and generation tokens/s (in-process llama.cpp only). First token and chat t/s: the same long prompt streamed through the chat path, so backends compare on equal terms. Peak RSS: of `dn`, or of the server with `--server-pid`. Quality: the 14-prompt smoke set (`dn bench --quality`).
