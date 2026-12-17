# ADR-0030: Almend as an Open Model Link host: other apps use the person's own models, with consent per app

**Status:** Proposed · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0003](0003-inference-layer.md), [ADR-0009](0009-security-baseline.md), [ADR-0010](0010-design-system.md), [ADR-0011](0011-model-sources.md), [ADR-0014](0014-demios-node.md), [ADR-0016](0016-demios-relay.md), [ADR-0025](0025-node-is-a-role.md), [ADR-0026](0026-voice.md) · **Relates to:** [ADR-0031](0031-audio-artifacts.md), [ADR-0032](0032-inference-queue.md)

This is a design. No product code changes with it. The decisions marked **Decision for the owner** are open. The screens in §7 go to the Design System for review before any code.

## Context

People who run models on their own computer want to use them from other apps: a phone app that reads stories aloud, a writing tool on a laptop. Today each runtime offers its own way in, usually an OpenAI-compatible HTTP port on localhost, with no pairing, no per-app consent and nothing that works from a phone away from the desk.

The owner decided (2026-12-17) to define an open, vendor-neutral protocol for this, **Open Model Link** (OML), published at [github.com/mimshavandi/open-model-link](https://github.com/mimshavandi/open-model-link) under Apache-2.0, and to make Almend its first host. The first app will be the owner's own on-device voice app (audiobooks, podcasts, stories, songs), but the protocol is general.

The specification is the contract; this ADR decides how Almend implements the host side, and what stays Almend's own business. It does not repeat the specification; section references below (OML §n) point to its `spec/` files.

## Decision

### 1. What Almend implements

- **Roles.** Almend is an OML **host** (OML §0.2). It does not implement the app side.
- **Profiles** (OML §7): Core, Chat and Audio first; Jobs with the audio artifacts of [ADR-0031](0031-audio-artifacts.md); Media later.
- **Which models.** Only models already in Almend: local models from the catalogue (ADR-0011, ADR-0026 §2.4) and, if the person allows it per app, cloud models they configured with their own key (OML `allow_remote`). An app never causes a download (OML §3.6): `capability_missing` carries an `almend://models/add?capability=…` link that opens the catalogue filtered to that capability.
- **Fit** comes from `dn-models`' existing fit estimator, so the numbers an app sees are the ones the person sees in the catalogue.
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
- One person may have both. Each is a separate OML host with its own endpoint key; an app pairs with the one the person chooses.

**Decision for the owner (O1):** same-network OML on the desktop for every user, with or without the Node. The leaning is yes: it needs no Almend server and costs Almend nothing to run. The Node remains what ADR-0025 §9 says it is.

### 4. Transport: iroh, with a direct path that needs nothing else

OML runs over **iroh** (QUIC, endpoints dialled by public key; `iroh` and `iroh-relay` are MIT OR Apache-2.0, read from their `Cargo.toml` and licence files on 2026-12-17). For Almend:

- **Same network, direct, nothing else involved.** Relays and outside address lookup are off by default. The pairing offer carries the computer's local addresses; mDNS finds it again after an address changes (a setting, on by default on networks the person marks as home, as OML §2.3 allows).
- **No router ports.** iroh's port mapping (UPnP, NAT-PMP, PCP) is built in by default; Almend builds iroh with that feature off, as ADR-0014 §4a requires for the Node.
- **No outside lookup.** Almend does not publish its endpoint id or addresses to n0's public DNS/pkarr service or a DHT (OML §2.5).
- **No 0-RTT** application data is accepted (OML §2.1).
- **No public relays by default.** iroh's default is a set of public relays run by its developers. Almend does not use them unless the person chooses one in Settings; see §5 for away from home.

**Why iroh and not the transport ADR-0014 chose for devices.** ADR-0014 §2 uses TLS 1.3 with pinned keys over TCP for the device group, and that stays. OML is a separate protocol for other people's apps: hole punching and streaming through a relay are what make it work from a phone away from home, and iroh gives both with keys as addresses. It is a new dependency (§9).

| Option | Same network without servers | Away from home | Who must install what | Notes |
|---|---|---|---|---|
| **iroh (chosen)** | Yes | Hole punching first; relay only when it fails; relays are self-hostable (`iroh-relay`) | Nothing beyond the two apps | Keys are addresses, as in ADR-0014; QUIC streams per request; open licence |
| Tailscale (or any VPN/overlay) | Yes | Yes, through its coordination server and DERP relays | The person installs and signs in to Tailscale on every device | Accounts and a third-party coordination service; apps can't assume it; ADR-0014 §4a already lets a person open a path through a VPN they run |
| Home network only (plain local connection) | Yes | No | Nothing | Simplest; fails the main case of a phone away from home |

### 5. Away from home: a streaming relay next to the existing Relay

The existing Relay (ADR-0016) is store-and-forward on purpose, and refuses streaming. OML away from home needs live QUIC traffic, for example audio. So:

- **A new service, the streaming relay,** runs `iroh-relay` (reused, not written) next to the Relay. It forwards encrypted QUIC packets and stores nothing. ADR-0016 is unchanged: the Relay stays store-and-forward and never carries OML.
- **What it can see** (OML §2.4): endpoint ids, both sides' network addresses, timing and volume. Settings and the pairing screen say so in those words.
- **The person can run their own** (`iroh-relay` is a small server), and can choose it in Settings, as with the Relay (ADR-0016 §7).
- **Without a relay,** a paired app away from home can't reach the host, and the app is told so in the API (`host_state`, connection failure). Nothing quietly changes route.
- The relay used is in the pairing offer (`r`) and in `GET /oml/v0/host`. Whether OML should standardise relay discovery is open in the specification (OML Q1); Almend follows whatever it decides.

**Decision for the owner (O2):** who may use the Almend-run streaming relay. The leaning is that away-from-home access through it is a paid feature, while same-network use and a person's own relay are not. Prices and plans are not part of this ADR and never go into the OML specification.

**Decision for the owner (O3):** whether a person may pick iroh's public relays (run by iroh's developers) in Settings as a third choice, with the same disclosure. The leaning is no for the first release: one operator less to explain.

### 6. Pairing and grants in Almend

- **Pairing** follows OML §1: Settings › Paired apps › Pair an app shows the QR code and the offer text to paste, then the check phrase, then the approval screen (§7). Almend never opens another app through a link to pair (OML §1.2).
- **Matching models** are those in the catalogue or configured providers that meet the manifest's constraints; `too_large` ones are never offered (OML §3.5).
- **Defaults on the approval screen:** only models on this computer; the per-app limits of ADR-0032 §5; long jobs only when idle and not on battery; no grant expiry.
- **Widening** (OML §3.4) shows a notice in Almend and a badge on Settings › Paired apps; nothing is approved from a notification alone.
- **Voice-clone consent** is decided for Almend in [ADR-0031](0031-audio-artifacts.md) §5, whatever the specification ends up requiring (OML Q3).

### 7. Settings › Paired apps (screens to the Design System first)

One page, listed per app install, using the Design System's components (ADR-0010). Each app row opens a detail view with:

- **Who:** declared name and developer, labelled "Declared by the app, not verified"; the device it runs on as the app declared it; when it was paired.
- **Permissions:** each approved capability, the models bound to it (change, add, remove), and whether a model runs elsewhere; "Ask again" requests pending from a widened manifest.
- **Limits:** the per-app limits of OML §5.4 and ADR-0032 §5, editable.
- **Activity:** last connected, route (direct or through which relay), requests and jobs in the last 7 days, by capability and model; running and queued jobs with Pause, Resume and Cancel. Metadata only, never content.
- **Revoke:** one button, with a confirmation that says what goes: open connections, queued and running work, results and cloned voices on this computer. It can't reach what the app already received.

The screens and their wording go to the Design System for review (as in ADR-0026 §11) before any code.

### 8. Security

OML §6 is the threat model for the protocol. For Almend, in addition:

- **The trust boundary is the new crate.** `dn-oml` depends on `dn-inference`, `dn-models`, the queue and the voice engines only. A test checks that it has no dependency on the agent, memory, knowledge, tools, connect or sync crates.
- **Every request is checked against the grant** in one function, at the boundary, with tests per capability type.
- **Prompt injection** in an app's input can steer the model's text, but the model running for an app has no tools and no data of the person (OML §6.5), so there is nothing for it to reach.
- **Resource abuse** is bounded by the queue's per-app limits and fair turns (ADR-0032).
- **A security review** of the `dn-oml` implementation is required before release, as for the Node (ADR-0014 §10).

## Options considered

| Option | Why not chosen |
|---|---|
| **OML host in Almend over iroh (chosen)** | |
| An OpenAI-compatible localhost port only | No pairing, no per-app consent, no phone away from home; any local process could use it |
| Pair apps as devices in the device group | Gives apps far more than they need (sync, chats, memory); revocation would rotate the group key |
| Reuse the store-and-forward Relay for remote access | Too slow for streaming audio and chat; ADR-0016 refuses streaming on purpose |
| Almend-only protocol | Each app would need a separate integration for every runtime; no reason for other runtimes to adopt it |

## Trade-offs

- **A second transport in the codebase** (iroh beside rustls-over-TCP for the device group). It is the cost of hole punching and a streaming relay; the device group's transport stays as decided.
- **Another service to run** for away-from-home access. It stores nothing, and a person can run their own.
- **The relay sees metadata** for remote traffic. The screens say so; on the same network there is no relay.
- **Being the first host** means Almend's choices shape the draft. The specification is kept free of Almend's business terms, and its governance says how that is kept separate.

## Consequences

- New crate `dn-oml`: host endpoint, pairing, grants (`oml_` tables), the API of OML §4, and the boundary checks.
- `dn-models`: matching manifest constraints to models, reusing the fit estimator.
- The desktop app: Settings › Paired apps (§7), and the `almend://models/add` link.
- The Node: the same host, started with the Node role.
- A new service: the streaming relay (`iroh-relay`), with its own deployment and privacy-policy section, written after O2 is decided.
- New dependencies (§9), each recorded in `docs/dependencies.md` when added.

## 9. Dependencies this needs (each approved before use)

- `iroh` (MIT OR Apache-2.0), built without its default `portmapper` feature.
- `iroh-relay` (MIT OR Apache-2.0), server side, for the streaming relay.
- An mDNS crate for local discovery (iroh's own `iroh-mdns-address-lookup` is the first candidate; its licence to be read before it is proposed).
- A QR encoder, if the one ADR-0014 brings in isn't there yet.

## Action items (to be filed as issues after the owner's review)

1. Owner decisions O1 to O3.
2. Design System review of Settings › Paired apps and the pairing screens (§7).
3. `dn-oml`: host endpoint on iroh with portmapping, outside lookup and public relays off; pairing; grants; boundary checks with the dependency test.
4. Manifest matching and fit in `dn-models`.
5. The OML API: Core, Chat and Audio profiles, on the queue of ADR-0032.
6. The `almend://models/add` link and the catalogue filter.
7. Streaming relay deployment, once O2 is decided; privacy-policy section for the owner.
8. Security review of `dn-oml` before release.
