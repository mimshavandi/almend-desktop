# ADR-0044: Image generation: a local engine, a commercial-use default model, own-key cloud models, and marked output

**Status:** Proposed · **Date:** 2026-12-27 · **Deciders:** project owner, lead · **Relates to:** [ADR-0003](0003-inference-layer.md), [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0011](0011-model-sources.md), [ADR-0039](0039-curated-local-model-catalogue.md)

Nothing below is built. §9 lists what a trial must measure before any build decision, and §8 lists questions the owner has to answer.

## Context

Chat models are text-only. Asked "Can you make images?", a local model draws an SVG and calls it an image. People expect real pictures, and the EU AI Act's transparency duties for generated images apply from 2 August 2026 (Art. 50, with a transition to 2 December 2026 for systems already on the market, per the Commission's FAQ on the code of practice).

## Decision

### 1. A local image engine behind a trait, as chat is

Image models implement an `ImageModel` trait next to `dn_core::chat::ChatModel`: prompt (and optional input image for edits) in, PNG bytes and the settings used out; cancel and progress as events. The first engine candidate is **stable-diffusion.cpp** (MIT per its LICENSE file; C/C++ on ggml; CPU, CUDA, Vulkan, Metal and others; lists FLUX.1, FLUX.2, SD1.x/SDXL/SD3 and image-edit models). Others to compare in the trial: a Rust-native candle pipeline, and Apple's MLX diffusion examples for Macs only. The engine runs in a separate process, as the sandbox does for tools, so a crash or a slow render never freezes the app.

### 2. A default model whose licence allows commercial use

The default is the smallest model that passes the quality bar of §9 and whose licence allows commercial use of the outputs and redistribution of the weights. **FLUX.1 schnell** is the first candidate (Apache-2.0 per the Hugging Face model cards of its GGUF conversions; the original card is gated and I could not read it, so the licence text must be checked at the source before listing). Models with non-commercial or revenue-limited terms (FLUX.1 dev, FLUX.2 dev, some SD3 variants) are never the default; they appear only after the person has read their terms in the app and accepted them. Listing follows ADR-0039: a model is listed after it passes a recorded test (§9's fixed prompt set, speed and memory) and shows its licence, size and memory need.

### 3. Own-key cloud image models, same contract, no fallback

A provider that offers image generation implements the same `ImageModel` trait with the person's own key (kept in the OS keychain, as for chat). Sending a prompt to a cloud model needs the same consent as sending chat to one. No central Almend service sits between them, and no cloud model is used when a local one fails: the error is shown.

### 4. An image artifact in chat

The chat model decides when to call an `image_generate` tool. The tool sits under the normal approvals (ADR-0006): the person approves the first use per conversation and sees the prompt that will be used. The result is an image artifact in the conversation: view, save, a follow-up edit ("make it blue") that re-runs with the previous prompt, seed and settings (image-to-image where the model supports it), and use in documents and slides. It keeps the generating prompt, model id and seed beside the file, so a follow-up and a re-run are reproducible. When no image model is installed, the app says so and offers to add one; it never draws an SVG and calls it an image.

### 5. Marking AI-made images: visible and machine-readable

Article 50(2) makes providers of systems that generate images mark outputs in a machine-readable format; Article 50(4) makes deployers label deepfakes. The Commission's code of practice (final, 10 June 2026) is voluntary and, per its FAQ, imposes nothing beyond the Act. The pages I could read name no technique for images; the code PDF itself I could not read.

- **Machine-readable:** every generated or edited image is written with (a) C2PA Content Credentials: a manifest with a `c2pa.created` (or `c2pa.edited`) action whose `digitalSourceType` is IPTC's `trainedAlgorithmicMedia`, and (b) the same source type in the file's own IPTC/XMP metadata, so tools that don't read C2PA still see it. The C2PA manifest is unsigned or signed with a key held in the keychain; the choice is an open question (§8). The Rust SDK `c2pa` (c2pa-rs) is the candidate library: MIT-or-Apache-2.0 per its LICENSE-MIT and LICENSE-APACHE files, supports PNG; it is a new dependency, so it needs the owner's yes and an entry in `docs/dependencies.md` before any code.
- **Metadata can be stripped.** The code asks for markings that are hard to remove; metadata alone is not. A pixel-level watermark is a second layer to evaluate in the trial (licences of candidate watermarkers are unchecked). Until then the wording in the app says "marked in the file", not "cannot be removed".
- **Visible:** the app shows an "AI-generated" badge on the image in chat and in documents. Whether a visible mark must be baked into exported files is an open question (§8): the pages I read tie visible labels to deepfakes, not to every generated image. The EU icons (basic, fully AI-generated, partially AI-modified) are free to use and optional; using them doesn't establish compliance by itself.
- Whether a local app that runs someone else's open weights is the "provider" of the system, and what the transition date means for a new product, are legal questions this ADR does not answer; counsel should.

### 6. Downloads, disk and memory next to chat models

Image models use ADR-0011's sources and the same download, checksum, disk and delete screens, in a separate "Image" section of the model list. The list shows size, memory need and a speed estimate for this machine. Only one image model is loaded at a time, and it is unloaded when idle so a chat model keeps its memory. The fit estimate (ADR-0039's) gains an image-model term.

### 7. Honest wording on machines without a GPU

On CPU-only machines the app shows the estimated time before the first render ("about N minutes for a 512 px image") from the trial's numbers, offers a smaller size or a smaller model, and keeps working in chat meanwhile. It does not hide the wait behind a spinner.

### 8. Open questions for the owner

1. Unsigned or signed C2PA manifest (a signed one needs a certificate and a key the app holds; unsigned still carries the source type).
2. Bake a visible mark into exported files, or only badge in the app?
3. Add the `c2pa` crate (MIT or Apache-2.0) once the trial passes?
4. Which sizes and models count as the bar for "default" (§9)?
5. Safety: which prompts the app refuses, and whether local models get a filter at all (an image-safety classifier is another model to ship).

### 9. The trial (before any build decision)

A fixed set of 20 prompts (objects, scenes, people-free and with people, text in image, a follow-up edit chain) run at 512 px and 1024 px on an M3 Max (Metal) and CPU-only (the same machine with the GPU off, and one older Intel/AMD laptop if available), for each candidate engine and model at its quantisations. Report: seconds per image, peak memory, disk size, and a quality score from a blind pairwise comparison of the same prompt across models; failures and licence checks are listed. Downloads are kept outside the repos and deleted afterwards. No code ships from this trial.

## Options considered

| Option | Verdict |
|---|---|
| stable-diffusion.cpp as the engine | First candidate: MIT, one binary, all backends. Compared in §9. |
| candle or MLX diffusion | Compared; MLX is Mac-only. |
| Cloud only | Rejected as the only path: breaks the offline promise; stays as §3. |
| Let the chat model draw SVG | Rejected: it is what the owner reported. |
| A central Almend image service | Rejected: no central fallback, no prompts leave the device for local models. |

## Consequences

A second model family to test, list and download, a new tool in the agent loop, and a marking step on every image. Image files carry a prompt and model id, which are personal data if the prompt is; they are stored with the conversation under ADR-0038. The marking library is a new dependency, and the engine, if bundled, another; both need the owner's yes after the trial.

## Action items

Trial → report numbers → owner decides on engine, default model, marking dependency. Then: `ImageModel` trait and `dn-image` crate; engine process; `image_generate` tool and artifact type; model list section; marking step; wording tests on CPU-only.
