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

- **One scheduler in the engine,** in a new sibling crate, `dn-queue`, used by the desktop app and the Node alike. Not inside `dn-jobs`: `dn-tools` and `dn-addons` depend on `dn-jobs`, and would otherwise pull in `dn-inference` and llama.cpp.
- **Behind the existing traits.** The queue wraps `ChatModel` and `InferenceBackend`, so `dn-agent` and other callers don't change.
- **No external broker.** No Redis, RabbitMQ or similar: nothing to install, secure or keep running.
- **Persisted in the local store.** Long jobs, their segments and their state live in `dn-queue`'s own tables (prefixed `queue_`), run by `dn-store`'s migrations. Short requests live in memory only; if the process ends, they fail and the caller is told.
- **Built on what exists:** `dn-plugin-api`'s cancel tokens, `dn-jobs`' pause-all and quiet hours; `dn-models`' fit estimator for memory. `dn-inference` has no registry of loaded models yet; it gains one (Consequences).
- **Pause-all** (ADR-0013 §2: nothing starts) stops tiers 3 and 4. **Quiet hours** stop tier 3, and stop tier 4 too unless the long-job window (O2) covers them. Tiers 1 and 2 are a person waiting, and still run.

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
| **4** | Long jobs | Book and podcast renders, an app's long-render job; by default only in the long-job window (O2) |

- **A higher tier goes first** when both are ready. Between segments of a tier-1 long render, tier-2 items may run, so an app with someone waiting is not held for a whole chapter.
- **Remote models** (a cloud provider an app or the person uses) skip the memory checks of §4 but keep tiers, fair turns and limits.
- **Preemption:** Work already running is not interrupted for a higher tier, except a tier-4 segment, which may be stopped and re-queued (it loses at most one segment's work).
- **An app's `interactive` hint is checked.** An app that marks most of its work interactive while no response is read promptly is moved to tier 3 for a while, and the Activity panel says so.
- **Decision for the owner (O1):** whether a paired app with someone waiting (tier 2) can ever come before the person's own background work, and whether the person can raise one app above the others. Leaning: tiers as above; per-app raising later if asked for.

### 4. Memory-aware scheduling and grouping by model

- **Know what fits.** Before starting an item, the scheduler checks that its model is loaded, or that loading it fits in free memory (from the fit estimator and the loaded models), counting models that must stay loaded for tier-1 use (for example the chat model the person has open).
- **Prefer the loaded model.** Within a tier, items for a model that is already loaded go first, so models are not swapped back and forth. A swap happens when the waiting items for another model are older than a limit (for example 30 seconds in tier 2) or more urgent.
- **One after another on a loaded model.** Items for the same model run back to back without unloading between them. Today's llama.cpp backend has one live context plus a cache of saved states, not parallel decoding; real batching is a later change to `dn-inference`.
- **Caches are per owner.** Saved states and KV-cache reuse are keyed by owner (the person, an add-on, or an app's grant), as LoRA sequences already are by adapter, so one owner's prompts can't be inferred from another's response times (OML §6.7). A test checks that one grant never reuses another's state.
- **Never start what won't fit.** An item whose model can't be loaded now, even after unloading idle models, waits, with the wait included in its estimate. If the estimated wait is longer than an app's `OML-Max-Wait`, the app gets `queue_busy` at once, with position and estimate (OML §5.1). `model_unavailable` is used only while bound models can't run for now (memory, host paused); a model that can never run here is never offered or bound (OML §3.5).
- **Unload idle models** after a time the person can set, so memory comes back to the rest of the computer.

### 5. Fair turns and per-app limits

- **Within a tier, apps take turns** (round robin across owners; within an owner, first come first served). One app with a thousand segments queued does not stop another app's single request.
- **Per-app limits** come from the grant (OML §5.4), with these defaults on the approval screen: 30 requests a minute, 2 at once, 3 queued jobs, 2,000 segments and 12 hours per job, long jobs in the default window (O2), not on battery. The person can change them per app.
- **Over a limit,** the request is refused at once with `rate_limited` or `queue_full` and a time to retry. Nothing is queued silently beyond the limit.

### 6. Long jobs: saved segments, pause and resume

- A long job is a list of segments, each a work item in tier 4 (or tier 1 when the person waits).
- **A segment's result is saved before it is marked done.** After a crash or restart, the job resumes with the first segment not done. A done segment is never rendered again unless its input changed.
- **Pause and resume** by the person, by the app (for its own jobs), and automatically: on battery, outside the job's allowed window, or when tier-1 work needs the memory.
- **Cancel** stops queued segments at once and the running one as soon as the engine allows. Done segments are kept until deleted.

### 7. Honest wait estimates, cancel, and battery

- **Estimates** come from measured times on this machine: per model, tokens per second or real-time factor, plus load time when a swap is needed, summed over the items ahead in the order the scheduler will actually run them. Until a model has been measured, the estimate is marked `rough`; when there is no reasonable basis, there is no estimate (`null`), not a made-up one.
- **Positions and estimates are shown to each owner for its own work only**: the person sees everything; an app sees its own items (OML §5.3). Estimates shown to apps are rounded to 10 seconds (to 1 minute above 10 minutes), so they say less about when the person is busy (OML §6.7). Positions and `host_state` are left exact: an app needs them to show its own place in line, and they reveal no more than the rounded estimate.
- **Cancel** is always available: closing a request cancels it; jobs have a Cancel button and an API call.
- **On battery,** tier-4 work pauses (`paused: on_battery`) unless the person allowed it for that job or app. When power returns, it resumes on its own. On a desktop without a battery, this never applies.
- **Reasons map to OML's `paused_reason`:** battery → `on_battery`, outside the window → `scheduled`, the person → `user`, memory or tier-1 work → `host_busy`.

### 8. Activity panel

One panel, on the desktop and for the Node from any paired desktop, showing:

- what is running now, on which model, for whom;
- what is queued, by tier, with estimates;
- long jobs with progress, Pause, Resume and Cancel;
- paused work and why (battery, window, person, memory);
- per app: work done in the last 7 days, and whether it was moved down a tier (§3).

Metadata only: no prompts, audio or results. The Node's queue reaches a desktop through a new message on the paired channel (a queue snapshot, a protocol minor version); `dn-node`'s existing activity messages carry tool-call rows and are not reused for this. Its screens go to the Design System for review before any code.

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

- New crate `dn-queue`: work items, tiers, round robin per owner, memory checks, persisted long jobs and segments (`queue_` tables), behind `ChatModel` and `InferenceBackend`.
- The paired channel gains a queue-snapshot message for the Activity panel.
- `dn-inference` gains a registry of loaded models with their memory and measured speeds, unload on idle, and per-owner keys for saved states.
- `dn-models`' fit estimator is used at run time, not only in the catalogue.
- The OML host (ADR-0030) and the audio renderer (ADR-0031) submit all their work here.
- The desktop and the Node gain the Activity panel.
- A power-source check per platform. `unsafe` is not allowed outside the pinned exceptions, so: Linux reads `/sys/class/power_supply`; macOS runs `pmset -g batt`; Windows uses a small maintained crate, proposed as a dependency for approval, or a pinned exception. No FFI is written in Almend's crates for this.

## Decisions for the owner

- **O1.** Tier order and per-app raising (§3).
- **O2.** The default long-job window: when idle only, or also a night window (for example the person's quiet hours, or 01:00–06:00) even if the computer is in use. Leaning: idle or night, whichever comes first. Until decided, the default is idle only. OML §5.4's `long_jobs_window` can't express "idle or a time window" yet; that gap is to be raised on the specification (Action items).
- **O3.** Default per-app limits (§5). Leaning: as listed.

## Action items (to be filed as issues after the owner's review)

1. Owner decisions O1 to O3.
2. Work items, tiers and round robin in `dn-queue`, with tests for starvation and fairness.
3. Memory-aware admission and grouping by model, using the fit estimator and `dn-inference`'s loaded models.
4. Persisted long jobs and segments, resume after restart, pause and cancel.
5. Wait estimates from measured speeds.
6. Battery and window pausing per platform.
7. Design System review, then the Activity panel.
8. Propose to the OML specification a `long_jobs_window` that can say "idle or a time window".
