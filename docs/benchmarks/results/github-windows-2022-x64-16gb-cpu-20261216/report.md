### windows/x86_64 · 16 GB CPU only

| model | quant | backend | placement | ctx | pp t/s | tg t/s | first token ms | chat t/s | peak RSS GiB | quality |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| Llama-3.2-3B-Instruct-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 39.3 | 11.8 | 14303 | 11.7 | 3.6 | 10/14 |
| Meta-Llama-3.1-8B-Instruct-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 16.3 | 5.7 | 34216 | 5.7 | 7.7 | 10/14 |
| Phi-4-mini-instruct-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 34.3 | 9.4 | 16315 | 9.2 | 3.8 | 10/14 |
| Qwen3-4B-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 30.0 | 9.1 | 20329 | 9.0 | 4.2 | 12/14 |
| Qwen3-8B-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 16.2 | 5.4 | 37413 | 5.4 | 7.8 | 13/14 |
| gemma-4-E2B-it-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 51.3 | 14.7 | 12286 | 15.0 | 2.7 | 13/14 |
| gpt-oss-20b-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 15.8 | 8.8 | 33455 | 9.2 | 12.2 | 12/14 |
| qwen2.5-0.5b-instruct-q4_k_m | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 146.2 | 43.4 | 4084 | 43.9 | 0.5 | 8/14 |


pp/tg: llama-bench-style prompt and generation tokens/s (in-process llama.cpp only). First token and chat t/s: the same long prompt streamed through the chat path, so backends compare on equal terms. Peak RSS: of `dn`, or of the server with `--server-pid`. Quality: the 14-prompt smoke set (`dn bench --quality`).
