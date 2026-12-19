### macos/aarch64 · 256 GB unified

| model | quant | backend | placement | ctx | pp t/s | tg t/s | first token ms | chat t/s | peak RSS GiB | quality |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| Llama-3.2-3B-Instruct-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 3448.8 | 183.8 | 183 | 185.6 | 2.4 | 10/14 |
| Meta-Llama-3.1-8B-Instruct-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 1531.3 | 108.0 | 398 | 106.0 | 5.1 | 10/14 |
| Mistral-Small-24B-Instruct-2501-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 491.2 | 44.0 | 1225 | 43.8 | 13.8 | 12/14 |
| Phi-4-mini-instruct-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 2952.4 | 149.3 | 207 | 141.4 | 2.8 | 11/14 |
| Qwen3-30B-A3B-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 2603.3 | 124.0 | 279 | 123.8 | 17.5 | 12/14 |
| Qwen3-4B-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 2630.1 | 144.5 | 242 | 144.2 | 2.9 | 11/14 |
| Qwen3-8B-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 1521.7 | 103.7 | 403 | 100.4 | 5.2 | 13/14 |
| gemma-4-26B-A4B-it-UD-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 2503.8 | 97.8 | 289 | 96.8 | 16.5 | 14/14 |
| gemma-4-E2B-it-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 4467.7 | 109.9 | 157 | 119.4 | 3.2 | 13/14 |
| gpt-oss-20b-Q4_K_M | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 2611.2 | 146.4 | 266 | 148.8 | 11.2 | 14/14 |
| qwen2.5-0.5b-instruct-q4_k_m | Q4_K_M | llamacpp | GPU (all layers requested) | 832 | 20073.0 | 302.4 | 39 | 301.9 | 0.6 | 9/14 |


pp/tg: llama-bench-style prompt and generation tokens/s (in-process llama.cpp only). First token and chat t/s: the same long prompt streamed through the chat path, so backends compare on equal terms. Peak RSS: of `dn`, or of the server with `--server-pid`. Quality: the 14-prompt smoke set (`dn bench --quality`).
