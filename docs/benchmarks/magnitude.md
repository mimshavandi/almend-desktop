# Magnitude against llama.cpp (#849)

Question: is Magnitude (Apache-2.0 Rust engine with MoE expert streaming) worth adding as an optional engine, next to the llama.cpp we ship?

**Short answer: no change now. Keep llama.cpp. Revisit when Magnitude loads `qwen3moe` and `gpt-oss`.**

## What was measured

- Magnitude `@magnitudedev/cli@0.3.30`, tag commit `6b15ae63a1920891f444a830a8880ad31d86edf1`, built from source with `cargo build --release --locked -p magnitude-engine-cli` (no installer, nothing piped to a shell). Run with an empty environment (`env -i`), Metal, its own cache dir.
- Same GGUFs for both engines, downloaded from Hugging Face at the catalogue's pinned revisions (`crates/dn-models/catalog.json`), each SHA-256 checked against the catalogue.
- Licences: llama.cpp is [MIT](https://github.com/ggml-org/llama.cpp/blob/master/LICENSE), Magnitude is [Apache-2.0](https://github.com/magnitudedev/magnitude/blob/main/LICENSE), the models are Apache-2.0 ([Gemma 4](https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf), [Qwen3](https://huggingface.co/Qwen/Qwen3-30B-A3B-GGUF), [gpt-oss](https://huggingface.co/unsloth/gpt-oss-20b-GGUF)) as the catalogue records, and `dn bench` is this repository's own tool (PolyForm Shield 1.0.0).
- `dn bench` (512-token prompt, 128 generated, 3 runs after a warm-up; chat path, so "first token" is what a user feels). Magnitude through `--endpoint` with `--server-pid` for peak memory.
- **Hardware: one Mac, M3 Ultra, 256 GB. Speeds here are an upper bound, not 8/16 GB speeds.** I have no 8 or 16 GB Mac. Smaller memory was *emulated* with Magnitude's `--weight-cap`, which limits resident weights; it is not a real small machine (no memory pressure from other apps, 800 GB/s memory).

## Results

*Hardware: Apple M3 Ultra, 256 GB; smaller tiers emulated.* "± x" is the standard deviation over the 3 measured runs (population form, as `dn bench` computes it). Quality is how many of the 14 checkable prompts in `dn bench --quality` were answered right; "n/a" means that run was made without `--quality` (it was run for four of the rows, not all). Rows without a ± had a spread under 1% of the value.

| Model (GGUF) | Engine | Gen tok/s | First token | Peak RSS | Quality (14 prompts) |
|---|---|---|---|---|---|
| Gemma 4 12B QAT Q4_0 (dense) | llama.cpp | 64.7 | 664 ms | 12.7 GiB | 13/14 |
| | Magnitude | 68.3 | 453 ms | 15.1 GiB | 13/14 |
| Gemma 4 12B, 12k-token prompt | llama.cpp | 58.3 | 17.4 s | 13.0 GiB | n/a |
| | Magnitude | 64.1 | 12.6 s | 15.4 GiB | n/a |
| Gemma 4 26B-A4B Q4_K_M (MoE, 16.9 GB file) | llama.cpp | 98.5 | 288 ms | 19.5 GiB | n/a |
| | Magnitude | 98.0 | 229 ms | 22.4 GiB | 14/14 |
| same, emulated ~16 GB (`--weight-cap 10 GB`) | Magnitude | 54.5 ± 5.8 | 1.5 s | 11.8 GiB | n/a |
| same, emulated ~8 GB (`--weight-cap 7 GB`; the cap limits only the weights, so the process peaks above 7 GB) | Magnitude | 31.1 ± 7.4 | 1.8 s | 9.1 GiB | n/a |
| same, experts kept in CPU RAM (`--moe-cpu all`) | llama.cpp | 22.9 | 1.6 s | 26.5 GiB (not capped) | n/a |
| gpt-oss-20b Q4_K_M (control MoE) | llama.cpp | 146 | 246 ms | 11.7 GiB | n/a |
| | Magnitude | refused | | | |
| Qwen3-30B-A3B Q4_K_M | llama.cpp | 128 | 277 ms | 18.4 GiB | 12/14 |
| | Magnitude | refused | | | |

Magnitude's refusals: `no registered model family recognizes architecture "gpt-oss"` and `"qwen3moe"`. In #688 it also refused `qwen3`, Llama-3.2 and Llama-3.1.

## Findings

- **Small-memory MoE is not a like-for-like comparison.** Magnitude's capped run (54.5 tok/s in 11.8 GiB) beats llama.cpp with `--moe-cpu all` (22.9 tok/s, 26.5 GiB), but that llama.cpp run was not capped (this Mac has 256 GB, and the RSS includes mapped weights), so it is not a win for either side. The decision rests on how many models Magnitude can load, not on this row. Magnitude's weight cap is worth watching.
- **Where it loads, it is a little faster** on this Mac: +5% to +10% generation and a faster first token on the dense Gemma, equal on the MoE. It uses about 2 to 3 GiB more memory. Cold load took 1 to 2 minutes (kernel tuning on the first run, then cached).
- **The part that could matter on small Macs is the memory cap, and it works only for MoE.** A capped Gemma 26B runs in 9 to 12 GiB at 31 to 55 tok/s (emulated). A dense model with a cap is refused ("the model routes no experts"). The 8 GB tier is dense models, so it gets nothing.
- **Coverage is the blocker.** Of the three MoE models tested, only Gemma 4 26B-A4B loads. Qwen3-30B-A3B and gpt-oss-20b, the two the 16 GB tier would use, do not.
- **Network:** the server held only its listening socket on 127.0.0.1 while idle and while serving. Its OpenTelemetry export is off unless `MAGNITUDE_OTEL`, `MAGNITUDE_OTEL_ENDPOINT` or `OTEL_EXPORTER_OTLP_ENDPOINT` is set. Its build scripts only call `rustc --version`. Models are fetched from Hugging Face and registry.ollama.ai only when its own downloader is used; we passed files.
- **Not measured:** SSD reads per 1000 tokens, concurrent long prompts, and real 8/16 GB hardware. The emulated caps are the best this Mac can do; a real 16 GB Mac with other apps open would show more paging.

## Recommendation

Do not ship Magnitude as an engine. Revisit when a release loads `qwen3moe` and `gpt-oss`, and then measure on a real 16 GB Mac. Until then, MoE on small Macs stays with llama.cpp's expert placement (#118) and, for #853, a smaller quant.

The downloaded models, the build and the Magnitude cache were deleted after the run.
