### linux/x86_64 · 15 GB CPU only

| model | quant | backend | placement | ctx | pp t/s | tg t/s | first token ms | chat t/s | peak RSS GiB | quality |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| Llama-3.2-3B-Instruct-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 38.1 | 10.6 | 14930 | 10.4 | 3.6 | 10/14 |
| Meta-Llama-3.1-8B-Instruct-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 15.3 | 5.1 | 36478 | 5.0 | 8.3 | 10/14 |
| Phi-4-mini-instruct-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 33.4 | 8.5 | 16809 | 8.0 | 4.0 | 10/14 |
| Qwen3-4B-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 28.2 | 8.0 | 21235 | 8.0 | 4.5 | 11/14 |
| Qwen3-8B-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 15.2 | 4.8 | 39171 | 4.8 | 8.4 | 13/14 |
| gemma-4-E2B-it-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 52.0 | 14.4 | 12060 | 14.4 | 4.2 | 13/14 |
| gpt-oss-20b-Q4_K_M | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 18.1 | 7.5 | 30883 | 7.5 | 14.1 | 12/14 |
| qwen2.5-0.5b-instruct-q4_k_m | Q4_K_M | llamacpp | CPU only (no GPU backend) | 832 | 166.2 | 38.0 | 3302 | 38.0 | 0.6 | 9/14 |


pp/tg: llama-bench-style prompt and generation tokens/s (in-process llama.cpp only). First token and chat t/s: the same long prompt streamed through the chat path, so backends compare on equal terms. Peak RSS: of `dn`, or of the server with `--server-pid`. Quality: the 14-prompt smoke set (`dn bench --quality`).
