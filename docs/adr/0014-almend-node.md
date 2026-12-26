# ADR-0014: Almend Node: the engine run headless on the user's own machine or server, with paired clients

**Status:** Accepted (owner, 2026-11-26), amended (§4a, owner 2026-11-26; §9a, owner 2026-11-27); §6a accepted (lead, by the owner's delegation, 2026-12-10); §7 amended (database encryption, [ADR-0038](0038-local-data-encryption.md), 2026-12-20) · **Date:** 2026-11-25 (amended 2026-11-26: offline notice; amended 2026-11-26: §4a remote access; amended 2026-11-27: §9a licence; proposed 2026-12-02, revised 2026-12-10: §6a add-on consent on a Node) · **Deciders:** project owner, lead · **Amended by:** [ADR-0025](0025-node-is-a-role.md) (accepted 2026-12-11: the Node is a role that every desktop can hold and that can move; touches §1, §2, §4a, §6a, §9, §9a) · **Extends:** [ADR-0001](0001-repo-and-crate-layout.md), [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md), [ADR-0016](0016-almend-relay.md) · **Issue:** #203

> **Note (2026-12-20):** a paired desktop can open a pairing from the app, as §2 says ("on an already paired device"). `PROTOCOL_MINOR` goes to 11 (10 is message versions); dn-sync `transport::Message` gains `PairStart`, `PairOffer`, `PairStatus`, `PairAnswer`, `PairCancel`, `PairProgress` and `PairRefused`. The Node runs the pairing with the same control session as `dn node pair`, so there is one pairing implementation. Only a desktop member can start one, only while the Node's licence can be used; the Node holds one pairing at a time (from the app or `dn node pair`); only the desktop that opened it sees its progress, answers the check numbers or closes it; the answer carries the attempt and the numbers it was shown, and the Node acts only on an answer for the attempt it waits on; numbers nobody answers are declined after five minutes. The text below stays as it was decided.

## Context
Everything in Almend runs inside the desktop app today. When the app is closed or the computer sleeps, nothing runs:
- an add-on's background jobs (ADR-0013) stop;
- a phone has nothing to talk to;
- work that should happen overnight, such as a daily summary, waits until the user opens the app.

The owner decided that always-on work runs on a **Almend Node**: the same Rust engine, run headless as a service.
- **For now, a Node runs only on hardware the user controls:** their own computer (a home PC, a Mac mini), a NAS, or a VPS they rent.
- **A Node hosted by Almend is deferred.** It isn't part of this ADR.
- **The desktop app, and later a phone app, are clients** that pair with the Node.

This ADR decides the Node's shape: pairing, sync, models, approvals, secrets, operation and installation. It doesn't implement it.

**Be honest about what a Node is.** A Node holds the user's data **decrypted**: chats, memory, settings, provider keys and tool tokens. It has to, because it runs models and tools on that data while no client is awake. "End-to-end encrypted" in this ADR means that **nothing between the devices and the Node** can read it: not the network, not a relay, not Almend. It does **not** mean the Node's own disk, memory or administrator can't read it. Whoever controls the Node's machine controls the data. On a VPS, that includes the hosting provider.

## Decision

### 1. One engine, three ways to run it
- **The Node is the `dn` binary in service mode** (`dn node run`), built from the same crates as the app: `dn-agent`, `dn-tools`, `dn-store`, `dn-inference`, `dn-providers`, `dn-knowledge`, `dn-sync`, `dn-secrets`.
  - It has no UI. Clients configure it.
  - It's open source, like the rest of `dn`. An add-on build of the Node (ADR-0013 §1) is a separate build target, as it is for the app.
- **The desktop app keeps working with no Node.** Pairing a Node is optional, and nothing in the app needs one, except work that must run while the app is closed.
  - **Amendment (accepted, owner 2026-12-11; [ADR-0025](0025-node-is-a-role.md) §1):** the Node is a role, and every desktop install includes the runtime. The first desktop holds the role, the standalone `dn` install is the same role on a headless machine, and the role can move (ADR-0025 §4). Where this section differs, ADR-0025 governs.
- **One data set, several runtimes.** The desktop app, the Node and later a phone app each keep a full local copy of the user's data and sync it (§3). The Node isn't a server that the others query; it's a peer that never sleeps.

### 2. Pairing and authentication between devices
- **Every device has its own long-term key pair** (X25519 for key agreement, Ed25519 for signatures), created on first start and kept in that device's secret store (§7). The private key never leaves the device.
- **The Node keeps the list of paired devices.** Every paired device sees the list too. That's the **device group**.
- **Pairing a new device:**
  1. On the Node (`dn node pair`) or on an already paired device, the user starts pairing. That shows a **QR code**, or the same thing as a link to copy. It holds the Node's address, the Node's public key, and a one-time secret of 128 bits that expires after 10 minutes.
  2. The new device connects to that address, checks the Node's public key against the one in the code, and proves it knows the one-time secret.
  3. Both sides then show the same **short check phrase** (a hash of both public keys), and the user confirms on the Node side, or on the device that started the pairing.
  4. The Node adds the device's public key to the group, and the one-time secret is used up.
- **Authentication after pairing:** every connection is mutually authenticated with the two long-term keys. There are no passwords or bearer tokens, and no account.
- **The Node's own key is the root of the group** (it signs the membership chain and is the `node` of every signed message). Moving it to another computer is not removal: it is a handover or a takeover with its own signed entries, a term number and a group-key rotation when the old Node is gone (in [ADR-0025](0025-node-is-a-role.md) §3 and §4).
- **Removing a device** is possible from any paired device, after a confirmation. The Node drops the key at once, and the removed device can't connect again. Through the Relay it can't deliver either: the Node deletes its call-mailbox grant and rotates its own call mailbox (ADR-0016 Amendment C3, C5). Its local copy isn't wiped, because a removed device may be stolen and offline. The confirmation says so, and offers "Delete all" (§8) on that device if it's in reach.
- **Transport:** TLS 1.3 with `rustls`, already in the dependency tree. Both sides present self-signed certificates whose keys are the paired keys, and each side pins the other's key, so no certificate authority is involved. The Noise protocol is the alternative (options table).

### 3. End-to-end encrypted sync of chats, memory and settings
- **What syncs:**
  - chats with their artifacts;
  - projects and their files;
  - add-on memory (ADR-0013 §5);
  - settings, except per-device ones such as window size or which local model is loaded;
  - the held-approvals queue (§6).
- **What doesn't sync:**
  - downloaded models, which are large and per machine; each runtime has its own;
  - the knowledge index, which each runtime rebuilds from the synced files;
  - secrets (§7), which are synced only when the user asks for it per key;
  - logs.
- **Encryption:**
  - In transit, every sync message travels over the paired TLS channel (§2).
  - Records are also **sealed per device group** with a symmetric group key, so the Relay (§4) or a backup of the sync log sees only ciphertext.
  - The group key is rotated when a device is removed.
- **Model:** each device appends changes to its own log. Records carry a hybrid logical clock, and a field's last write wins.
  - **Deletes are tombstones,** so deleting a chat on one device deletes it everywhere. A purge also removes the data behind it on every runtime (§8).
  - Text that two devices change at once keeps both versions and shows a conflict. It never silently picks one.
  - The details (record format, clock, compaction) go into a `dn-sync` design note before implementation.
  - **Amendment (proposed, 2026-12-19; [ADR-0007](0007-local-storage-and-secrets.md) Amendment A):** messages name their parent, so an edited message can keep its versions. The message record carries `parent_id` from **protocol minor 10**.
    - **Versions switch on for a group only once every device in it is at minor 10** (owner, 2026-12-19). Until then, Edit replaces a message as today. A device below 10 orders messages by time, so it would show versions inline and give them to its model.
    - From minor 10 the Node keeps each member's protocol minor. When every member is at 10 or later, it records the switch-on and reports it in `SyncState`. A device that never updates keeps versions off until it's removed.
    - After the switch-on, the Node refuses sync and pairing for any device below minor 10 ("Update this device"), on every exchange.
    - A message from an older peer has no stored parent. Every device derives it the same way from the chat's rows when the chat is read, which is today's order. A delete from one never brings a hidden version forward.
    - Which version a device shows doesn't sync. Details, including the switch-on record and the minor 9 → 10 bump, are in `dn-sync.md` §6.3.

### 4. The Node never needs Almend servers
- **Pairing, sync, models, tools and approvals all work with no Almend server.** Devices connect to the Node directly or through a Relay the user runs (§4a).
- **How a client reaches the Node** is set by §4a (amended 2026-11-26): on the same network directly, elsewhere through a Relay, and an opened path (a VPN or overlay, a forwarded port or a reverse proxy) only if the user chooses it. TLS is still end to end with the pinned keys, so a proxy that terminates TLS breaks pairing on purpose.
- **The Almend Relay is optional** (ADR-0016). It's an encrypted store-and-forward mailbox service: when two devices aren't online at the same time, a device delivers its sealed changes, approvals or notifications to the other's mailbox there. It holds ciphertext only (§3), never decrypts and holds no keys. ADR-0016 states what it can still see: mailbox ids, timing and sizes.
  - **A Node can run its own Relay** (ADR-0016 §7), so even store-and-forward needs no Almend server.
  - **Without any Relay,** devices sync only when they reach the Node directly, and Settings › Node says so.
- **Push to a phone is the one exception the platforms impose.** iOS and Android deliver background notifications only through Apple's and Google's push services, which need a sender that holds the app's push credentials. So:
  - **Without push, nothing breaks.** Approvals wait until a device connects. The desktop app keeps a live connection while it runs.
  - **Push is opt-in per device.** The Node can send a **content-free** wake-up ("1 approval waiting", nothing about what it is) through either:
    - the Almend-hosted Relay (ADR-0016 §4.2), which sends the fixed wake-up and sees the device's push token. Official app push can only come from there, because it needs the app's push credentials; or
    - the user's own push server (UnifiedPush or ntfy on Android), from the Node or the user's own Relay.

    The device then connects to the Node directly to read and answer.
  - The pairing screen says which of these is on.
- **Offline notice for the Node (optional, off by default).** So the user learns that jobs aren't running before a missed result shows it:
  - while it runs, the Node puts a small sealed "alive" record in the user's own Relay mailbox at a fixed interval (for example every 15 minutes);
  - a paired phone or desktop that sees no fresh record for a set time says "Your Node has been offline since 03:12" (a local notification on the device; the Relay never sends it and can't read the record);
  - **the cost is metadata:** the Relay sees when the Node is up. Settings › Node says so where it's turned on. Without a Relay the notice isn't available, and a device that reaches the Node directly sees its status anyway.

### 4a. Amendment (accepted, owner 2026-11-26): how devices reach the Node by default
> **Status of this section: accepted (owner, 2026-11-26).** It replaces §4's earlier "How a client reaches the Node is the user's choice" with the defaults below. Everything else in §4 stays.

**Why:** the people who need a Node most are the least likely to set up port forwarding or a VPN. An always-on box with an open port is the most common way such boxes get attacked. So the default must reach the Node from anywhere without opening anything.

#### The defaults
1. **On the same network: direct.**
   - The Node listens only on local-network addresses: private IPv4 ranges (RFC 1918), IPv6 unique-local (`fc00::/7`) and link-local addresses.
   - Devices find it by mDNS, which can be turned off, or by its address. They connect over the paired TLS channel with pinned keys (§2).
   - **The Node never asks the router to open a port.** There's no UPnP and no NAT-PMP.
2. **Elsewhere: through the Relay.**
   - Devices and the Node exchange sealed messages through their restricted mailboxes (ADR-0016 §4.2–4.3), holding a long-poll or WebSocket open while they're online (ADR-0016 §2), so delivery is close to live.
   - This needs a Relay the user can use: the hosted one or their own (ADR-0016 §7).
   - **Without a Relay,** devices away from the Node's network wait until they're back on it, and Settings › Node says so.
3. **An opened path only if the user chooses it,** in Settings › Node.
   - **Choices:** listen on another interface (a VPN or overlay such as WireGuard or Tailscale), a public interface, a forwarded port, or a reverse proxy that passes TLS through. A proxy that ends TLS still breaks pairing on purpose (§4).
   - **Each choice names what it exposes,** for example "Anyone on the internet can reach this port. Only paired devices can connect, but the Node will see connection attempts". It can be undone in one step.

**Which route a device uses:** it tries the direct route first (the address it knows, then mDNS), then the Relay. The device list and the status screen show each device's current route ("direct", "through the Relay", "not reachable").

#### What works on each route

| | Same network or opened path | Through the Relay |
|---|---|---|
| Sync of changes (dn-sync §10) | Yes | Yes (sealed envelopes, chunked to the Relay's 1 MiB message limit) |
| Held approvals, answers and notifications (§6) | Yes | Yes (ADR-0016 §4.2) |
| Add-on views (ADR-0013 §9.3, if approved) | Yes | Yes (a view document fits in one message) |
| Offline notice (§4) | Status seen directly | Yes |
| **Snapshot** for a new or long-absent device (dn-sync §9) | Yes | **No.** It's the whole data set and stays off the Relay (dn-sync §9) |
| **The desktop's model used by the Node** (§5) | Yes | **No.** Streaming a model through store-and-forward mailboxes is too slow. The job fails clearly: "Your desktop isn't reachable directly, and this job uses its model" |
| Pairing | Yes (§2) | Yes, for a Node with no shared network (below) |

- **Consequence for full devices:**
  - A desktop that has been away for longer than the Relay's TTL (ADR-0016 §6, 7 days by default) needs a snapshot, and waits for the direct route. The device list says "Needs to be on the Node's network once to catch up".
  - Devices that sync only what they show, such as a phone app for approvals (its own ADR), don't need snapshots.
- **Pairing through the Relay,** for a Node that shares no network with the device (a VPS):
  - The pairing code (§2) also carries an **open, one-message pairing mailbox** on the Node's Relay, like an invitation (ADR-0016 §4.4).
  - The new device seals its join request (its public keys and the proof of the one-time secret) to the Node's key and delivers it there.
  - Both sides show the check phrase, and the user confirms as in §2. Each side's **call mailbox** travels in the signed, sealed pairing messages (ADR-0016 Amendment C2), so a Relay can't swap or strip it.
  - There's no TLS channel to bind the proof to, so the proof is bound to the Node's key, the mailbox id and the one-time secret. The mailbox takes one message and closes, so a proof can't be replayed.
  - The pairing code expires after 10 minutes as before.

#### Where the Node runs
- **Amendment (accepted, owner 2026-12-11; [ADR-0025](0025-node-is-a-role.md)):** the Node can be a desktop app (the role moves, §4). The Relay region follows the Node and the first pairing, and a move keeps the group's Relay (ADR-0025 §8). The defaults in this section are unchanged.
- **Home server, NAS, Mac mini or PC:** devices at home connect directly, and the Relay covers everything else. No port is opened.
- **VPS:** it shares no network with the user's devices, so everything goes through the Relay unless the user opens a path (default 3). Pairing uses the Relay (above).
- **Docker or Podman** (§9): the image and the example compose file publish **no port**. Direct access on the home network needs either host networking or publishing the port on a local address only, and the install docs show both.

#### Checked against §4 and ADR-0016
- **"The Node never needs Almend servers" stays true.**
  - On the same network, nothing else is involved.
  - Away from it, the user can run their own Relay (ADR-0016 §7).
  - With the hosted Relay, an Almend server carries ciphertext only, and sees what ADR-0016 §3 lists.
  - What changes: **the hosted or own Relay becomes the default away-from-home path.** The pairing screen and Settings › Node say so, and say what the Relay sees: mailbox ids, timing and sizes for all remote traffic.
- **ADR-0016 needs no change.** Restricted mailboxes with delivery grants, the size limits, long-poll and WebSocket, and the open one-message mailbox are all there already. Pairing through the Relay is a new use of the invitation pattern (§4.4), and is listed here rather than there.
- **Push (§4) is unchanged:** content-free and opt-in per device.

##### 9a. Amendment (accepted, owner 2026-11-27): the Node needs a licence
> **Status of this section: accepted (owner, 2026-11-27).**

Multi-device use needs a licence. The desktop app on one computer is free; the Node, sync between devices, the phone app, licensed add-ons such as the SearXNG search add-on, and the hosted Relay need a licence.

- **Check.** The official Node build (`dn node run`, `dn node pair`) verifies the same signed, offline licence file as add-ons (ADR-0013 §6): a licence or a trial. It never phones home; an online refresh happens only when the user asks.
- **Without a valid licence** the Node doesn't start, and pairing refuses, each with a clear message naming what's missing and how to get it. A licence that expires while the Node runs stops sync and jobs at the next check, keeps all data on every device readable and exportable, and never deletes anything (ADR-0013: data is never locked behind the licence).
- **Trial.** The trial is **14 days in every case**, with no extension. It is a signed trial licence that the licence service issues on request; the app can't sign one itself. It works through the same offline check as any licence.
- **What this is not.** The Relay stays ungated in code (ADR-0016), and the desktop app needs no licence. The Node's source stays public under PolyForm Shield 1.0.0 (ADR-0017): a person may remove the check for their own non-competing use; offering a modified Node to others is a competing use and stays forbidden. This is the first licence check in the public engine, made deliberately.
- **Existing Nodes** started before this change get the trial when they first update.
- **Amendment (accepted, owner 2026-12-11; [ADR-0025](0025-node-is-a-role.md) §9, decided by the owner):** with the Node runtime in every desktop, the Node is a **For teams feature**. The desktop app without For teams (or a trial) has no Node and needs no licence. A lapsed licence pauses the Node's work and deletes nothing. The check above is unchanged. Where this section differs, ADR-0025 governs.
- **Amendment (decided by the owner, 2026-12-17; [ADR-0030](0030-open-model-link-host.md) §3, O1):** pairing another app with Almend through Open Model Link on the same network needs no licence. This exception covers same-network app pairing only; the rest of this section is unchanged.

## Options considered
| Option | Away from home | Exposure | Setup | Notes |
|---|---|---|---|---|
| A. Direct only; the user sets up a VPN or port (today's §4) | Only with the user's setup | Depends on the user | High | Most users never get past it |
| **B. Same network direct, Relay elsewhere, a port only by choice (chosen)** | Yes, with a Relay | None by default | None beyond pairing | Snapshots and the desktop's model need the direct route |
| C. Always through the Relay, even at home | Yes | None | None | Slower at home for no gain, and every message's metadata reaches the Relay |
| D. Open a port automatically (UPnP or NAT-PMP), or build in an overlay network | Yes | A port, or a network stack in the app | Low | Rejected: an exposed port by default, or a large component to maintain |

#### Action items (to be filed as issues)
1. Node listener: local-network addresses only by default; the opt-in listeners with their warnings; no UPnP.
2. Route selection on devices (direct first, then the Relay), and the route in the device list and status screen.
3. Pairing through the Relay: the one-message pairing mailbox and a proof bound to the mailbox. That updates the pairing primitives (#234) and the design note (`docs/design/dn-sync.md`). Done in #304 (design note §10.4); the Relay client wiring is #315.
4. Clear failures for the two direct-only features: snapshots, and the desktop's model.
5. Install docs: Docker without published ports, and how to allow home-network access.

### 5. Models on the Node
A Node has three kinds of model, and each chat, job or add-on slot names one **explicitly**:
- **Providers with the user's keys (BYOK).** The keys are on the Node (§7).
- **A local model on the Node**, run by `dn-inference` with the Node's own CPU or GPU. It's downloaded to the Node with the same checks as in the app (licence, fit, SHA-256).
- **The desktop's model, while the desktop is awake.** The Node calls a paired desktop as a remote `ChatModel` over the paired channel. The model and its data stay on the desktop.

**No silent fallback.**
- If the named model is unavailable (the desktop is asleep, a key was revoked, the Node has no GPU memory left), the job **fails clearly** with the reason, for example "Your desktop is asleep. This job uses its model". It's shown in the job's history and as a notification.
- It never switches to another model or provider by itself.
- The user can pick a different model for that job, and that is a visible setting, not an automatic one.

### 6. Approvals while nobody is at the desk
ADR-0013's rules for background jobs apply unchanged on the Node:
- `auto` applies only to tools the user explicitly set to "run without asking";
- every other call is **held**;
- nothing auto-approves, and a held call never times out into a silent "yes" or a silent "no".

The Node adds where the approval happens:
- **Jobs prepare work.** A job can read, search, draft and stage, for example a reply as a draft, or a file change as a proposal. Each risky step becomes a held approval that shows the exact action and its arguments.
- **Held approvals sync to every paired device** (§3). They are shown on whichever device the user picks up, and pushed if the user turned push on (§4).
- **An answer is signed** by the device that gave it. The Node checks the signature against the device group before it runs anything. A forged or replayed answer is refused.
- **An answer applies once**, to that call with those arguments. If the job's next run needs the same action again, it asks again, unless the user chose "run without asking" for that tool, as in the app.
- **Expiry is a refusal, never a run.** The user can set a time after which a held approval is dropped. It's shown as "expired, not run".

### 6a. Amendment: an add-on's consent on a Node comes from a paired desktop
> **Status of this section: accepted** (lead, by the owner's delegation, 2026-12-10). The owner chose the direction on 2026-12-02: consent is given on the paired desktop, not at the Node's terminal. This section is the detail. Everything else in §6 stays.

**Why:** ADR-0013 §3 has the person consent per permission, in plain words, when an add-on first starts and again when a new version asks for more. A Node has no window. Consent and settings don't sync yet (dn-sync §3.2), so the desktop's own consent can't simply reach the Node. Consent typed at the Node's terminal was considered and not chosen: it splits one decision across two places, and on a VPS the terminal is the hardest place for the person to reach.

**This slice is consent only:** Use ‹add-on› (on or off), each permission, and each permission's scope. Each job on or off, its missed-run choice and the daily token budget come in a later slice, in the same signed envelope with no new trust rule. They aren't designed here. **Pause-all is designed below** ("Pause all background jobs on a Node").

#### What the person sees
- **Settings › Add-ons on a paired desktop lists the Node's add-ons** in their own group, "On ‹Node›", next to this computer's.
  - The page appears when this build has add-ons, or when the paired Node reports any.
  - The regular build still links no add-on code (ADR-0013 §1). It shows what the Node reports, with the host's own consent words for each permission.
- **Consent uses the same AddonConsent words,** with the Node named: "Allow on ‹Node›". Each permission is its own choice, as on the desktop, with no "Allow all".
- **An add-on on the Node starts with nothing allowed.** Its jobs stay off, and each host call it makes fails with a clear message naming the missing permission (ADR-0013 §3). The Node's status says "‹add-on› needs your OK. Open Settings › Add-ons on a paired desktop."
- **Every allowed permission shows where it was given:** "Allowed from ‹Work laptop› on 2 Dec". After that device is removed: "Allowed from ‹Old laptop›, which was removed. This no longer counts."
- **There's no other way to change consent on a Node.**
- **Not reachable:**
  - If the request can't be sent (no route, or the Relay refused it), the desktop says "Couldn't reach ‹Node›. Nothing changed."
  - If it was sent and no answer came, the desktop says "‹Node› hasn't confirmed. It applies the change only if it arrives by ‹time›" (the signed time plus 10 minutes). It reads the list again when the Node is next reachable, and shows what's in force.
  - Changes aren't queued or sent again. A consent applied later than the person expects would surprise them.

#### The manifest hash
- **`dn_plugin_api::manifest_sha256(manifest: &PluginManifest) -> [u8; 32]`** is SHA-256 over the RFC 8785 (JCS) form of the manifest as serde serialises it: every field (id, version, API major, name, and each permission request with the tools or hosts it names), nothing else. No build id, file or signature goes in.
- **`dn_plugin_api::permission_request_sha256(api_major: u32, request: &PermissionRequest) -> [u8; 32]`** is SHA-256 over `canonical_json` of `{"api_major": N, "request": R}`, where N is the manifest's plugin API major and R the request as serde serialises it. The API major is in it because the same request can mean more under a later API. Loading uses it (below).
- **Both use `dn_plugin_api::canonical_json(value: &serde_json::Value) -> Result<Vec<u8>, PluginError>`**, written in the crate:
  - object keys sorted by UTF-16 code units, no whitespace;
  - strings escaped as RFC 8785 §3.2.2.2;
  - integers only, each at most 2^53−1 (9007199254740991) either side of zero, so every JSON reader agrees on them. Any other number is refused; no manifest field can be one.

  The consent message (below) uses it too.
- **Tests with fixed vectors** in `crates/dn-plugin-api/tests/manifest_hash.rs`: the canonical bytes and the hex digest of a manifest with no permissions, and of one with every permission, a non-ASCII name and a control character; the request hash of one request under two API majors; 2^53−1 accepted and 2^53 refused; and the RFC 8785 examples that hold no fractional numbers. A field added to the manifest later must be left out of the JSON at its default, so existing hashes hold. The vectors fail otherwise.
- **`dn-plugin-api` gains `sha2`**, already approved for other crates (`docs/dependencies.md`). It's the one addition to ADR-0013 §7's list, because the desktop, the Node and an add-on's own tests must compute the same bytes.

#### Messages on the paired channel
`PROTOCOL_MINOR` goes from 1 to 2. Minor 2 adds these to the channel's messages (dn-sync `transport::Message`):

| Message | Sent by | Fields | Answered with |
|---|---|---|---|
| `AddonsRequest` | a current member | `addon` (an id, optional) | `Addons` |
| `Addons` | the Node | `node` (its name), `protocol_minor`, and `addons`: a summary each (`id`, `name`, `version`, `manifest_sha256`, `enabled`, and a `needs_consent` count), or, when the request named an `addon`, that add-on's full `NodeAddon` | |
| `AddonConsent` | a current desktop member | `message` (the signed bytes) and `signature` (Ed25519), both base64 | `AddonConsentApplied` or `AddonConsentRefused` |
| `AddonConsentApplied` | the Node | `addon`: its `NodeAddon` as now in force | |
| `AddonConsentRefused` | the Node | `reason` (a code below) and `detail` (one plain sentence naming what didn't match) | |

- **They're requests with an answer, not synced records.** Nothing about them goes into the sync log.
- **An older peer:**
  - Both sides learn the other's minor from `hello`. A desktop never sends these to a Node below minor 2. It says "‹Node› runs an older version (protocol 1.1). Update it to manage its add-ons."
  - A minor-1 Node can't refuse them itself: it closes the channel on a message it can't read.
  - From minor 2, a peer that gets a message it can't read answers `Refused`, naming its own protocol version, and keeps the channel open.
- **Through the Relay** (§4a), the same messages travel in a wrapper made the way Relay pairing messages are (dn-sync §10.4):
  - signed by the sender's device key under `dn-node-call v1 request` (or `dn-node-call v1 answer`);
  - sealed with HPKE to the receiver's X25519 key, padded to one 64 KiB bucket, and delivered to the receiver's **call mailbox**, a restricted mailbox for calls only, made and rotated like its sync mailbox (ADR-0016 Amendments B and C, which also say how the two sides learn each other's);
  - the wrapper carries a random request id, the sender's device id, its protocol minor and the time. An answer names the request's id and hash;
  - the receiver checks the signature against the device list before it reads anything else, and drops a call more than 10 minutes old.

  A Node below minor 2 doesn't read calls from its mailbox. So the desktop sends `AddonConsent` through the Relay only after an `Addons` answer from that Node gave minor 2 or later.
- **Nothing is queued.** The desktop keeps no request to send again, and the Node refuses a consent more than 10 minutes old.

#### The list of a Node's add-ons
`Addons` names the Node and lists its add-ons as a summary. An `AddonsRequest` that names one add-on gets that add-on's full `NodeAddon`, which is paged by add-on so each answer fits a call through the Relay (ADR-0016 Amendment B); one over 16 KiB gets "too large to manage remotely" and is managed at a desktop connected directly. A full `NodeAddon` holds:
- `id`, `name`, `version`, `api_major` and `manifest_sha256` (hex);
- `permissions`: each request as the manifest declares it, with the tools or hosts it names, and its `request_sha256`;
- `enabled`, as the consent in force says (`false` when there's none);
- `allowed`: each allowed permission with its scope, and the services whose content the add-on may read (ADR-0022), each with the request that declares it. The scopes are the chats (all, or the chats of chosen projects), the projects for `knowledge.search`, and for `models`, local only or cloud allowed;
- `consent`: the consent in force, if any. That's the signer's device id and name, whether that device was removed, the signed time, the version and manifest hash it was given for, and its nonce;
- `last_nonce`: the nonce of the last consent the Node applied for this add-on, kept after "Delete all", or `null` if it never applied one. The desktop names it in `replaces`;
- `needs_consent`: the permissions the running manifest asks for that the consent in force didn't decide, or decided for a different request (another host, another tool);
- `not_running`: the reason in `NotRunning::message`'s words, if it isn't running.

**It's read-only.** Any current member may ask: every member already holds the person's data and choices.

**It never includes:**
- the add-on's settings values, memory or database;
- secret names or values;
- job runs, receipts or outputs;
- held calls (`HeldRequest` has those);
- logs or raw error text;
- the consent's signed bytes or signature;
- anything about an add-on that isn't in the Node's build.

#### What's signed
`AddonConsent.message` is the bytes `dn-addon-consent v1` and a newline, followed by `canonical_json` of:
- `node`: the Node's device id;
- `signer`: the desktop's device id;
- `addon`, `version` and `manifest_sha256`: the manifest the person was shown;
- `enabled`;
- `permissions`: every permission the person decided, each `{"permission", "request_sha256", "allowed", "scope"}` with the scope as below;
- `origins`: the services whose content the add-on may read (ADR-0022), each `{"origin", "request_sha256", "cloud"}`: the `request_sha256` of the request that declares it, and `cloud`, whether the person allowed that service's content to go to a cloud model (ADR-0022 Amendment A). `cloud` is always written, as `false` when not allowed, and is covered by the signature. An origin's content goes to a cloud model only if its `cloud` is true and the add-on's `models` scope also has `cloud: true`; a missing origin entry, or `cloud: false`, is no consent;
- `signed_at`: Unix milliseconds on the desktop's clock;
- `nonce`: 128 random bits, hex;
- `replaces`: the `last_nonce` the list showed, or `null` when it showed none.

Every hex string in it (device ids, hashes, the nonce) is lowercase, and no permission or origin appears twice.

A scope is a tagged object, one form for each permission, and any other pairing is `malformed`:
- `{"kind":"none"}` for `memory`, `notify`, `network`, `jobs` and `tools_call`, whose reach is in the request itself;
- `{"kind":"chats","scope":"all"}` or `{"kind":"chats","scope":"projects","projects":[ids]}` for `chats_read`;
- `{"kind":"knowledge","projects":[ids]}` for `knowledge_search`;
- `{"kind":"models","cloud":true}` or `{"kind":"models","cloud":false}` for `models`.

Project ids are the strings the records use, sorted and without repeats.

The desktop signs it with its Ed25519 device key (§2). It signs only what its own consent dialog showed, built from the manifest in the list and in its own words for each permission. Nothing asks a desktop to sign bytes it's handed.

The desktop computes `manifest_sha256` and each `request_sha256` itself, from the manifest and requests its dialog shows. If one differs from the hash in the add-on's full `Addons` answer, it sends nothing and says "‹Node› reported an add-on that doesn't match itself. Nothing changed."

#### What the Node checks
In this order, each with its refusal code. A refusal changes nothing.
1. The message is at most 16 KiB, the most an inner call over the Relay may be (ADR-0016), so a consent is accepted or refused the same on the direct route and the Relay; a longer one is `malformed`, before anything is parsed and before the database is locked. The bytes are `dn-addon-consent v1`, a newline and one JSON object, with nothing after it. That object, parsed and written again with `canonical_json`, gives the same bytes; this also refuses duplicate keys, whitespace and any integer beyond 2^53−1. Every hex string is lowercase, and no permission (by `request_sha256`) or origin appears twice (`malformed`).
2. `node` is this Node (`wrong_node`).
3. `signer` is a current member (`not_a_member`) of kind desktop (`not_a_desktop`), and the signature checks against its key under strict Ed25519 verification, the rules of ed25519-dalek's `verify_strict` (`bad_signature`). `signed_at` isn't before the signer joined the group, its `added_at` in the Node's device list (`before_pairing`). Nothing else is read before this passes.
   - A signature that isn't 64 bytes is `bad_signature`. An unknown or removed signer is `not_a_member`. If the Node can't read its device list, the reply is the generic `unavailable` (retryable, no detail on the wire; the cause goes in the Node's log only).
4. `signed_at` is within 10 minutes of the Node's clock, either way (`clock`). The detail gives both times.
   - The window's lower edge is enforced as well: `signed_at` more than 10 minutes before the Node's clock is `clock`, as is one more than 10 minutes after it. `signed_at` is also never before the signer's `added_at` (`before_pairing`, step 3).
   - A permission whose name differs from its request's kind is `malformed`, and so is a stored row whose add-on differs from its message's.
5. The add-on is in the Node's build (`unknown_addon`), and `version` and `manifest_sha256` are those it runs now (`manifest_changed`).
6. Every permission is one the manifest asks for, with the same `request_sha256`, and every origin is declared by the request whose hash it names (`not_asked`).
   - **A request declares an origin** when it is a `tools_call` request that names tools of that service: `mcp.<server>.…` declares `mcp:<server>` (ADR-0022 Amendment A: the desktop's data rules are the service's, and the add-on reaches the service only through its tools). An origin no request declares is refused.
   - **On a Node, origin grants are inert until Connect on the Node** (#479): the Node refuses tool calls until then (#701), so no content of a connected service reaches an add-on. When Connect lands, the Node must also check the service's data rules before it honours a grant; #701 tracks that.
7. `replaces` is the add-on's last applied nonce, from its tombstone (below). `null` passes only if the Node never applied a consent for this add-on (`superseded`: another desktop changed it meanwhile, and the desktop reads the list again).
8. The pair (`signer`, `nonce`) isn't in the nonce table (`replayed`), and the signer has room there (`too_many`).

Steps 7 and 8 run in one transaction. It first checks step 3's membership and `added_at` again, so a removal that committed after step 3 refuses the consent (`not_a_member`). Then it records the nonce, replaces the consent and writes the tombstone. The new grants take effect when it commits, before `AddonConsentApplied` is sent.

Strict verification means S below the group order, and neither the key nor R of small order, so one consent has one valid signature per key. Whatever dn-sync's Ed25519 check (aws-lc-rs) doesn't refuse itself is checked before it, with no new crate: S against the order, and the key and R against the known small-order encodings.

#### The signed envelope, shared by every message kind

**Amendment (accepted, owner 2026-12-11; [ADR-0025](0025-node-is-a-role.md) §7):** some kinds are checked by every device, not only the Node, with their own clock rule (first-seen, longer life) and nonce keep. `node` is the Node id the message concerns, checked against the id the checker pins. The text below describes the Node-checked kinds.

The add-on consent is the first of several signed messages a paired device sends the Node, and the generic part is shared. Every kind is `<label> v1`, a newline and one JSON object in `canonical_json` form, signed with the device's Ed25519 key. The object always holds the envelope's fields: `node`, `signer`, `signed_at`, `nonce` (128 bits, lowercase hex) and `replaces` (always written, `null` or a nonce). The kind's own fields sit beside them. The Node checks every kind the same way, in steps 1 to 4 above: the size cap, the label, the canonical round trip, the Node's id, the signer (a current member of a kind the message allows, strict Ed25519, `signed_at` not before its `added_at`), and the 10-minute window either way. The kind's own checks follow. Applying a message is one `BEGIN IMMEDIATE` transaction. It checks membership and `added_at` again inside the transaction. `replaces` must equal the kind's own record of its last applied nonce (`superseded`); a kind with no chain keeps no record, so its `replaces` must be `null`. It then records the nonce, runs the kind's writes and commits, all or nothing. There is one nonce table, `sync_signed_nonces` in dn-sync's migrations, keyed by (`signer`, `nonce`) whatever the label. A nonce used under one label is therefore `replayed` under any other. The 20-minute keep and the caps (128 live nonces per signer, 4,096 in all, refused at a cap and never evicted) count every kind together. A new message kind plugs in by:
- naming its label, its size cap and the device kinds that may sign it;
- supplying a parser for its own fields that refuses any field it doesn't know;
- adding its own checks after step 4, and its writes and its last-nonce record (if it has one) to the shared apply.

It adds no table for nonces and no new trust rule.

#### The nonce table
`sync_signed_nonces`, in dn-sync's migrations and shared by every signed message kind (below): `signer` (device id), `nonce` (16 bytes), `recorded_at` and `expires_at` (Unix milliseconds), with the pair (`signer`, `nonce`) as the key. A nonce counts as used when that pair is in the table: two signers may draw the same bytes.
- **A nonce is recorded only for a consent that passed every other check,** as the Relay takes a slot only for a request that can work.
- **It's kept for 20 minutes after it's recorded:** two windows, as the Relay keeps its nonces for twice its skew. After that, `signed_at` is outside the window, so a replay fails step 4. Step 7 refuses it too, once any later consent was applied, and so does the tombstone after "Delete all".
- **Rows past `expires_at` are deleted** at start and before each insert.
- **Caps, like the Relay's** (at most 512 live nonces per signer in its 4-minute window, refused, never evicted): at most 128 live nonces per signer, and 4,096 in all. A consent is a person's choice, so that's far more than anyone makes. At a cap, the consent is refused with `too_many`, saying when room frees up. A live nonce is never evicted to make room.

#### What the Node stores, and how it loads
- **`app_addon_signed_consent` holds the consent in force,** one row per add-on: `plugin_id` (the key), `signer`, `signed_at`, `version`, `manifest_sha256`, `nonce`, the `message` and `signature` as received, and `applied_at`.
  - Only `message` and `signature` grant anything. The other columns are a copy of what the message says, for display and lists. Nothing grants from them.
- **`app_addon_consent_tombstone` keeps the last applied nonce** per add-on: `plugin_id` (the key) and `nonce` (16 bytes). The transaction that applies a consent writes it. Step 7 checks `replaces` against it, and the list reports it as `last_nonce`.
- **The Node never grants from `app_addon_permissions` or the answers in `app_addon_state`.** Those are the app's.
- **`Consent::Signed` is dn-addons' third load mode,** next to `Stored` and `NotYet`:
  - At every load, the Node reads its rows through dn-addons' `store` and checks each again: the signature over `message` under strict verification, with the signer's key from dn-sync's device list; the signer a current desktop member; `signed_at` not before its `added_at`; `node` this Node. It passes the rows that hold to `load`.
  - `load` parses the grants from `message` alone. It grants a permission only if the consent allows it and the running manifest asks for it with the same `request_sha256`, which covers the API major. It grants an origin only while the request that declares it has the hash the consent names and that request's permission is itself granted. With `enabled: false` it grants nothing.
  - A row that fails a check grants nothing, and neither does an add-on with no row.
  - `NotYet` then has no user, and is removed.
- **This slice runs no add-on jobs on a Node,** whatever `app_addon_state` says. A consent can allow the `jobs` permission, but the Node schedules jobs only from the next slice, which adds each job's on or off to the signed envelope.
- **A new version keeps the permissions whose requests didn't change,** as the app does, and the origins those requests declare. A new or changed request (another host, another tool) is in `needs_consent`, and the desktop asks only about those. A new API major changes every request's hash, so the desktop asks about all of them. The answer is a new signed consent for the whole set, against the new manifest.
- **Revoking** is a signed consent with a smaller set, or with `enabled: false`. It takes effect when it commits, and the revoked permissions' calls fail with a clear error (ADR-0013 §3).
- **A removed device's consents stop counting:**
  - When the Node removes a device, it sets the grants of every add-on whose consent that device signed to none, in the same step and before the removal is confirmed. The next host call is refused.
  - At every later load, its rows fail the member check.
  - A consent it signed before the removal that arrives after it is refused (`not_a_member`), even mid-apply: step 7's transaction checks membership again.
  - The person allows them again from a current desktop.
- **Pairing again always means a new device id.** dn-sync derives the id from the device's keys, and today refuses to add again any id or signing key the group ever listed, removed ones included (`DeviceList::add`, the membership chain's `Add`). So a removed desktop pairs again only with new keys. This ADR relies on that within a group. Where it can't hold, as after "Delete all" clears the Node's device list, `before_pairing` and the tombstone still refuse a consent signed before the device joined.
- **The Node's terminal is read-only for add-ons:** `dn node addons` lists them, what each may do, their jobs and today's usage. It changes nothing.
- **"Delete all" for add-ons** (one add-on's data, or all add-ons' data, §8) clears `app_addon_signed_consent` with the rest. It never clears `sync_signed_nonces` or `app_addon_consent_tombstone`: they hold only nonces, and keep a replay of an earlier consent, even the add-on's first, refused.
- **A move of the Node** gives it a new Node id, so every consent signed for the old one is refused (`wrong_node`) and each add-on asks for one fresh confirmation on the new Node (in [ADR-0025](0025-node-is-a-role.md) §4.5).
- **A wipe of the Node** (`dn node delete-all`) deletes the whole database, these tables with it, and the Node's device keys. It relies on something else: the Node comes back with new device keys, so a consent signed before names a Node id that no longer exists and is refused (`wrong_node`).

#### Pause all background jobs on a Node
> **Status: proposed** (2026-12-11, #753). It adds one message kind to the envelope above and changes no trust rule.

**What the person sees.** The "On ‹Node›" card has the switch "Pause all background jobs", shown when any add-on there has jobs. It shows what the Node reports, never what the person last clicked: it moves only when the Node answers that it applied the change, and the card reads the Node's state each time it opens. A pause the Node hasn't confirmed says what §6a says for consent ("‹Node› hasn't confirmed. It applies the change only if it arrives within 10 minutes."). The Node's status shows "Background jobs are paused (from ‹Work laptop› on 2 Dec)".

**The message.** A kind of the shared envelope, `dn-node-pause v1`: the envelope's fields (`node`, `signer`, `signed_at`, `nonce`, `replaces`) and one more, `paused` (a boolean). It is signed by a **desktop** member, bound to this Node like every kind, at most 1 KiB. `replaces` is always `null`: pause has no chain of consents to order, so the ordering rule is its own (below).

**What the Node checks and does.**
- The generic steps 1 to 4 (size, envelope, member and signature, clock window) as for a consent, then `paused` must be present and a boolean, and nothing else may be.
- **Clock bounds** (checked before ordering): a `signed_at` more than **5 minutes ahead** of the Node's own clock is refused `clock`, and one older than the usual freshness window (10 minutes) is refused `stale`. Without the first, one desktop with a fast clock could pin the state and block every other device's later message.
- **Latest signature wins.** It keeps the `signed_at` and signer of the last pause message it applied. An unpause (`paused: false`) whose `signed_at` is not later than that is refused `superseded`, so a late or replayed older "resume" can't undo a newer "pause". Two messages with the same `signed_at` from different devices: the one that arrives second is refused.
- **Pausing always takes effect.** A `paused: true` that loses only on ordering still pauses if the current state is unpaused, since pausing twice is harmless. Only an unpause can be `superseded`.
- **Membership at apply time.** The signer must be a current member in the same transaction that applies it: a removed device's pending message is refused (`not_a_member`) even if it was signed before the removal.
- **Idempotent.** Applying the state it already has still succeeds and records the message (so the answer shows who and when). It goes through `dn_sync::signed::apply` with the nonce table, so a nonce is used once and the per-signer and total caps hold, as for a consent.
- **In one transaction:** the nonce, `paused`, who and when are stored together with the membership check, and the jobs scheduler's pause flag is set in force once committed, with the connection still held (as for a consent).
- **Nothing is queued** on the Node or the desktop. It is a request with an answer.

**Wire.** Protocol minor **4** (3 is Amendment C's `CallMailbox` in ADR-0016): `SetPaused {message, signature}`, answered with `SetPausedApplied {paused, signer_name, at}` or `SetPausedRefused {reason, detail}` (the same codes as the consent's). The Node's `Addons` answer gains `jobs_paused`, and `paused_by` and `paused_at` when set. A desktop doesn't send it to a Node below minor 4 ("‹Node› runs an older version. Update it to pause its jobs.") Through the Relay it is a call (ADR-0016 Amendment B), with the same wrapper and rules as `AddonConsent`.

**What is not changed.** Pause stops jobs from starting and holds approved calls (as on a desktop); it doesn't stop a run in progress, and doesn't revoke any consent. It is the same flag the Node's own `dn` command and the wipe already set; the new thing is only that a paired desktop may set it, and only by this message.

#### Security review
- **Replay:** three checks refuse it. The nonce table remembers a nonce for 20 minutes, the time window refuses anything older, and `replaces` refuses any consent but the one that follows the last one applied. The last holds even if the Node's clock is set back. `replaces: null` passes only for an add-on that never had a consent, and "Delete all" keeps the tombstone and the nonce table, so even the first consent can't be replayed after it.
- **Wrong version:** the manifest hash and version signed must be those running. The request hash per permission keeps a consent given for one request (its hosts, its tools) from covering another.
- **Widening:** the request hash covers the plugin API major, so a consent given under one API doesn't carry over to a later one where the same request may reach more. Each origin is bound to its declaring request's hash, and carries over only while that hash is unchanged and the permission that declares it is granted.
- **Wrong host:** the message names the Node. Any other Node refuses it (`wrong_node`).
- **Removed device:** its consents are refused from the moment it's removed, and stop granting at once and at every load. The transaction that applies a consent checks membership again, so a removal can't slip in between the check and the apply.
- **Pairing again:** a consent signed before its device joined the group is refused at apply and at every load (`before_pairing`). Pairing again means a new device id, and even where an id comes back, its earlier consents don't.
- **Ambiguous bytes:** the Node accepts only the one canonical encoding: it re-encodes the message and refuses any difference, uppercase hex, and a permission or origin listed twice. Integers beyond 2^53−1 are refused, so no reader can see a different number. The desktop, the Node and any later reader agree on what was signed.
- **Signature malleability:** strict Ed25519 verification gives one consent one valid signature per key, and refuses small-order keys.
- **Hashes the Node reports:** the desktop computes each hash itself from what it shows the person, and sends nothing on a mismatch. A Node can't get a consent for a request the person didn't see.
- **What grants:** only the signed message, verified again at every load. The other columns of the consent row, and `app_addon_state`, grant nothing. A changed side column can mislead a list, never a grant.
- **Downgrade:**
  - The label carries the format's version, and the Node refuses any other.
  - A desktop never sends these messages to a Node below minor 2, and there's no older path for consent to fall back to.
  - Replacing the add-on with an older version keeps only the permissions whose requests are unchanged. Whoever can replace the Node's binaries controls the Node anyway (§7).
- **Nonce exhaustion:** only a current desktop with a valid signature can add a nonce, up to the caps. A full table refuses new consents for at most 20 minutes, never lets a replay in, and never drops a live nonce. A desktop that does this is a member the person can remove.
- **Clock skew between devices:**
  - The 10-minute window assumes the desktop's and the Node's clocks agree to within a few minutes, as network time keeps them.
  - Skew shortens the time left for delivery: with 8 minutes of skew, 2 remain.
  - A desktop more than 10 minutes off is refused with both times shown, so the person can set the clock right.
  - Skew doesn't weaken replay protection. The nonce is kept for two windows of the Node's own clock, and `replaces` doesn't depend on time.
  - A desktop whose clock is behind can be refused `before_pairing` in the first minutes after it pairs. The detail gives both times.
- **Confused deputy:**
  - The desktop signs only its own dialog's choices, in its own words, for the add-on and the Node they name. Nothing asks it to sign given bytes.
  - The text the Node reports, such as an add-on's name, is shown as plain text.
  - An add-on can't ask for consent through a host call.
  - Only a desktop can sign. The Node and a phone can't.
- **The Node's terminal can't grant:** no command changes consent, and the Node's own key isn't a desktop's. This guards against a mistake at the terminal, not against root. Root on the Node can change its database or binaries (§7).
- **Not covered:** a compromised Node can show a desktop a false list and run anything it likes. That's §7's first row.

#### Consequences
- **dn-sync:**
  - protocol minor 2, with `AddonsRequest`, `Addons`, `AddonConsent`, `AddonConsentApplied` and `AddonConsentRefused`;
  - the signed and sealed wrapper for calls through the Relay;
  - from minor 2, `Refused` with the protocol version for a message the peer can't read;
  - a short section in its design note on these messages. They aren't synced records, and nothing about them goes into the sync log;
  - the refusal codes `malformed`, `wrong_node`, `not_a_member`, `not_a_desktop`, `bad_signature`, `before_pairing`, `clock`, `unknown_addon`, `manifest_changed`, `not_asked`, `superseded`, `replayed` and `too_many`;
  - strict Ed25519 verification for consents.
- **dn-plugin-api:** `canonical_json` (integers within ±(2^53−1)), `manifest_sha256` and `permission_request_sha256(api_major, request)`, with `sha2`.
- **dn-addons:** `app_addon_signed_consent`, `app_addon_consent_tombstone` and `Consent::Signed` (the nonce table is dn-sync's `sync_signed_nonces`), which grants only from the signed message. `NotYet` goes. No add-on jobs run on a Node in this slice.
- **The desktop:** computes the manifest and request hashes itself and refuses to send on a mismatch.
- **A Design System addition for AddonsSettings and AddonConsent:**
  - the "On ‹Node›" group;
  - "Allow on ‹Node›";
  - "Allowed from ‹device›", and its removed-device form;
  - the not-reachable and not-confirmed messages.
- **The phone app** (its own ADR) can use the same signed message later. For now only desktops may sign consent.

### 7. Secrets on a machine without a desktop keychain
A Node needs provider keys, tool tokens, its device key and the key for its database. On a headless server, there's often no unlocked keychain.

**Threat model:**

| Threat | What protects against it |
|---|---|
| Someone with root or administrator rights on the Node, including a VPS provider | **Nothing in this ADR.** They can read memory and every secret. Choosing where to run a Node is choosing whom to trust; the docs say so |
| A stolen disk, or a leaked backup or snapshot | Secrets encrypted at rest with a key that isn't on the same disk in the clear: a TPM, a protected OS store or a service-manager credential |
| A leaked container image or configuration file | Secrets never baked into the image or written into config; they go in at runtime |
| Another, unprivileged user on the same machine | File permissions (owner only) and a dedicated service account |
| Logs | Secrets never logged (ADR-0007) |

**Where secrets are kept**, in this order, using the first one available:
1. **The platform's protected store:**
   - the system keychain on macOS (launchd);
   - DPAPI or Credential Manager under the service account on Windows;
   - systemd credentials sealed to the TPM2 (`systemd-creds`, `LoadCredentialEncrypted=`) on Linux.
2. **An encrypted secrets file** in the Node's data folder, whose key comes from the service manager at start: a systemd credential, a Docker or Podman secret, or a key file on a separate mount.
3. **A passphrase typed at start** (`dn node unlock`). It's the strongest option against a stolen disk, but the Node can't restart unattended. The Node waits locked and says so to its clients.

Rejected or limited choices:
- **Plain environment variables and secrets in config files are refused.** The Node won't start with them.
- **A plaintext secrets file exists only behind an explicit flag** (`--insecure-plaintext-secrets`, for test setups). The Node then shows a warning in every client's view of it. No silent fallback.

**The status screen** in every client shows which store the Node uses.

The Node seals its records (AES-256-GCM, with a records key kept in the store above); the database file itself is not encrypted. *Amended 2026-12-20 ([ADR-0038](0038-local-data-encryption.md)): this paragraph said the database was encrypted with SQLCipher, which was not built. Encrypting the Node's database is a separate task (#1308).* Full-disk encryption is still recommended, and the install docs say so.

### 8. Updates, logs and "Delete all" across devices
- **Updates:**
  - The Node never updates itself silently.
  - Clients show "Node is on 1.4.0; 1.5.0 is available".
  - It updates the way it was installed: a new image tag, or the package manager, or `dn node update` after the user confirms. Updates are signed with the same key and checks as the app's.
  - **Version skew:** client and Node exchange a protocol version when they connect. A different major version refuses to sync, with a clear message naming which side to update. There's no partial sync.
- **Logs:**
  - Logs stay on the Node, rotated and size-capped.
  - They hold events and errors, never message content, prompts, tool arguments or secrets.
  - A paired device can read them. A debug level that includes content is opt-in, time-boxed, and labelled while it's on.
  - No telemetry (ADR-0009).
- **Delete all local data** on one device deletes that device's data, as today. The confirmation adds two separate choices:
  - **"Also delete everything on the Node and on every paired device."** It sends a signed wipe command. The Node runs it at once: it pauses jobs, deletes its data and secrets, and unpairs every device. Paired devices run it when they next connect to the Node. The report lists devices that haven't confirmed yet.
  - **"Unpair this device"** only, for a device being handed on, so it stops syncing without wiping the others.
  - Before deleting keys, the wipe revokes shared links (ADR-0015) and closes the user's Relay mailboxes (ADR-0016), because the keys that manage them go with it.
  - What a wipe can't reach (data already sent to a provider or a tool server, a link or mailbox it couldn't reach) is listed, as it is in the app.
- **Uninstalling** the Node doesn't delete its data folder by itself. `dn node delete-all` does, with the same confirmation.

### 9. Install paths
Each path runs the Node as a **dedicated, unprivileged user**, with its data in one folder:

| Path | For | Notes |
|---|---|---|
| **Docker or Podman image** | NAS, VPS, home server | Multi-arch (amd64, arm64). Runs as non-root with a read-only root file system and one volume for data. Secrets come from Docker secrets. The image is signed, and its digest is listed in the release notes |
| **systemd unit** | Linux server or PC | A unit file in the `.deb` and `.rpm`. Hardening: `ProtectSystem=strict`, `NoNewPrivileges`, `PrivateTmp`, `StateDirectory`. Secrets come from `LoadCredentialEncrypted=` |
| **launchd** | Mac mini or other always-on Mac | A LaunchDaemon (runs with no one logged in; system keychain), or a LaunchAgent (runs while the user is logged in; their keychain). Installed by `dn node install`, which asks first |
| **Windows service** | Windows PC or server | Registered by `dn node install` under its own service account. Secrets in DPAPI for that account |

- **GPU access** for a local model is documented per path. That covers the NVIDIA container runtime on Docker; on macOS, a Metal-capable LaunchAgent session.
- The desktop app never installs a Node behind the user's back. Installing one is a separate, explicit step, so ADR-0013's "the app installs no daemon" stays true for the app itself.
  - **Amendment (accepted, owner 2026-12-11; [ADR-0025](0025-node-is-a-role.md) §5):** the app runs the Node as part of itself while it is open. The background service is installed only by an explicit switch, "Keep running when Almend is closed", after a confirmation and the operating system's own prompt. The sentence above stays true.

## Options considered

### Where always-on work runs

| Option | Always on | Privacy | Effort | Notes |
|---|---|---|---|---|
| **A. Headless Node on the user's hardware (chosen)** | Yes, while their machine is on | Data on hardware they control; decrypted there | Medium | Same engine; no Almend servers needed |
| B. Keep the desktop app running (no sleep, login item) | Only while the computer is awake and logged in | Same as today | Low | Doesn't cover a phone, or a laptop that closes |
| C. Almend-hosted Node | Yes | Almend would hold decrypted data | High (operations, security, compliance) | Deferred by the owner |
| D. Run jobs on the phone | No (OS background limits) | On the phone | High | Not reliable on iOS or Android |

### Pairing

| Option | Security | Usability | Notes |
|---|---|---|---|
| **QR code or link with the Node's key and a one-time secret, plus a check phrase (chosen)** | Strong: the key is pinned from the start | Good with a camera; copy and paste without one | No PAKE dependency |
| Short typed code with a PAKE (SPAKE2 or CPace) | Strong if the PAKE is correct | Best for typing | Adds a less common crypto dependency |
| Trust on first use | Weak against an attacker on the network during pairing | Easiest | Rejected |
| Account with a password | Needs a server | Familiar | Rejected: no account |

### Transport

| Option | Notes |
|---|---|
| **TLS 1.3 (rustls) with pinned self-signed keys (chosen)** | `rustls` is already in the tree; HTTP and WebSocket tooling work as usual; a phone can use the platform TLS stack with pinning |
| Noise (`snow`) | Simpler handshake and no certificates, but a new dependency, and the phone needs a Noise library |
| WireGuard built in | Strong, but a whole network stack inside the app |

### Secrets on a server

| Option | Unattended restart | Stolen disk | Notes |
|---|---|---|---|
| **Platform store or TPM (chosen first)** | Yes | Protected | Not available everywhere (Docker, older NAS) |
| **Encrypted file, key from the service manager (chosen second)** | Yes | Protected only if the key isn't on the same disk | Docker secrets live on the host; the docs say so |
| **Passphrase at start (chosen third)** | No | Protected | For users who prefer that |
| Plain environment variables | Yes | Not protected | Refused |
| Plaintext file | Yes | Not protected | Only behind an explicit test flag, with a warning |

## Trade-offs
- **The Node holds decrypted data.** That's the cost of always-on work. A machine at home keeps it in the user's hands. A VPS puts it in the hands of the hosting provider too. The docs and the pairing screen say so, in plain words.
- **A live connection to the Node** from outside the home network needs the user's own VPN or forwarded port. That's harder to set up, and it keeps Almend out of the data path. The optional Relay (ADR-0016) covers the case where devices aren't online together, with ciphertext only, and the user can run their own.
- **No phone push without a push service** is a platform limit, not a choice. Push is opt-in, content-free, and approvals still work without it, just later.
- **Held approvals make unattended work slower.** That's deliberate: an approval needs a person.
- **Full copies on every runtime** cost disk space, and widen where data lives. They also make the app work offline, with or without the Node. Removing a device can't wipe a device that's offline or stolen, and the confirmation says so.

## Consequences
- **`dn`** gains a `node` command group: `run`, `pair`, `install`, `unlock`, `update`, `delete-all`.
- **`dn-sync`** stops being a placeholder. It gets the device group, the change log, tombstones and the paired channel, specified first in a design note.
- **`dn-secrets`** gains server stores: TPM-sealed systemd credentials, DPAPI under a service account, an encrypted file with an external key, and a passphrase unlock. It also reports which one is in use.
- **`dn-core`** gains a device identity, and a signed approval answer on held approvals. That's a contract change, and this ADR is its reference.
- **The app** gains Settings › Node: pair, devices, the Node's status (version, secret store, how it's reached, push), logs, and the two "Delete all" choices.
- **Dependencies** are added only with the lead's approval and recorded in `docs/dependencies.md`. Likely candidates are a QR encoder, mDNS, and an Ed25519/X25519 implementation if the existing tree doesn't already provide one.

## Action items (to be filed as issues)
1. `dn-sync` design note: records, clock, tombstones, conflicts, group key and rotation.
2. Device identity and pairing: keys, QR code and link, check phrase, device list, removal.
3. Paired transport: rustls with pinned keys, protocol version handshake.
4. `dn node run`: the headless runtime with the scheduler and held-approvals queue from ADR-0013.
5. Server secret stores in `dn-secrets`, with the status shown to clients.
6. Remote `ChatModel` to a paired desktop, and clear failures when it's asleep.
7. Signed approval answers, and held approvals synced to every device.
8. "Delete all" across devices: the signed wipe, unpairing, and the report.
9. Install paths: Docker image, systemd unit, launchd, Windows service, and their docs.
10. Threat model for the Node (extends ADR-0009): the trust boundary of the Node's host, pairing, transport, sync and push.
11. Optional push: a content-free wake-up through the Relay (ADR-0016 §4.2) or the user's own push server.
12. Optional offline notice: the Node's sealed "alive" record in the user's own Relay mailbox, and the "offline since" message on paired devices.
