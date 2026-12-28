# ADR-0030: Almend as an Open Model Link host: other apps use the person's own models, with consent per app

**Status:** Accepted (owner, 2026-12-18) · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0003](0003-inference-layer.md), [ADR-0009](0009-security-baseline.md), [ADR-0010](0010-design-system.md), [ADR-0011](0011-model-sources.md), [ADR-0014](0014-almend-node.md), [ADR-0016](0016-almend-relay.md), [ADR-0025](0025-node-is-a-role.md), [ADR-0026](0026-voice.md) · **Relates to:** [ADR-0031](0031-audio-artifacts.md), [ADR-0032](0032-inference-queue.md)

This is a design. No product code changes with it. The owner decided O1 on 2026-12-17 and O2 to O4 on 2026-12-18, each as recommended, and accepted the ADR on 2026-12-18. The screens in §7 go to the Design System for review before any code.

## Context

People who run models on their own computer want to use them from other apps: a phone app that reads stories aloud, a writing tool on a laptop. Today each runtime offers its own way in, usually an OpenAI-compatible HTTP port on localhost, with no pairing, no per-app consent and nothing that works from a phone away from the desk.

The owner decided (2026-12-17) to define an open, vendor-neutral protocol for this, **Open Model Link** (OML), published at [github.com/mimshavandi/open-model-link](https://github.com/mimshavandi/open-model-link) under Apache-2.0, and to make Almend its first host. The first app will be the owner's own on-device voice app (audiobooks, podcasts, stories, songs), but the protocol is general.

The specification is the contract; this ADR decides how Almend implements the host side, and what stays Almend's own business. It does not repeat the specification; section references below (OML §n) point to its `spec/` files.

## Decision

### 1. What Almend implements

- **Roles.** Almend is an OML **host** (OML §0.2). It does not implement the app side.
- **Profiles** (OML §7): Core, Chat and Audio first; Jobs with the audio artifacts of [ADR-0031](0031-audio-artifacts.md); Media later.
- **Which models.** Only models already in Almend: local models from the catalogue (ADR-0011, ADR-0026 §2.4) and, if the person allows it per app, cloud models they configured with their own key (OML `allow_remote`). An app never causes a download (OML §3.6): `capability_missing` carries Almend's existing `almend://models/add` link (`dn-models`), which gains a `capability` parameter that filters the catalogue to that capability.
- **Fit** for chat and embedding models comes from `dn-models`' existing fit estimator, so the numbers an app sees are the ones the person sees in the catalogue. That estimator covers GGUF only; fit and measured speed (`realtime_factor`) for speech models (ggml, ONNX) are **new work** (Action items).
- **Every request goes through the inference queue** of [ADR-0032](0032-inference-queue.md), which also gives the queue feedback, limits and jobs that OML §5 requires.

### 2. App grants are not devices

The specification requires that a paired app never joins the person's device group (OML §1.5). In Almend that means:

- **A separate key and store.** The OML host has its own endpoint key in `dn-secrets`, not the Node's or a device's key. Grants live in their own tables (prefix `oml_`) in a new crate, `dn-oml`, which `dn-store` migrates like every other crate.
- **Nothing from the group.** An app's requests reach only `dn-inference` (through the queue) and the voice engines. They never reach `dn-agent`, `dn-memory`, `dn-knowledge`, `dn-tools`, `dn-connect`, `dn-sync`, chats or connected-service data. The agent runtime (ADR-0020) is not on this path at all; tool calls are returned to the app.
- **No group key, no sync, no Relay mailbox.** Revoking an app (OML §1.6) touches no device-group state: no key rotation, nothing in the membership chain.
- **Content is not kept** beyond OML §6.5: not in chats, memory or logs. The activity view (§7) keeps metadata only.

### 3. Where the host runs

- **On the desktop, while Almend runs.** Any desktop can be a host for apps on the same network, using its own models.
- **On the Node,** so apps keep working while the desktop app is closed or the person is away ([ADR-0025](0025-node-is-a-role.md)). A Node host serves the Node's models.
- One person may have both. Each is a separate OML host with its own endpoint key; an app pairs with the one the person chooses. **A desktop that holds the Node role runs one OML host**, the Node's.
- **Moving the Node** (ADR-0025 §4): OML keys and grants are not part of the device group (§2), so they don't move. Apps paired with the old Node must pair again with the new one, and the move screen says so, listing them.
- **"Delete all"** (ADR-0014 §8) deletes the OML key, grants, job results and cloned voices on that runtime.
- **Job results kept for apps:** 7 days after a job ends (OML §5.2.4 requires at least 24 hours), announced in `GET /oml/v0/host`. Storage housekeeping (ADR-0027) does not clear them before then.

**O1, decided by the owner, 2026-12-17:** same-network OML pairing is free for every user, on the desktop, with or without the Node. It needs no Almend server. This is an exception, for same-network app pairing only, to ADR-0014 §9a (multi-device use needs a licence) and ADR-0026 §9 (voice for the phone needs a paid licence); both now carry a note pointing here. Everything else in them is unchanged: the Node remains what ADR-0025 §9 says it is, and away-from-home access is O2.

### 4. Transport: iroh, with a direct path that needs nothing else

OML runs over **iroh** (QUIC, endpoints dialled by public key; `iroh` and `iroh-relay` are MIT OR Apache-2.0, read from their `Cargo.toml` and licence files on 2026-12-17). For Almend:

- **Same network, direct, nothing else involved.** Relays and outside address lookup are off by default. The pairing offer carries the computer's local addresses; mDNS finds it again after an address changes (a setting, on by default on networks the person marks as home, as OML §2.3 allows).
- **No router ports.** iroh's port mapping (UPnP, NAT-PMP, PCP) is built in by default; Almend builds iroh with that feature off, as ADR-0014 §4a requires for the Node.
- **No outside lookup.** Almend does not publish its endpoint id or addresses to n0's public DNS/pkarr service or a DHT (OML §2.5).
- **No 0-RTT** application data is accepted (OML §2.1).
- **Local addresses only while no relay is set.** The endpoint binds only to local-network addresses (RFC 1918, IPv6 unique-local and link-local), as ADR-0014 §4a requires of the Node; iroh's default is to bind all interfaces, so this is set explicitly.
- **No public relays by default.** iroh's default is a set of public relays run by its developers. Almend does not use them, and they are not a choice in Settings in the first release (O3, §5).

**Why iroh and not the transport ADR-0014 chose for devices.** ADR-0014 §2 uses TLS 1.3 with pinned keys over TCP for the device group, and that stays. OML is a separate protocol for other people's apps: hole punching and streaming through a relay are what make it work from a phone away from home, and iroh gives both with keys as addresses. It is a new dependency (Dependencies, below).

| Option | Same network without servers | Away from home | Who must install what | Notes |
|---|---|---|---|---|
| **iroh (chosen)** | Yes | Hole punching first; relay only when it fails; relays are self-hostable (`iroh-relay`) | Nothing beyond the two apps | Keys are addresses, as in ADR-0014; QUIC streams per request; open licence |
| Tailscale (or any VPN/overlay) | Yes | Yes, through its coordination server and DERP relays | The person installs and signs in to Tailscale on every device | Accounts and a third-party coordination service; apps can't assume it; ADR-0014 §4a already lets a person open a path through a VPN they run |
| Home network only (plain local connection) | Yes | No | Nothing | Simplest; fails the main case of a phone away from home |

### 5. Away from home: a streaming relay next to the existing Relay

The existing Relay (ADR-0016) is store-and-forward by design, and too slow for streaming (ADR-0014 §4a). OML away from home needs live QUIC traffic for **every** request it carries: streamed chat, embeddings, audio and images alike. OML is a general way to use a home computer's models from a phone or laptop, whose own capacity to run large models is limited; audio is one capability among several, not the main one. So:

- **A new service, the streaming relay,** runs `iroh-relay` (reused, not written) next to the Relay. It forwards encrypted QUIC packets and stores nothing. ADR-0016 is unchanged: the Relay stays store-and-forward and never carries OML.
- **What it can see** (OML §2.4): endpoint ids, both sides' network addresses, timing and volume. Settings and the pairing screen say so in those words. When it is on, it sees this **at home too**: iroh keeps a connection to its relay and may send a connection's first packets through it (OML §2.1).
- **Same rules as the Relay** (ADR-0016 §3, §6): network addresses are held in memory only, for rate limits, as a daily-salted hash; they are never logged or stored.
- **Departure from ADR-0014 §4a, for the OML endpoint only.** With a relay set, hole punching means the OML endpoint accepts QUIC from internet addresses: a fourth route besides direct, Relay and a path the person opens. What it exposes: anyone can complete a QUIC handshake with the endpoint; only granted or pairing endpoint ids get an answer, and every other connection is closed at once (OML §2.6). The device group's transport is unchanged. **O4, decided by the owner, 2026-12-18: approved** as an amendment to ADR-0014 §4a, for the OML endpoint only. The endpoint accepts internet connections only while a relay is set, and `dn-oml` gets a security review before release (action item 8).
- **The person can run their own** (`iroh-relay` is a small server), and can choose it in Settings, as with the Relay (ADR-0016 §7).
- **Without a relay,** a paired app away from home can't reach the host. It learns at home that no relay is set (`GET /oml/v0/host` has none); away from home it sees only a connection failure. Nothing quietly changes route.
- The relay used is in the pairing offer (`r`) and in `GET /oml/v0/host`. Whether OML should standardise relay discovery is open in the specification (OML Q1); Almend follows whatever it decides.

**O2, decided by the owner, 2026-12-18:**
- **Away-from-home access through the Almend-run streaming relay is paid.** Access is limited **on the hosted relay server only** (for example `iroh-relay`'s access control by endpoint id, fed by the licence service), with no licence check in the public code: the Relay stays ungated in code (ADR-0016 §7, ADR-0025 §9).
- **Same-network use and a person's own relay stay free.**
- **Almend's own phone app uses the streaming relay too**, for all its traffic to the host: chat, embeddings, audio and images. Until now it reached the host away from home only through the Relay, with audio as clips (ADR-0026 §4.6). The phone-side change is designed with the phone work (action item 11).
- The relay carries whatever an OML request carries; nothing in it is specific to audio.
- Prices and plans are not part of this ADR and never go into the OML specification.

**O3, decided by the owner, 2026-12-18: no iroh public relays in the first release.** Settings offers the Almend-run streaming relay and the person's own relay only; iroh's public relays (run by iroh's developers) are not a choice. One operator less to explain.

### 6. Pairing and grants in Almend

- **Pairing** follows OML §1: Settings › Paired apps › Pair an app shows the QR code and the offer text to paste, then the check phrase, then the approval screen (§7). Almend never opens another app through a link to pair (OML §1.2).
- **Matching models** are those in the catalogue or configured providers that meet the manifest's constraints; `too_large` ones are never offered (OML §3.5).
- **Defaults on the approval screen:** only models on this computer; the per-app limits of ADR-0032 §5; long jobs only when idle and not on battery; no grant expiry.
- **Widening** (OML §3.4) shows a notice in Almend and a badge on Settings › Paired apps; nothing is approved from a notification alone.
- **Voice-clone consent** is decided for Almend in [ADR-0031](0031-audio-artifacts.md) §5 (own voice only in the first release, O2), whatever the specification ends up requiring (OML Q3).

### 7. Settings › Paired apps (screens to the Design System first)

One page, listed per app install, using the Design System's components (ADR-0010). Each app row opens a detail view with:

- **Who:** declared name and developer, labelled "Declared by the app, not verified"; a device label the person may type at approval (manifests carry none); when it was paired.
- **Permissions:** each approved capability, the models bound to it (change, add, remove), and whether a model runs elsewhere; "Ask again" requests pending from a widened manifest.
- **Limits:** the per-app limits of OML §5.4 and ADR-0032 §5, editable.
- **Activity:** last connected, route (direct or through which relay), requests and jobs in the last 7 days, by capability and model; running and queued jobs with Pause, Resume and Cancel. Metadata only, never content.
- **Revoke:** one button, with a confirmation that says what goes: open connections, queued and running work, results and cloned voices on this computer. It can't reach what the app already received.

The screens and their wording go to the Design System for review (as in ADR-0026 §11) before any code.

### 8. Security

OML §6 is the threat model for the protocol. For Almend, in addition:

- **The trust boundary is the new crate.** `dn-oml` depends on `dn-inference`, `dn-models`, the queue, the voice engines, `dn-store` and `dn-secrets` (its tables and key), and `dn-providers` for cloud models an app is allowed (`allow_remote`). A test checks that it has no dependency on `dn-agent`, `dn-memory`, `dn-knowledge`, `dn-tools`, `dn-connect` or `dn-sync`.
- **Caches are per owner** (OML §6.7). Today `dn-inference`'s llama.cpp saved-sequence cache reuses whichever saved state shares the longest prefix, whoever asked. Before OML ships, slot and KV-cache reuse is keyed by owner (the person, an add-on, or a grant), as LoRA sequences already are by adapter, with a test that one grant never hits another's cache ([ADR-0032](0032-inference-queue.md) §4).
- **Every request is checked against the grant** in one function, at the boundary, with tests per capability type.
- **Prompt injection** in an app's input can steer the model's text, but the model running for an app has no tools and no data of the person (OML §6.5), so there is nothing for it to reach.
- **Resource abuse** is bounded by the queue's per-app limits and fair turns (ADR-0032).
- **A security review** of the `dn-oml` implementation is required before release, as for the Node (the security review in ADR-0014 §6a).

## Options considered

| Option | Why not chosen |
|---|---|
| **OML host in Almend over iroh (chosen)** | |
| An OpenAI-compatible localhost port only | No pairing, no per-app consent, no phone away from home; any local process could use it |
| Pair apps as devices in the device group | Gives apps far more than they need (sync, chats, memory); revocation would rotate the group key |
| Reuse the store-and-forward Relay for remote access | Store-and-forward by design; too slow for streaming audio and chat (ADR-0014 §4a) |
| Almend-only protocol | Each app would need a separate integration for every runtime; no reason for other runtimes to adopt it |

## Trade-offs

- **A second transport in the codebase** (iroh beside rustls-over-TCP for the device group). It is the cost of hole punching and a streaming relay; the device group's transport stays as decided.
- **Another service to run** for away-from-home access. It stores nothing, and a person can run their own.
- **The relay sees metadata** whenever it is on, at home too (§5). The screens say so; with no relay set, nothing outside the network is involved.
- **Being the first host** means Almend's choices shape the draft. The specification is kept free of Almend's business terms, and its governance says how that is kept separate.

## Consequences

- New crate `dn-oml`: host endpoint, pairing, grants (`oml_` tables), the API of OML §4, and the boundary checks.
- `dn-models`: matching manifest constraints to models, reusing the fit estimator.
- The desktop app: Settings › Paired apps (§7), and a `capability` parameter on the existing `almend://models/add` link.
- The Node: the same host, started with the Node role.
- A new service: the streaming relay (`iroh-relay`), with its own deployment and privacy-policy section, to be written now that O2 is decided.
- New dependencies (Dependencies, below), each recorded in `docs/dependencies.md` when added.

## Dependencies this needs (each approved before use)

- **`iroh` 1.7, approved by the owner on 2026-12-18:** `default-features = false, features = ["tls-aws-lc-rs"]`. This leaves out `portmapper`, puts no `ring` in the tree, and runs TLS on the workspace's `aws-lc-rs`. It uses the `Minimal` preset (never `N0`, which adds public relays and outside lookup) and `bind_addr` on local addresses only. It needs Rust 1.91, approved with it; the binary grows by about 10 MB. It is added when `dn-oml`'s endpoint work starts, with a test that fails if `ring` or the n0 presets come back.
- **`iroh-mdns-address-lookup` 0.6 (MIT OR Apache-2.0), approved with it,** for local discovery.
- **`iroh-relay` (MIT OR Apache-2.0), server side, for the streaming relay: not yet approved.** It is put to the owner when the relay deployment comes up (action item 7).
- A QR encoder, if the one ADR-0014 brings in isn't there yet.

## Decisions for the owner

- **O1. Decided by the owner, 2026-12-17:** same-network OML pairing is free for every user; an exception to ADR-0014 §9a and ADR-0026 §9 for same-network app pairing only (§3).
- **O2. Decided by the owner, 2026-12-18:** the Almend-run streaming relay is paid away from home, limited on the hosted server only; same-network use and a person's own relay stay free; Almend's phone app uses it too (§5).
- **O3. Decided by the owner, 2026-12-18:** no iroh public relays in the first release (§5).
- **O4. Decided by the owner, 2026-12-18:** approved; internet connections only while a relay is set, for OML only, with a security review before release (§5).

## Action items (to be filed as issues after the owner's review)

1. Owner decisions O1 to O4: all decided (O1 on 2026-12-17, O2 to O4 on 2026-12-18).
2. Design System review of Settings › Paired apps and the pairing screens (§7).
3. `dn-oml`: host endpoint on iroh with portmapping, outside lookup and public relays off; pairing; grants; boundary checks with the dependency test.
4. Manifest matching and fit in `dn-models`.
5. The OML API: Core, Chat and Audio profiles, on the queue of ADR-0032.
6. The `capability` parameter on `almend://models/add` and the catalogue filter.
7. Streaming relay deployment, with access limited on the hosted server (O2); privacy-policy section for the owner.
8. Security review of `dn-oml` before release, including the internet-facing endpoint approved in O4.
9. Fit and measured speed for speech models in `dn-models`.
10. Per-owner cache keys in `dn-inference` (§8).
11. Almend's phone app on the streaming relay for all its traffic to the host (O2), with amendment notes to ADR-0019 and ADR-0026 §4.6 when that work is designed.
