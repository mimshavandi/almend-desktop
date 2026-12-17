# ADR-0031: Audio artifacts: audiobooks and podcasts as editable sources, rendered per segment on the Node

**Status:** Proposed · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0011](0011-model-sources.md), [ADR-0024](0024-artifacts-target-architecture.md) (Amendment A, typed documents), [ADR-0026](0026-voice.md), [ADR-0027](0027-storage-housekeeping-and-retention-limits.md) · **Relates to:** [ADR-0030](0030-open-model-link-host.md), [ADR-0032](0032-inference-queue.md)

This is a design. No product code changes with it. O2 and O3 were decided by the owner on 2026-12-17; O1, O4 and O5 are held, and their leanings stay leanings. The status stays Proposed while they are open. Screens go to the Design System before any code. No engine is added by this ADR; each is a catalogue entry and, where it needs a new runtime, a dependency approved on its own.

## Context

ADR-0026 gave Almend local speech: dictation, read aloud, conversation. It did not cover **making** audio: an audiobook from a manuscript, a podcast episode with two speakers, a bedtime story in the parent's own voice, and later songs. The owner's voice app will ask for the same work through Open Model Link ([ADR-0030](0030-open-model-link-host.md)).

Such work has three properties that decide the design:

1. **It is long.** A book is hours of audio and can take hours to render on a home computer.
2. **It is edited.** A wrong name in chapter 7 should not mean rendering the book again.
3. **It may use a cloned voice.** In the first release that is only the person's own voice (O2).

## Decision

### 1. Order

- **First: audiobook and podcast.** Speech only: one narrator, or several speakers.
- **Later: songs and music,** after speech works and the music engines (§4.3) are checked on our reference machines. Nothing in the first release depends on them.

### 2. The artifact is the source, not the audio

An audio artifact is a new typed document beside Docs, Sheets, Slides and Board (ADR-0024 Amendment A). What the person edits and what is saved and synced is the **source**:

| Part | What it holds |
|---|---|
| **Script** | The text, split into **segments**: a paragraph, a line of dialogue, or a pause. Each segment has a stable id. |
| **Chapters** | Ordered groups of segments, with titles. A podcast episode is one chapter or several parts. |
| **Speakers** | Named roles (Narrator, Host, Guest, a character). Each segment belongs to one speaker. |
| **Voices** | Which voice each speaker uses: a system or catalogue voice, or a cloned voice (§5). Per speaker: engine, voice, language, speed and style settings. |
| **Sound** | Pauses, and later music beds and effects, as their own segments. |
| **Render settings** | Output format, loudness target (for example −16 LUFS for podcasts; for audiobooks, the store's own specification, such as ACX's RMS −23 to −18 dB with peaks below −3 dB), chapter markers. |

The **audio is derived** from the source. Each rendered segment is stored under a key made from everything that affects its sound: the segment text, speaker settings, engine and model version, and voice. So:

- **Editing one segment re-renders only that segment.** Changing a speaker's voice re-renders only that speaker's segments. Nothing else is touched.
- **Exports join the stored segments** (with crossfades and pauses) into one file per chapter or one for the whole work: WAV, FLAC or Opus; MP3 and M4B (AAC) only where an encoder with a permissive licence is available, which is checked before they are offered. Following ADR-0024 A.9, assembly may run on the Node, and saving to a file happens on the desktop.
- **Rendered audio is a cache,** kept outside the artifact's append-only version store and outside the per-artifact asset cap (ADR-0024 A.2). Storage housekeeping (ADR-0027) may clear it, and the artifact still opens and can render again; ADR-0027 §3's table gains a row for it. The source is never trimmed. Results of an OML app's jobs are not a cache: they are kept for the stated retention ([ADR-0030](0030-open-model-link-host.md) §3).
- Audio files do not sync between devices; the source does (ADR-0014 §3). A device that wants the audio renders it, or fetches it from the Node over a direct path only (the Relay's 1 MiB messages are not for audio, ADR-0014 §4a).
- **Cloned voices do not sync by default.** A source that names a cloned voice opens on another device with that speaker marked "voice not on this device". **Decision for the owner (O5), held.**

### 3. Long renders run as Node jobs

- A render is a job in the inference queue ([ADR-0032](0032-inference-queue.md)): tier 4 (long jobs, in the window ADR-0032 O2 decides) by default, or tier 1 when the person presses "Render this chapter now" and waits.
- **One segment is one unit of work.** Between segments of a tier-1 render, tier-2 requests from paired apps may run, so an app with someone waiting is not held for a whole chapter.
- **Segments are saved one by one.** Each finished segment is saved before the next starts, so a render can be paused, survives a restart, and resumes where it stopped (ADR-0032 §6).
- **On the Node** when there is one, so the render continues while the desktop app is closed. On a desktop without the Node role, the render runs while Almend is open.
- **Pauses on battery** unless the person allows it for that render.
- **Progress** shows in the artifact (segments done, estimated time left, or "unknown" when there is no basis for one) and in the Activity panel (ADR-0032 §8).
- An OML app's job (OML `long-render`) uses the same renderer and the same queue, with the app's own segments.

### 4. Engines

All licences below were read on 2026-12-17 from each project's own licence file and, for weights, its model card on Hugging Face. Speeds and quality are unknown until the benchmark harness (ADR-0003) measures them on the reference machines; nothing from a README is quoted as ours.

#### 4.1 Speech

| Engine | Code | Weights | What it adds | Notes to check before building |
|---|---|---|---|---|
| **Kokoro-82M** | Apache-2.0 (`hexgrad/kokoro`) | Apache-2.0 (`hexgrad/Kokoro-82M`) | Small, fast narrator voices; already chosen in ADR-0026 §2.2 | Only without espeak-ng (GPL-3.0), as ADR-0026 §2.2 says; so only for languages misaki covers alone. No cloning. |
| **Chatterbox** (Multilingual) | MIT (`resemble-ai/chatterbox`) | MIT (`ResembleAI/chatterbox`) | Voice cloning from a short sample; 23+ languages; emotion control | Its README says it is retired and no longer maintained: we would own fixes. Its watermarker, Perth (MIT, `resemble-ai/Perth`), is Python and needs its own port (§4.2). Its Japanese text frontend uses pykakasi, which is GPL-3.0 and can't come along (ADR-0017), so Japanese is left out unless another frontend is found. |
| **Qwen3-TTS** (0.6B and 1.7B) | Apache-2.0 (`QwenLM/Qwen3-TTS`) | Apache-2.0 (`Qwen/Qwen3-TTS-12Hz-1.7B-Base` checked; each variant's card to be read before it is listed) | Voice cloning from about 3 seconds; voice design from a description; 10 languages | Larger; fit on 8 GB machines unknown. |

#### 4.2 How they run

These engines are published as PyTorch code. Almend runs models in Rust with ggml or, where needed, ONNX Runtime (ADR-0003, ADR-0026 §2.2). For each engine, before it is listed, one of:

- a maintained ggml or GGUF port;
- an ONNX export run with `ort`, the runtime ADR-0026 §12 already asks the owner to approve;
- otherwise it is **not listed**. A bundled Python runtime is not part of this ADR.

Weights are accepted only in formats that can't run code (safetensors, GGUF, ONNX), never pickle, as in ADR-0026 §2.4.

#### 4.3 Music, later

| Engine | Code | Weights | Notes |
|---|---|---|---|
| **ACE-Step** v1 (3.5B) | Apache-2.0 (`ace-step/ACE-Step`) | Apache-2.0 (`ACE-Music/ACE-Step-v1-3.5B`; the old `ACE-Step/…` ids redirect) | Songs with lyrics and vocals. |
| **ACE-Step 1.5** | MIT (`ace-step/ACE-Step-1.5`) | MIT (`ACE-Music/Ace-Step1.5`) | Newer generation; variants' cards to be read one by one. |
| **YuE** | Apache-2.0 (`multimodal-art-projection/YuE`) | **Mixed.** The first YuE weights (for example `m-a-p/YuE-s1-7B-anneal-en-cot`) are Apache-2.0. **YuE2 weights are CC BY-NC 4.0** (non-commercial), with a waiver for individual creators stated in the repository's `MODEL_LICENSE`; the waiver does not cover companies' commercial use. | YuE2 is not offered as a default; if listed at all, it carries the non-commercial warning (ADR-0011) and the waiver's text. |

Music is a separate decision when it is built; this table only records what was checked.

### 5. Voice-clone consent in Almend

Whatever the OML specification ends up requiring (OML Q3), Almend's own rule is:

- **Your own voice:** the person records a short phrase Almend shows, chosen at random, live in the app, and the recording must match the phrase (checked with Whisper, ADR-0026 §2.1). A file upload alone is not enough for "my own voice". Checking that the phrase and the reference sample are the same speaker would need a speaker-verification model, which no ADR names yet; it is not part of the first release.
- **Voices requested by OML apps** (`POST /oml/v0/voices`): the recording happens on the phone, so the live-phrase rule can't apply there. Until OML Q3 is settled, Almend answers `consent_required` unless the person approves each such voice on the host, seeing its name, the app, and the consent statement.
- **Only the person's own voice in the first release** (O2, decided by the owner, 2026-12-17). Cloning someone else's voice, even with stated consent, is not offered. For voices requested by OML apps, the person's approval on the host includes confirming that it is their own voice.
- **Watermark:** every clip made with a cloned voice carries an inaudible watermark where a watermarker runs in Almend (Perth for Chatterbox, once ported), and the artifact records which voice made which segment. Engines without a watermarker are not refused (O3, decided by the owner, 2026-12-17); the voice library says which voices are watermarked.
- **Where voices live:** cloned voices and their reference audio are stored encrypted with the person's data, are never shared with OML apps other than the one that made them (OML §4.7), and are deleted with one action. Reference audio is not kept once the voice is made, unless the engine needs it to speak.
- **Never** a voice from a public figure's recordings by name, and no "find this voice" search.

### 6. Screens (to the Design System first)

- The audio artifact editor: script with speaker labels, chapters, voice per speaker, a segment's state (rendered, changed, rendering), play from any segment.
- Voice library: system, catalogue and cloned voices; each cloned voice is labelled as the person's own and shows whether it is watermarked.
- Create a voice: the live phrase, the person's confirmation that it is their own voice, what is kept.
- Render panel: tier (now or idle/night), estimate, pause on battery.

## Options considered

| Option | Why not chosen |
|---|---|
| **Source plus per-segment audio cache (chosen)** | |
| Audio file as the artifact | Any edit means re-recording or splicing by hand; the source is lost |
| Render whole chapters | One change re-renders a whole chapter; a crash loses the chapter |
| Cloud TTS only | Costs per character, sends manuscripts and voices out; conflicts with local by default (ADR-0026) |
| A bundled Python runtime for the engines | Large, hard to sandbox and sign; not decided here |

## Trade-offs

- **Storage:** per-segment audio takes room; it is a cache and can be cleared.
- **Engine maintenance:** Chatterbox is archived upstream; Qwen3-TTS is larger. Two speech engines with cloning mean two to check and maintain.
- **Consent checks can't prove everything.** A live phrase proves a live speaker, not identity; the confirmation records what the person stated about whose voice it is.

## Consequences

- A new typed document, "Audio", in `dn-artifacts`, with its source model and segment keys. It adds a variant to `dn-core`'s `ArtifactType`, a contract change for which this ADR is the reference.
- ADR-0027 §3 gains a row for rendered segment audio (a cache).
- A renderer that turns segments into jobs on the inference queue (ADR-0032) and stores results by key.
- Catalogue entries for the engines in §4.1 once §4.2 is met.
- Exports: WAV, FLAC, Opus, MP3 where a permissive encoder is available, and M4B with chapters.
- A voice library with consent records.

## Decisions for the owner

- **O1. Held.** Audiobook and podcast first, music later (§1). Confirm.
- **O2. Decided by the owner, 2026-12-17:** only the person's own voice in the first release (§5).
- **O3. Decided by the owner, 2026-12-17:** watermark where the engine supports it; engines that can't are not refused (§5).
- **O4. Held.** Which of Chatterbox and Qwen3-TTS to build first. Leaning: decide after measuring both on the 8 and 16 GB reference machines.
- **O5. Held.** Whether cloned voices sync between the person's devices (§2). Leaning: no; each device that needs a voice makes it there, or renders on the Node.

## Action items (to be filed as issues after the owner's review)

1. Owner decisions O1, O4 and O5 (held; O2 and O3 decided).
2. Design System review of the screens in §6.
3. The Audio typed document: source model, segment keys, sync of the source only.
4. Spike: run Chatterbox and Qwen3-TTS through ggml or ONNX on the reference machines; measure speed, memory and quality.
5. Renderer on the inference queue; per-segment storage; exports.
6. Voice library and the consent flow of §5.
