# ADR-0032: The inference queue on the Node: one in-process scheduler for the person, paired apps and long jobs

**Status:** Accepted (owner, 2026-12-18) · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0003](0003-inference-layer.md), [ADR-0013](0013-plugin-api.md) (§2, jobs), [ADR-0014](0014-demios-node.md), [ADR-0025](0025-node-is-a-role.md), [ADR-0026](0026-voice.md) · **Relates to:** [ADR-0030](0030-open-model-link-host.md), [ADR-0031](0031-audio-artifacts.md)

This is a design. No product code changes with it. The owner decided O1 to O3 on 2026-12-18 (Decisions for the owner). The Activity panel and the long-job question go to the Design System before any code.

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
- **Pause-all** (ADR-0013 §2: nothing starts) stops tiers 3 and 4. **Quiet hours** stop tier 3. A tier-4 job runs only when the person said it may (§6, O2). Tiers 1 and 2 are a person waiting, and still run.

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
| **4** | Long jobs | Book and podcast renders, an app's long-render job; only when the person chose to run it (§6, O2) |

- **A higher tier goes first** when both are ready. Between segments of a tier-1 long render, tier-2 items may run, so an app with someone waiting is not held for a whole chapter.
- **Remote models** (a cloud provider an app or the person uses) skip the memory checks of §4 but keep tiers, fair turns and limits.
- **Preemption:** Work already running is not interrupted for a higher tier, except a tier-4 segment, which may be stopped and re-queued (it loses at most one segment's work).
- **An app's `interactive` hint is checked.** An app that marks most of its work interactive while no response is read promptly is moved to tier 3 for a while, and the Activity panel says so.
- **The order is a setting (O1, decided).** The order above is the default. The person can change the order of the tiers in Settings, for example to put their own background work before paired apps, and can also raise or lower a single app. The Activity panel shows the order in use.

### 4. Memory-aware scheduling and grouping by model

- **Know what fits.** Before starting an item, the scheduler checks that its model is loaded, or that loading it fits in free memory (from the fit estimator and the loaded models), counting models that must stay loaded for tier-1 use (for example the chat model the person has open).
- **Prefer the loaded model.** Within a tier, items for a model that is already loaded go first, so models are not swapped back and forth. A swap happens when the waiting items for another model are older than a limit (for example 30 seconds in tier 2) or more urgent.
- **One after another on a loaded model.** Items for the same model run back to back without unloading between them. Today's llama.cpp backend has one live context plus a cache of saved states, not parallel decoding; real batching is a later change to `dn-inference`.
- **Caches are per owner.** Saved states and KV-cache reuse are keyed by owner (the person, an add-on, or an app's grant), as LoRA sequences already are by adapter, so one owner's prompts can't be inferred from another's response times (OML §6.7). A test checks that one grant never reuses another's state.
- **Never start what won't fit.** An item whose model can't be loaded now, even after unloading idle models, waits, with the wait included in its estimate. If the estimated wait is longer than an app's `OML-Max-Wait`, the app gets `queue_busy` at once, with position and estimate (OML §5.1). `model_unavailable` is used only while bound models can't run for now (memory, host paused); a model that can never run here is never offered or bound (OML §3.5).
- **Unload idle models** after a time the person can set, so memory comes back to the rest of the computer.

### 5. Fair turns and per-app limits

- **Within a tier, apps take turns** (round robin across owners; within an owner, first come first served). One app with a thousand segments queued does not stop another app's single request.
- **Per-app limits** come from the grant (OML §5.4), with these defaults on the approval screen (O3, decided): 30 requests a minute, 2 at once, 3 queued jobs, 2,000 segments and 12 hours per job, long jobs only when the person chooses (§6), not on battery. The person can change them per app.
- **Over a limit,** the request is refused at once with `rate_limited` or `queue_full` and a time to retry. Nothing is queued silently beyond the limit.

### 6. Long jobs: saved segments, pause and resume

- A long job is a list of segments, each a work item in tier 4 (or tier 1 when the person waits).
- **The person is asked before every long job starts (O2, decided).** Before any long job starts, Almend asks the person whether to run it **now**, **tonight** (in the night window, by default their quiet hours), or **when the computer is idle**. It asks every time, even when the queue is empty: the person may need the computer for something else afterwards and should not have to think about the limit. Nothing long runs in the background unasked.
  - For the person's own jobs, the question is part of starting the job.
  - For a paired app's long job, the host accepts the job and it waits, not running, until the person answers on the desktop. The app sees it as paused (§7). The app's grant limits which answers are offered: a grant without night or idle use offers only the choices it allows.
  - The answer applies to that one job. Asking again for every job is the owner's choice; no "always" answer is offered for now.
  - A job the person has not answered does not run. It waits until the person answers or cancels it, or the app cancels it.
- **A segment's result is saved before it is marked done.** After a crash or restart, the job resumes with the first segment not done. A done segment is never rendered again unless its input changed.
- **Pause and resume** by the person, by the app (for its own jobs), and automatically: on battery, outside the job's allowed window, or when tier-1 work needs the memory.
- **Cancel** stops queued segments at once and the running one as soon as the engine allows. Done segments are kept until deleted.

### 7. Honest wait estimates, cancel, and battery

- **Estimates** come from measured times on this machine: per model, tokens per second or real-time factor, plus load time when a swap is needed, summed over the items ahead in the order the scheduler will actually run them. Until a model has been measured, the estimate is marked `rough`; when there is no reasonable basis, there is no estimate (`null`), not a made-up one.
- **Positions and estimates are shown to each owner for its own work only**: the person sees everything; an app sees its own items (OML §5.3). Estimates shown to apps are rounded to 10 seconds (to 1 minute above 10 minutes), so they say less about when the person is busy (OML §6.7). Positions and `host_state` are left exact: an app needs them to show its own place in line, and they reveal no more than the rounded estimate.
- **Cancel** is always available: closing a request cancels it; jobs have a Cancel button and an API call.
- **On battery,** tier-4 work pauses (`paused: on_battery`) unless the person allowed it for that job or app. When power returns, it resumes on its own. On a desktop without a battery, this never applies.
- **Reasons map to OML's `paused_reason`:** battery → `on_battery`, waiting for the night or idle time the person chose → `scheduled`, paused by the person → `user`, memory or tier-1 work → `host_busy`. OML has no reason yet for "waiting for the person to choose when to run" (§6); that gap is raised on the specification. Until it is added, the host reports `user` for it, and the Activity panel shows the real reason.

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
- **Asking before every long job** adds a step each time, and an app's long job waits until the person answers. The owner chose this over a default window, so nothing heavy runs when the person did not expect it.

## Consequences

- New crate `dn-queue`: work items, tiers, round robin per owner, memory checks, persisted long jobs and segments (`queue_` tables), behind `ChatModel` and `InferenceBackend`.
- The paired channel gains a queue-snapshot message for the Activity panel.
- `dn-inference` gains a registry of loaded models with their memory and measured speeds, unload on idle, and per-owner keys for saved states.
- `dn-models`' fit estimator is used at run time, not only in the catalogue.
- The OML host (ADR-0030) and the audio renderer (ADR-0031) submit all their work here.
- The desktop and the Node gain the Activity panel.
- A power-source check per platform. `unsafe` is not allowed outside the pinned exceptions, so: Linux reads `/sys/class/power_supply`; macOS runs `pmset -g batt`; Windows uses a small maintained crate, proposed as a dependency for approval, or a pinned exception. No FFI is written in Almend's crates for this.

## Decisions for the owner

Decided by the owner on 2026-12-18:

- **O1. Tier order (§3):** the order in §3 is the default, and the person can change it in Settings. This is a setting, not only per-app raising.
- **O2. Long jobs (§6):** changed from the leaning (idle or night by default). Before any long job starts, the person is always asked: now, tonight, or when the computer is idle, even when the queue is empty. Nothing long runs in the background unasked. OML §5.4's `long_jobs_window` describes an app's allowed window, not a choice per job, and OML has no paused reason for a job waiting for the person's answer; both gaps are raised on the specification.
- **O3. Default per-app limits (§5):** as listed.

## Action items

1. ~~Owner decisions O1 to O3~~ (decided 2026-12-18).
2. Work items, tiers, round robin and the tier-order setting in `dn-queue`, with tests for starvation and fairness (#1130).
3. Memory-aware admission and grouping by model, using the fit estimator and `dn-inference`'s loaded models (#1131).
4. Persisted long jobs and segments, resume after restart, pause and cancel (#1132).
5. Ask the person before every long job starts (#1133).
6. Wait estimates from measured speeds (#1134).
7. Battery pausing, and running at night or when idle, per platform (#1135).
8. Design System review, then the Activity panel, the long-job question and the tier-order setting (#1136).
9. Raise on the OML specification that `long_jobs_window` can't express a choice per job, and that there is no paused reason for a job waiting for the person's answer ([open-model-link#29](https://github.com/mimshavandi/open-model-link/issues/29)).
