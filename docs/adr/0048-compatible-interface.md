# ADR-0048: Other programs use the person's models through OpenAI- and Ollama-compatible endpoints, as Open Model Link's compatibility profile

**Status:** Proposed · **Date:** 2026-12-28 · **Extends:** [ADR-0030](0030-open-model-link-host.md) (a second way in, for programs that can't pair over OML), [ADR-0032](0032-inference-queue.md) (one more source of queued work) · **Related:** [ADR-0009](0009-security-baseline.md), [ADR-0011](0011-model-sources.md), [ADR-0014](0014-almend-node.md) §4a, [ADR-0016](0016-almend-relay.md), [ADR-0025](0025-node-is-a-role.md), [ADR-0039](0039-curated-local-model-catalogue.md), [ADR-0042](0042-two-licences-one-repository.md), [ADR-0045](0045-shared-load.md) · **Issue:** #1799

This is a design for the owner's review. Nothing is built, and no code changes with it. The screens in §8 go to the Design System before any code.

## Context

Many programs already speak an OpenAI-compatible HTTP API, and some speak Ollama's: code editors, notebooks, scripts, writing tools, home automation hubs, a smart speaker or a TV app. People who run their models in Almend want those programs to use them too, without a second runtime.

Almend already hosts Open Model Link (OML) for apps that pair over its transport (ADR-0030). Existing programs can't do that: they can't run iroh, and most can't be changed. The OML specification now has an optional **compatibility profile** for them ([spec/09-compatibility-profile.md](https://github.com/mimshavandi/open-model-link/blob/main/spec/09-compatibility-profile.md), proposed in open-model-link #55): a plain HTTP listener with per-program **client keys** that the user issues on the host, lists and revokes, and the same consent rules as an app's grant. This ADR decides how Almend implements it.

What the owner already decided in #1799:

- **Two kinds of things connect.** Devices running Almend itself (sync, data, the personal assistant) are the counted devices of the device group. **Connected things** (other apps, a TV, a smart-home box, a speaker, a car) only ask for inference, through OML, and never count toward the device limit.
- **On the same computer,** any app can connect, without limits, so developers can build and test.
- **On the home network,** connected things are unlimited, and each is approved once on the Node: the thing shows a short code or QR code, and the person approves it in Almend, as with Bluetooth or Chromecast pairing. Each thing gets its own key.
- **Away from home,** only the person's own Almend devices and the apps on them, through the relay with device checks. Never a bare key on an open port.
- **Keys work only while the licence is valid,** are listed in Settings with their last use, and can be removed at once.
- **Serving other people** (colleagues, family members' own devices) is a separate team feature, not part of this design.
- **Also detect models already downloaded with Ollama.**

## Decision

### 1. What Almend implements

- The **compatibility profile** of OML (OML §9), as a host, next to the OML host of ADR-0030. The compatible endpoints are a **thin adapter over the same engine**: the same grant checks, the same inference queue, the same models.
- **Scopes** (OML §9.2): `loopback` (this computer) and `local-network` (the home network). §4 says which computers offer which.
- **Endpoints** (OML §9.6): the OpenAI-compatible `/v1` subset for the capabilities Almend hosts (chat with tool calls, vision, embeddings; speech once ADR-0030's Audio profile ships), the read-only OML endpoints, and the **Ollama-compatible subset** (`/api/version`, `/api/tags`, `/api/chat`, `/api/generate`, `/api/embed`). Model management paths are never served: a program can't download, create or delete a model in Almend.
- **Tool calls are returned to the program.** Almend never runs a tool for a connected thing, and never gives its model the person's tools, files, connections, memory or chats (OML §6.5, ADR-0030 §2).
- **Client keys** (OML §9.3) are issued two ways (OML §9.4): **Add a program** on the host, for programs that can't be changed (the person pastes the key and base URL into the program), and **pairing with a code**, for connected things that show one (§5).

### 2. Client grants are not devices

As for paired apps (ADR-0030 §2):

- **Their own store.** Client grants live in `dn-oml`'s tables (prefix `oml_client_`), with only a hash of each key. They are not part of the device group: no group key, no sync, no Relay mailbox, nothing in the membership chain.
- **Nothing from the person's data.** A connected thing's requests reach only `dn-inference` through the queue (and the voice engines later). They never reach `dn-agent`, `dn-memory`, `dn-knowledge`, `dn-tools`, `dn-connect`, `dn-sync`, chats or connected-service data. `dn-oml`'s boundary test already enforces this for the crate.
- **Content is not kept** beyond OML §6.5. The activity view keeps metadata only: when, which model, how much, the outcome.
- **Not counted as devices.** Connected things never count toward the device limit (owner, #1799).

### 3. One engine, one queue

- Every compatible request becomes a request of the queue (ADR-0032) in the **paired-app tier**, with the client grant's limits (ADR-0032 §5). It waits, runs and is cancelled like an app's request; a program that closes its connection cancels its request.
- **Caches are per client grant** (OML §6.7). Keyless requests on loopback share no caches at all (OML §9.5).
- **Model ids** are the ones the catalogue shows. A program may also name a capability type (`chat`, `embeddings`), and Almend picks a bound model, preferring one already loaded (OML §4.2).

### 4. Where it runs

- **On the Node,** for both scopes, so connected things keep working while the desktop app is closed. A Node's keys work only while its licence is valid (§7).
- **On this computer (loopback):** whether a desktop that isn't the Node also offers the loopback scope is open (**Q2**). The owner's "any app on the same computer can connect" reads naturally as every computer that runs Almend.
- **One listener per computer.** A desktop that holds the Node role runs the Node's.
- **Moving the Node** (ADR-0025 §4): client keys are not part of the device group (§2), so they don't move. Connected things must pair again with the new Node, and the move screen lists them.
- **"Delete all"** (ADR-0014 §8) deletes every client key and grant on that runtime.

### 5. Pairing a connected thing

Following OML §9.4.2:

1. The person opens **Settings › Devices › Connected things › Add a connected thing**. Only while that screen is open does Almend accept pairing requests (OML §9.4.2).
2. The thing shows an 8-letter code and a 6-digit check phrase. The phrase comes from Almend's certificate and a nonce each side commits to before seeing the other's, so no one in the middle can make the two match (OML §9.4.2).
3. The person types the code in Almend. Almend shows the thing's declared name (unverified), its address on the network, its own check phrase, and what it asked for, and tells the person to refuse if the thing shows a different phrase or none; the person picks capabilities, models and limits, and approves.
4. The thing collects its key once.

**Add a program** (OML §9.4.1) is on the same screen, for programs that only take a key in their settings. Almend shows the key once with the base URL and a Copy button. Both kinds appear in one list (§8).

### 6. Network: home network only, never the internet

- **Loopback:** `127.0.0.1` and `::1`, plain HTTP.
- **Home network:** only on interfaces the person picks, never the wildcard address, only with private, unique-local or link-local addresses, and only from sources on the same subnet (OML §9.2). This keeps ADR-0014 §4a: no router ports (no UPnP, NAT-PMP or PCP), no public address, no relay for this listener.
- **HTTPS on the home network,** with a self-signed certificate made on first use and its fingerprint shown next to the base URL. Pairing with a code is offered only over HTTPS (OML §9.4.2). **Plain HTTP** on the home network is a separate switch, for things that can't use a self-signed certificate; it warns that anyone on the network can read the requests and copy keys (OML §9.2). Whether to offer it at all is **Q4**.
- **Ports:** a random port chosen once and then kept. Ollama's usual port (11434) only if the person chooses it and nothing else listens there.
- **Away from home: not this listener.** The person's own Almend devices and the apps on them reach the Node through the relay with device checks (ADR-0030 §5, ADR-0045), as today. The compatible endpoints are never put on the internet, and no bare key ever opens a port.
- **Browsers** are refused unless the person allowed a web origin for a key; `Host` headers are checked against DNS rebinding (OML §9.2).

### 7. Licence

- **Where the code lives** (ADR-0042 §2–3). The profile's protocol code (the listener, client grants, key store, pairing with a code, the OpenAI and Ollama mapping) goes in `dn-oml`, the free crate of the OML host itself (ADR-0030), under the repository's free licence. It checks no licence. What a licence unlocks is decided in `commercial/`, behind the licence key, which tells `dn-oml` which scopes to serve.
- **Which scopes need a licence is open (Q1).** The design works either way: the set of scopes the listener serves is one value, set from the licence check. If the home-network scope needs a licence and the loopback scope doesn't, the free build serves loopback and `commercial/` adds the home-network scope. If both need one, the free build serves neither. Nothing else changes.
- **When the licence lapses** (owner, #1799), the licensed scopes **pause**: requests get `model_unavailable` with the reason `host_paused` and a `Retry-After`, and nothing is deleted. When the licence is valid again, they resume on their own, with the same keys.
- Plan names and prices are not part of this ADR, and never go into the OML specification.

### 8. How it shows

In **Settings › Devices**, a **Connected things** section, apart from the counted devices:

- **One row per key:** its name, kind (program or connected thing), scope, capabilities and models, created, **last used**, and Remove. Removing a key stops it at once (OML §9.5): waiting requests are refused, a running answer stops, and nothing it left is kept.
- **The listener's switches:** on or off per scope; the base URLs with Copy; the HTTPS fingerprint; plain HTTP on the network (if Q4 allows it); Ollama's port; keyless access on this computer (§9).
- **Paused by the licence:** the section says why and what still works.
- **Per key, activity** as for paired apps (ADR-0030 §7): requests and models by day, never content.

### 9. Keyless access on this computer

The owner wants any app on the same computer to connect for development. OML §9.5 allows **keyless loopback**: requests without a key, served under one shared client grant the person configures.

- **Off until the person turns it on,** as its own switch, separate from turning on the listener: OML §9.5 requires this. The switch is one step on the Connected things screen, so a developer can turn it on at once.
- **Recommended limits:** chat and embeddings with local models only (no cloud models, no audio or images), with the shared grant's limits low enough that one program can't crowd out the person's own chats (ADR-0032 tiers). The switch says that every program on this computer, including other users' programs, can then use it (**Q3**).
- Programs that need a placeholder key (for example `ollama`) work as keyless while the switch is on; a real client key is always checked as that key (OML §9.5).
- Keyless requests share no caches, can't end the shared grant, and never apply on the home network (OML §9.5).
- A request with a key is always checked as that key.

### 10. Models downloaded with Ollama

People who used Ollama have models on disk already. ADR-0039 says local models come from the curated catalogue, and every other model comes by connection. So:

- **Detect, match, offer.** Almend reads Ollama's model store (its manifests and blobs) **read-only**, and matches each model's GGUF file by SHA-256 against the catalogue's model files.
  - A **match** is offered as "Use the copy Ollama already has": Almend uses the file in place, or copies it with the person's consent, and saves the download. It is the catalogue's model, tested as ADR-0039 requires.
  - A model **with no match** is not loaded by Almend. It is listed with the existing way to use it: connect to Ollama as a provider (ADR-0011), so Ollama runs it.
- Almend never changes or deletes Ollama's files.
- Whether to use matched files in place or copy them is **Q5**.

### 11. Reusing open source

- **HTTP server:** `axum` 0.8, already approved for `dn-relay`'s server; the same features. No new server stack.
- **TLS:** `rustls` and `tokio-rustls`, already approved for the paired transport.
- **Certificate:** making a self-signed X.509 certificate needs a new dependency, `rcgen` (MIT OR Apache-2.0), to be approved before it is added (Dependencies).
- **Ollama's API** is followed from its public documentation; no Ollama code is copied.

### 12. Phases

1. **Loopback:** the listener, Add a program, client grants and keys, the OpenAI `/v1` chat and embeddings subset with tool calls, keyless access (per Q3), the Connected things list.
2. **Home network:** interface picking, HTTPS and the certificate, pairing with a code, plain HTTP (per Q4), the licence pause.
3. **The Ollama subset** and **Ollama model detection** (§10).
4. **Speech and images** through the compatible endpoints, once ADR-0030's Audio and Media profiles ship.

## Threat model

OML §9.8 holds the protocol's threat table; this adds what is specific to Almend.

| Threat | Why it matters here | Mitigation |
|---|---|---|
| A copied client key (from a program's config file, a screen, or plain HTTP on the network) | A key is a bearer secret | Limited to what the person chose; listed with last use; removed at once; scope always enforced; HTTPS on the network; plain HTTP is its own switch with a warning |
| A connected thing tries to reach the person's data | The Node holds chats, memory, files and connections | Client grants reach only the queue and `dn-inference`; `dn-oml`'s boundary test forbids the other crates (§2) |
| A connected thing asks for tools | OpenAI-compatible programs send `tools` | Tool calls are returned; Almend runs none and gives the model none of the person's (§1) |
| A web page in the person's browser | It can send requests to localhost and the home network | `Host` checks; `Origin` refused unless allowed for that key (§6) |
| Exposure to the internet | A plain HTTP listener with bearer keys must not be reachable from outside | Bound to chosen interfaces only, same-subnet sources, no port mapping, no relay; away from home uses the relay with device checks instead (§6) |
| Keyless access used by another user's program on a shared computer | Loopback is shared by all local users | Chat and embeddings with local models only, low limits, shown in Settings, can be turned off; no caches shared (§9) |
| Ollama's files changed or trusted blindly | Files outside Almend's control | Read-only; only catalogue matches by SHA-256 are loaded (§10) |

## Options considered

| Option | For | Against |
|---|---|---|
| **Compatibility profile of OML, keys issued on the host (chosen)** | One consent model for apps and programs; vendor-neutral and written down; works with unchanged programs; revocable per program | Bearer keys can be copied (limited as above) |
| A plain OpenAI-compatible port with one shared key, as many runtimes do | Simplest | No per-program consent or revocation; a leaked key opens everything; nothing listed |
| Only OML over iroh; no compatible endpoints | No bearer keys | Existing programs can't use it, which is the point of #1799 |
| Run Ollama alongside and point programs at it | Nothing to build | A second runtime and model store; no consent, no limits, no queue shared with the person's own chats |

## Trade-offs

- Bearer keys are weaker than OML's endpoint keys: whoever copies one can use it until it is removed. That is the cost of serving programs that can't be changed. Limits, scope, last-use and instant removal bound it.
- Plain HTTP on the home network (if offered) trades confidentiality for compatibility with simple devices. It is a separate switch that says so.
- Keyless loopback trades per-program consent for an easy start for developers, on one computer only.

## Consequences

- `dn-oml` gains the listener, client grants and the OpenAI and Ollama mapping; `commercial/` gains the scope decision behind the licence key.
- Settings › Devices gains Connected things. The device limit doesn't change.
- The OML specification's compatibility profile must be merged (open-model-link #55) before this ADR is accepted, so that the code follows a written contract.

## Questions for the owner

- **Q1. Licence by scope.** Which scopes need a licence: home network only, or both? The design works either way (§7). *No recommendation: this is a product decision that is already open.*
- **Q2. Loopback on every computer?** Does every computer running Almend offer the loopback scope, or only the Node? *Recommended: every computer*, which matches "any app on the same computer can connect".
- **Q3. Offer keyless access on this computer at all?** OML requires it to stay off until the person turns it on. *Recommended: offer it*, as one switch, with chat and embeddings on local models only and low limits (§9). Without it, every program on the computer uses Add a program.
- **Q4. Plain HTTP on the home network?** Offer it as a separate switch with a warning, or HTTPS only? *Recommended: offer it, off by default*, since many smart-home devices can't use a self-signed certificate.
- **Q5. Ollama files: in place or copy?** *Recommended: copy with consent*, so that Ollama removing its file can't break an Almend model.

## Dependencies

- `rcgen` (MIT OR Apache-2.0), for the self-signed certificate (§11). To be approved before phase 2, then recorded in `docs/dependencies.md`.
- `axum`, `rustls` and `tokio-rustls` are already approved; using `axum` in `dn-oml` adds a row for that crate in `docs/dependencies.md`.

## Action items

1. Owner: Q1 to Q5.
2. Merge the OML compatibility profile (open-model-link #55).
3. Design System: the Connected things section, Add a connected thing, Add a program, and the paused state (§8).
4. Phase 1 (§12), then phases 2 to 4, each with its own security review before release.
