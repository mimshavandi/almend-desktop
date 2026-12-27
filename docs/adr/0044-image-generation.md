# ADR-0044: Image generation: a local engine, a commercial-use default model, own-key cloud models, and marked output

**Status:** Proposed · **Date:** 2026-12-27 · **Relates to:** [ADR-0003](0003-inference-layer.md), [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0011](0011-model-sources.md), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0027](0027-storage-housekeeping-and-retention-limits.md), [ADR-0039](0039-curated-local-model-catalogue.md)

Nothing below is built. §9 lists what a trial must measure before any build decision, and §8 records the maintainers' decisions on the open questions. The status stays Proposed until the trial reports.

## Context

Chat models are text-only. Asked "Can you make images?", a local model draws an SVG and calls it an image. People expect real pictures, and the EU AI Act's transparency duties for generated images (Art. 50), as we read the Commission's pages, apply from 2 August 2026, with a transition to 2 December 2026 for systems already on the market; to be confirmed by counsel.

## Decision

### 1. A local image engine behind a trait, as chat is

Image models implement an `ImageModel` trait next to `dn_core::chat::ChatModel`: prompt (and optional input image for edits) in, PNG bytes and the settings used out; cancel and progress as events. The first engine candidate is **stable-diffusion.cpp** (MIT per its LICENSE file; C/C++ on ggml; CPU, CUDA, Vulkan, Metal and others; lists FLUX.1, FLUX.2, SD1.x/SDXL/SD3 and image-edit models). Others to compare in the trial: a Rust-native candle pipeline, and Apple's MLX diffusion examples for Macs only. The engine runs in a separate process, as the sandbox does for tools, so a crash or a slow render never freezes the app.

### 2. A default model whose licence allows commercial use

The default is the smallest model that passes the quality bar of §9 and whose licence allows commercial use of the outputs and redistribution of the weights. **FLUX.1 schnell** is the first candidate (Apache-2.0 per the Hugging Face model cards of its GGUF conversions; the original card is gated and was not read, so the licence text is not verified at the source and must be before listing). The engine's licence and the model's licence are separate checks; passing one says nothing about the other. Models with non-commercial or revenue-limited terms (FLUX.1 dev, FLUX.2 dev, some SD3 variants) are never the default; they appear only after the person has read their terms in the app and accepted them. Listing follows ADR-0039, including §3's catalogue entry: a model is listed after it passes a recorded test (§9's fixed prompt set, speed and memory) and shows its licence, size and memory need.

### 3. Own-key cloud image models, same contract, no fallback

A provider that offers image generation implements the same `ImageModel` trait with the person's own key (kept in the OS keychain, as for chat). Sending a prompt to a cloud model needs the same consent as sending chat to one. No central Almend service sits between them, and no cloud model is used when a local one fails: the error is shown.

### 3a. Privacy and risk class

For local models, no prompt and no image leaves the device; this is a rule, tested by running the trial's prompts with the network blocked. In ADR-0006's terms, `image_generate` with a local model is `low_write` (it writes a file into the app's store). With a cloud model it is `external_write`: it costs money and sends the prompt (and, for an edit, the input image) off the device, so it is never auto-approved and asks every time, showing the provider and the prompt. Prompts and generated images are conversation data under ADR-0022 and ADR-0027: they follow the conversation's retention and deletion, and an incognito conversation stores neither.

### 3b. Safety defaults

For cloud models, the provider's own filter applies, and the app shows its refusals as they come. For local models the engine has no filter of its own and the app's defaults are: the app refuses prompts asking for sexual images of minors, and for realistic images of a named real person in a way that could deceive (a deepfake); it does not claim to catch everything, and says in the model list that a local model has only this basic check. Whether the check is a keyword list or a small classifier model is decided by the trial: it measures one candidate classifier's false-refusal and miss rates on a fixed set and its size and speed cost, and reports them; a classifier is another model to ship and list under ADR-0039.

### 4. An image artifact in chat

The chat model decides when to call an `image_generate` tool. The tool sits under the normal approvals (ADR-0006): the person approves the first use per conversation and sees the prompt that will be used. The result is an image artifact in the conversation: view, save, a follow-up edit ("make it blue") that re-runs with the previous prompt, seed and settings (image-to-image where the model supports it), and use in documents and slides. It keeps the generating prompt, model id and seed beside the file, so a follow-up and a re-run are reproducible. When no image model is installed, the app says so and offers to add one; it never draws an SVG and calls it an image.

Routing between SVG and the image tool: a request for an illustration, icon, logo, chart or diagram stays an SVG artifact (editable, small, sharp at any size); a request for a photo-like, painterly or realistic picture uses `image_generate`. The tool descriptions say so, and the scope cases of `dn eval artifacts` (questions get no artifact, make-requests get one) gain image cases: "a photo of…" must call the image tool, "an icon of…" must not. When the ask is ambiguous ("make an image of a fox"), the model picks one, says which, and offers the other. The result card names the kind the person got: "Image (generated by <model>)" or "Drawing (SVG, editable)", with a one-click way to ask for the other kind. With no image model installed and no cloud key, a photo-like ask gets an SVG that is labelled a drawing, and a line that a picture needs an image model; it is never called a photo. Own-key cloud image models (§3) take part in this routing like local ones.

### 5. Marking AI-made images: visible and machine-readable

In paraphrase (not the legal text): Article 50(2) makes providers of systems that generate images mark outputs in a machine-readable format; Article 50(4) makes deployers label deepfakes. The Commission's code of practice (final, 10 June 2026) is voluntary and, per its FAQ, imposes nothing beyond the Act. The Commission pages read for this ADR name no technique for images; the code document itself was not readable by our tools, so what it requires for images is not verified.

- **Machine-readable:** every generated or edited image is written with (a) C2PA Content Credentials: a manifest with a `c2pa.created` (or `c2pa.edited`) action whose `digitalSourceType` is IPTC's `trainedAlgorithmicMedia`, and (b) the same source type in the file's own IPTC/XMP metadata, so tools that don't read C2PA still see it. The C2PA manifest is unsigned for now; signing with a key held in the keychain comes later (§8). The Rust SDK `c2pa` (c2pa-rs) is the candidate library: MIT-or-Apache-2.0 per its LICENSE-MIT and LICENSE-APACHE files, supports PNG; it is a new dependency, so it needs the maintainers' approval and an entry in `docs/dependencies.md` before any code, and its whole dependency tree must pass `cargo-deny`.
- **Metadata can be stripped.** The code asks for markings that are hard to remove; metadata alone is not. A pixel-level watermark is a second layer to evaluate in the trial (licences of candidate watermarkers are unchecked). Until then the wording in the app says "marked in the file", not "cannot be removed".
- **Visible:** the app shows an "AI-generated" badge on the image in chat and in documents. Whether a visible mark must be baked into exported files is decided in §8 (not by default, opt-in): the Commission pages read tie visible labels to deepfakes, not to every generated image. The EU icons (basic, fully AI-generated, partially AI-modified) are free to use and optional; using them doesn't establish compliance by itself.
- Whether a local app that runs someone else's open weights is the "provider" of the system, and what the transition date means for a new product, are legal questions this ADR does not answer; counsel should.

### 6. Downloads, disk and memory next to chat models

Image models use ADR-0011's sources, ADR-0039 §3's catalogue entry and the same download, checksum, disk and delete screens, in a separate "Image" section of the model list. The list shows size, memory need and a speed estimate for this machine. Only one image model is loaded at a time, and it is unloaded when idle so a chat model keeps its memory. The fit estimate (ADR-0039's) gains an image-model term.

### 7. Honest wording on machines without a GPU

On CPU-only machines the app shows the estimated time before the first render ("about N minutes for a 512 px image") from the trial's numbers, offers a smaller size or a smaller model, and keeps working in chat meanwhile. It does not hide the wait behind a spinner.

### 8. Decisions on the open questions (maintainers, 2026-12-27), and one open position

1. **Manifest:** unsigned C2PA plus the IPTC source type in the file; signing comes later.
2. **Visible mark:** an in-app badge, and no burned-in mark by default (opt-in). A pixel watermark is a trial item (§5).
3. **Marking library:** the `c2pa` crate is approved after the trial, provided its whole dependency tree passes `cargo-deny`; until then no dependency is added.
4. **Default-model bar:** the thresholds of §9 as written.
5. **Safety:** the defaults of §3b.

**Proposed position, not yet decided:** treat Almend as the Art. 50(2) provider and comply by design. Whether to adopt it is open. Counsel's confirmation of that reading and of the dates in the Context is a **launch gate** (#1735): image generation does not ship before it.

### 9. The trial (before any build decision)

A fixed set of 20 prompts (objects, scenes, people-free and with people, text in image, a follow-up edit chain), each with a fixed seed, run at 512 px and 1024 px on a named M3 Max (Metal) and a CPU-only setup (the same machine with the GPU off, plus an older Intel/AMD laptop if available), for each candidate engine and model at its quantisations. The report gives, per engine, model and size: seconds per image, peak memory, disk size, and a blind pairwise quality comparison of the same prompt across models. Pass thresholds for a default model, set before the run: at most 60 s per 512 px image on the named M3 Max and at most 10 minutes on CPU-only; peak memory within the machine's free memory with a chat model loaded (the fit estimate); and, from at least 5 raters judging 20 prompts each, a win rate of at least 50% against the best candidate. A model that misses a threshold may still be listed as an option with its numbers shown, but not as the default. The safety classifier of §3b is measured the same way. Downloads are kept outside the repositories and deleted afterwards. No code ships from this trial.

## Options considered

| Option | Verdict |
|---|---|
| stable-diffusion.cpp as the engine | First candidate: MIT, one binary, all backends. Compared in §9. |
| candle or MLX diffusion | Compared; MLX is Mac-only. |
| Cloud only | Rejected as the only path: breaks the offline promise; stays as §3. |
| Let the chat model draw SVG | Rejected: it is the failure that prompted this ADR. |
| A central Almend image service | Rejected: no central fallback, no prompts leave the device for local models. |

## Consequences

A second model family to test, list and download, a new tool in the agent loop, and a marking step on every image. Image files carry a prompt and model id, which are personal data if the prompt is; they are stored with the conversation under ADR-0038. The marking library is a new dependency, and the engine, if bundled, another; both need the maintainers' approval after the trial.

## Action items

Trial → report numbers → maintainers decide on engine, default model, marking dependency. Then: `ImageModel` trait and `dn-image` crate; engine process; `image_generate` tool and artifact type; model list section; marking step; wording tests on CPU-only.
