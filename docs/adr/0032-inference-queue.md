# ADR-0032: The inference queue on the Node: one in-process scheduler for the person, paired apps and long jobs

**Status:** Proposed · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0003](0003-inference-layer.md), [ADR-0013](0013-plugin-api.md) (§2, jobs), [ADR-0014](0014-demios-node.md), [ADR-0025](0025-node-is-a-role.md), [ADR-0026](0026-voice.md) · **Relates to:** [ADR-0030](0030-open-model-link-host.md), [ADR-0031](0031-audio-artifacts.md)

This is a design. No product code changes with it. The decisions marked **Decision for the owner** are open. The Activity panel goes to the Design System before any code.

## Context

Today one person uses Almend's models, one request at a time, and background add-on jobs run one at a time through `dn-jobs`' scheduler. Two new kinds of work change that:

- **Paired apps** ([ADR-0030](0030-open-model-link-host.md)) send requests at any time, sometimes several apps at once, sometimes with a person waiting on a phone.
- **Long renders** ([ADR-0031](0031-audio-artifacts.md)) take hours and must survive restarts.

A home computer has limited memory: often only one large model fits, and loading one takes seconds to minutes. Running requests in arrival order would swap models constantly, let one app starve others, and make the person at the keyboard wait behind a book render.

## Decision

### 1. In-process, in Rust, on what exists

- **One scheduler in the engine,** in a new module of `dn-jobs` (or a sibling crate if it grows), used by the desktop app and the Node alike.
- **No external broker.** No Redis, RabbitMQ or similar: nothing to install, secure or keep running.
- **Persisted in the local store.** Long jobs, their segments and their state live in `dn-jobs`' tables (new ones prefixed `jobs_queue_`), run by `dn-store`'s migrations. Short requests live in memory only; if the process ends, they fail and the caller is told.
- **Built on what exists:** `dn-jobs`' cancel tokens, pause-all and quiet hours; `dn-models`' fit estimator for memory; `dn-inference`'s loaded models.

### 2. Work items

Every use of a model becomes a **work item**: a chat turn, a transcription, a speech clip, one segment of a long job. Each has:

- the **model** it needs and that model's estimated memory;
- its **tier** (§3) and its **owner**: the person, an add-on, or a paired app (by grant);
- a **cancel token**;
- for segments: the job it belongs to and its saved result.

### 3. Priority tiers

| Tier | What | Examples |
|---|---|---|
| **1** | The person using Almend itself | A chat turn, dictation, read aloud, "Render this chapter now" |
| **2** | A paired app with someone waiting | A phone app's chat or speech request marked `interactive` (OML §5.1), within its limits |
| **3** | Short background work | An add-on's scheduled job, an app's `background` request, embeddings for the knowledge index |
| **4** | Long jobs | Book and podcast renders, an app's long-render job; by default only when the computer is idle or in the night window |

- **A higher tier goes first** when both are ready. Work already running is not interrupted for a higher tier, except a tier-4 segment, which may be stopped and re-queued (it loses at most one segment's work).
- **An app's `interactive` hint is checked.** An app that marks most of its work interactive while no response is read promptly is moved to tier 3 for a while, and the Activity panel says so.
- **Decision for the owner (O1):** whether a paired app with someone waiting (tier 2) can ever come before the person's own background work, and whether the person can raise one app above the others. Leaning: tiers as above; per-app raising later if asked for.

### 4. Memory-aware scheduling and grouping by model

- **Know what fits.** Before starting an item, the scheduler checks that its model is loaded, or that loading it fits in free memory (from the fit estimator and the loaded models), counting models that must stay loaded for tier-1 use (for example the chat model the person has open).
- **Prefer the loaded model.** Within a tier, items for a model that is already loaded go first, so models are not swapped back and forth. A swap happens when the waiting items for another model are older than a limit (for example 30 seconds in tier 2) or more urgent.
- **Batch where the engine can.** Items for the same model may run together where the backend supports batching (for example llama.cpp's parallel slots); otherwise one after another, without unloading between them.
- **Never start what won't fit.** An item whose model can't be loaded now, even after unloading idle models, waits with the reason `model_unavailable` and an estimate, or fails at once if the caller asked not to wait (OML `OML-Max-Wait`).
- **Unload idle models** after a time the person can set, so memory comes back to the rest of the computer.

### 5. Fair turns and per-app limits

- **Within a tier, apps take turns** (round robin across owners; within an owner, first come first served). One app with a thousand segments queued does not stop another app's single request.
- **Per-app limits** come from the grant (OML §5.4), with these defaults on the approval screen: 30 requests a minute, 2 at once, 3 queued jobs, 2,000 segments and 12 hours per job, long jobs when idle only, not on battery. The person can change them per app.
- **Over a limit,** the request is refused at once with `rate_limited` or `queue_full` and a time to retry. Nothing is queued silently beyond the limit.

### 6. Long jobs: saved segments, pause and resume

- A long job is a list of segments, each a work item in tier 4 (or tier 1 when the person waits).
- **A segment's result is saved before it is marked done.** After a crash or restart, the job resumes with the first segment not done. A done segment is never rendered again unless its input changed.
- **Pause and resume** by the person, by the app (for its own jobs), and automatically: on battery, outside the job's allowed window, or when tier-1 work needs the memory.
- **Cancel** stops queued segments at once and the running one as soon as the engine allows. Done segments are kept until deleted.

### 7. Honest wait estimates, cancel, and battery

- **Estimates** come from measured times on this machine: per model, tokens per second or real-time factor, plus load time when a swap is needed, summed over the items ahead in the order the scheduler will actually run them. Until a model has been measured, the estimate is marked `rough`; when there is no reasonable basis, there is no estimate (`null`), not a made-up one.
- **Positions and estimates are shown to each owner for its own work only**: the person sees everything; an app sees its own items (OML §5.3).
- **Cancel** is always available: closing a request cancels it; jobs have a Cancel button and an API call.
- **On battery,** tier-4 work pauses (`paused: on_battery`) unless the person allowed it for that job or app. When power returns, it resumes on its own. On a desktop without a battery, this never applies.

### 8. Activity panel

One panel, on the desktop and for the Node from any paired desktop, showing:

- what is running now, on which model, for whom;
- what is queued, by tier, with estimates;
- long jobs with progress, Pause, Resume and Cancel;
- paused work and why (battery, window, person, memory);
- per app: work done in the last 7 days, and whether it was moved down a tier (§3).

Metadata only: no prompts, audio or results. It reuses `dn-node`'s activity messages to show the Node's queue on a desktop. Its screens go to the Design System for review before any code.

## Options considered

| Option | Why not chosen |
|---|---|
| **In-process Rust scheduler on `dn-jobs` and the store (chosen)** | |
| External broker (Redis, RabbitMQ, NATS) | Another service to install, secure and keep running on a home computer, for a single-machine queue |
| First come, first served | Model swapping, starvation of the person and of small apps |
| One queue per model | Can't express "the person first" across models; memory still needs a global view |
| Let each backend queue on its own (llama.cpp slots, the whisper helper) | No fairness across apps, no tiers, no persistence, no honest estimates |

## Trade-offs

- **Interactive latency vs. throughput:** preferring the loaded model makes tier-2 requests for another model wait up to the swap limit.
- **Stopping tier-4 segments** for tier-1 work wastes at most one segment's compute.
- **Estimates can be wrong** when the person starts something big; they are re-computed as the queue changes, and marked `rough` until measured.

## Consequences

- `dn-jobs` gains the queue: work items, tiers, round robin per owner, memory checks, persisted long jobs and segments (`jobs_queue_` tables).
- `dn-inference` reports loaded models, their memory, and measured speeds; supports unload on idle.
- `dn-models`' fit estimator is used at run time, not only in the catalogue.
- The OML host (ADR-0030) and the audio renderer (ADR-0031) submit all their work here.
- The desktop and the Node gain the Activity panel.
- A power-source check per platform (macOS IOKit, Windows power status, Linux `/sys/class/power_supply`), without new dependencies where the standard library or existing crates suffice.

## Decisions for the owner

- **O1.** Tier order and per-app raising (§3).
- **O2.** The default long-job window: when idle only, or also a night window (for example 01:00–06:00) even if the computer is in use. Leaning: idle or night, whichever comes first.
- **O3.** Default per-app limits (§5). Leaning: as listed.

## Action items (to be filed as issues after the owner's review)

1. Owner decisions O1 to O3.
2. Work items, tiers and round robin in `dn-jobs`, with tests for starvation and fairness.
3. Memory-aware admission and grouping by model, using the fit estimator and `dn-inference`'s loaded models.
4. Persisted long jobs and segments, resume after restart, pause and cancel.
5. Wait estimates from measured speeds.
6. Battery and window pausing per platform.
7. Design System review, then the Activity panel.
