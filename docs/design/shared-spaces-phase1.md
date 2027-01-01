# Shared spaces, phase 1: design and build plan

**Status:** Draft for review · **Date:** 2026-12-19 · **Implements:** [ADR-0035](../adr/0035-shared-spaces.md) §11 phase 1 · **Builds on:** [dn-sync design](dn-sync.md), [ADR-0016](../adr/0016-almend-relay.md), [ADR-0014](../adr/0014-almend-node.md), [ADR-0025](../adr/0025-node-is-a-role.md), [ADR-0007](../adr/0007-local-storage-and-secrets.md)

This is a plan, not code. **Phase 1** shares one project between people over the Relay, with no organisation and no company sign-in:
- a steward, space chains and per-space identities;
- invitations confirmed with a check phrase;
- the four roles, enforced as in ADR-0035 §8;
- projects, files, artifacts and definitions, with keep-both conflicts;
- removal, stated honestly.

Organisations, directives, OIDC, SAML and SCIM are phases 2 and 3. They are left out except where phase 1 must leave room for them.

References such as "ADR-0035 §8" and "dn-sync §10.2" point to those documents. Screens are listed only; their design goes through the Design System first.

**Plan rules.** A few points refine the ADR at the level of mechanism, where the ADR is silent or the code forces a choice. Each is marked **plan rule** where it appears, and they are collected in §10 for the maintainers' review. None of them answers an open question.

## 1. What must exist first

Phase 1 builds on parts of `dn-sync` and other crates that aren't built yet. Each is its own work, by its owner, before the step that needs it (§7).

| Prerequisite | State on `main` today | Needed by |
|---|---|---|
| **The Relay route of `dn-sync`** (dn-sync §10.2, §14 step 5): sync mailboxes, grants, padding to buckets, chunking, catch-up after TTL | Not built. `dn-sync` has the paired channel, Relay pairing (`relay_pair.rs`, behind the `PairingRelay` trait) and calls (`node_call.rs`), but no sync mailbox | Step 7 |
| **Blobs** (dn-sync §10.3, §14 step 6) | Not built (`envelope::seal_blob` serves snapshots only) | Step 11b (project files) |
| **Artifact version ids** (dn-sync §6.4) | Not done. `dn-artifacts` numbers versions with `n` and `parent_n` | Step 11c |
| **Definition versions as records** (`definition_version`, ADR-0035 §2) | `dn-data` keeps up to 32 earlier versions inside the definition record (`MAX_VERSIONS`) | Step 11d |
| **ADR-0016 Amendment C** | Its header still says proposed; this plan hasn't verified whether its security review happened | Step 7 (§4.4) |
| **ADR-0035 itself on `main`** (#1155), with the ADR index row | Open | This plan's merge |
| **`docs/security/shared-spaces.md`**, from ADR-0035 Appendix A | Not written | Step 0, before step 3 merges |

## 2. Crates and modules

### 2.1 Where the code goes

**Space groups live in `dn-sync`** (ADR-0035 Consequences), in a new module tree, `dn_sync::space`. **The device group is unchanged:** its types, tables and wire formats stay as they are. A test checks that a device-group round trip is byte-for-byte the same after each step.

| Module (new) | Holds |
|---|---|
| `space/mod.rs` | `SpaceId` (a `GroupId`), `MemberId` (16 random bytes), `Role`, the label table (§3.6) |
| `space/identity.rs` | `SpaceIdentity`: an Ed25519 and an X25519 key pair per space, and the pending identity of a joiner (§3.4) |
| `space/value.rs` | The space value rule (§3.2) |
| `space/chain.rs` | The space chain: entry types, building and signing (steward side), checking and folding into state (every device), fork detection |
| `space/role.rs` | The ADR-0035 §7 permission table as one pure function, `allows(role, op) -> bool` |
| `space/verdict.rs` | The ADR-0035 §8 verdict: a pure function of a change and a chain prefix (§3.3) |
| `space/checkpoint.rs` | The canonical state and its digest (§5), the base, replay, and undo |
| `space/request.rs` | Signed requests (`dn-space-request v1`), the steward's nonce table, `replaces`, resending and refusals |
| `space/invite.rs` | Invitation links, the joiner's reply, the check phrase and the welcome |
| `space/steward.rs` | The steward loop: read requests, check, write entries, wrap keys, write checkpoints, deliver |
| `space/mailboxes.rs` | Descriptors, grants, renewal and rotation for the space's mailboxes (§4) |
| `space/relay.rs` | The `SpaceRelay` trait (§2.4) |
| `space/fanout.rs` | Delivering to every other member device, epoch-signal fetches, re-sealing (§3.5) |
| `space/items.rs` | Which records belong to which space (§2.5) |
| `space/store.rs` | The `sync_space_*` tables (§2.3) and their migrations |

### 2.2 Reused and new

| Piece | Reused as is | Changed or new |
|---|---|---|
| HLC (`hlc.rs`), vectors (`change::Vector`) | Yes | Encoded as fixed-width hex in canonical JSON (§3.2) |
| Change and `Op` (`change.rs`) | `Op` and the field rules | **Change version 2** for spaces, with `head` and `head_pos` (§3.2). Version 1 stays for the device group. A space refuses version 1 and the device group refuses version 2 |
| Envelope seal and open (`envelope.rs`) | The seal: HKDF, AES-256-GCM, associated data `"dn-sync v1" ‖ group ‖ epoch`, header layout | **Not unchanged.** `seal` requires `change.epoch == key.epoch` and `open` refuses `change.epoch != header.epoch`. Re-sealing needs a version 2 rule: envelope epoch ≥ the change's signed epoch (§3.5). The device group keeps the strict check |
| HPKE to one device (`seal.rs`) | Yes | New `info` labels (§3.6) |
| Signed messages (`signed.rs`) | The label line, canonical JSON, the transaction shape | **Generalised:** today a message names a `node` and its signer is looked up in `sync_devices`, with nonces kept 20 minutes and 128 per signer. Space requests look the signer up in the space chain, keep nonces until `expires_at` (up to 7 days), and have their own per-signer cap (§3.7) |
| Membership chain (`membership.rs`) | `Entry` (exact bytes plus signature), its hash, chaining by hash, `MAX_ENTRIES`, fork detection | **New entry types and state** (ADR-0035 §3 says new code): members with roles, devices under members, cutoffs, checkpoints, request answers |
| `Handover` (`membership/role.rs`) | The idea: the old holder signs, and the target agreed | The space version keeps the old steward as a member, where ADR-0025's retires the old Node. The target's acceptance is part of the entry (§3.1). **`Takeover` waits for Open question 3** (§9) |
| Records and scan-then-apply (`records.rs`) | The merge rules and scan-then-apply | Space-scoped state (§2.3); items scoped by `space/items.rs` (§2.5); keep-both for file content; refusal counts |
| Inbox (`inbox.rs`) | Gap-free numbering, held changes, limits | Space-scoped. New held reasons (§3.3) |
| Snapshots (`snapshot.rs`) | Chunking (`CHUNK_BYTES`), sealing under a label, install in one transaction | A space's first copy comes from any member, and is accepted only against a checkpoint digest (§5). Compaction keeps every change after the latest checkpoint (ADR-0035 §8) |
| Canonical JSON (`dn-plugin-api::canonical`) | For requests and entries, with u64 values as hex strings | It accepts integers up to 2^53 − 1 only. The digest uses it only after the value rule (§3.2) |

### 2.3 Storage

The device group's tables (`sync_membership`, `sync_vector`, `sync_inbox`, `sync_fields`, `sync_conflicts`, `sync_purged`, `sync_acks`, `sync_snapshot`, …) hold **one** group: none has a group column. A device in five spaces holds six groups (ADR-0035 §1).

**Recommendation:** new tables prefixed `sync_space_`, each keyed by space id first:

| Table | Holds |
|---|---|
| `sync_space_chain` | The space chain |
| `sync_space_inbox`, `sync_space_vector` | Changes and vectors |
| `sync_space_held` | Held changes, with their reason |
| `sync_space_fields`, `sync_space_conflicts`, `sync_space_tombstones` | Records state |
| `sync_space_base` | The state at the latest verified checkpoint |
| `sync_space_log` | Changes kept since that checkpoint |
| `sync_space_mailboxes` | Peers' descriptors and grants, and this device's own mailboxes |
| `sync_space_requests` | Outgoing requests to resend; on the steward, also the nonce table |
| `sync_space_refusals` | Counts per member |
| `sync_space_items` | Which records belong to which space (§2.5) |
| `sync_space_secrets` | An index of the secret names this device holds for each space (§3.4) |

They are added through `dn_sync::migrations()`.

**To keep one copy of the merge logic,** the SQL in `records.rs` (1,861 lines) and `inbox.rs` (759 lines) moves behind a small `Scope` value that names the table set and, for spaces, the space id. That is its own PR with no behaviour change (step 1a).

**At rest,** space data follows the same rules as the rest of the device's synced data (ADR-0007; on a Node, dn-sync §9.5). **It is not sealed under the space key**, which rotates.

### 2.4 Crate edges and the Relay

- **`dn-relay` depends on `dn-sync`,** so `dn-sync` can't call `dn-relay`'s client. As with `PairingRelay`, `dn-sync` defines a **`SpaceRelay`** trait: create, fetch, acknowledge and close a mailbox, and deliver with a grant. `dn-relay`'s `client::restricted` implements it.
- **Typed errors:** `Full`, `NoGrant`, `Closed`, `Expired`, `TooLarge`, `Unreachable`. Each is shown or retried as its own case; none is swallowed.
- **One relay session per space:** no connection, token or client id is shared between a device's spaces, or with its device group, so the Relay can't link them by session.
- `dn-sync` has an **in-memory implementation** from step 1b, so the steps before step 7 test over it. One integration test (step 7) runs over the real `dn_relay::store::Store`.
- **The adapters for artifacts and definitions live in `apps/desktop`.** `dn-artifacts` and `dn-data` don't depend on `dn-sync`, and the app already depends on all three. This avoids new workspace edges.
- If a step finds it needs one anyway, the edge is added to `docs/dependencies.md` and named to the maintainers.

### 2.5 Which records belong to a space

- **A space's items are listed in `sync_space_items`** (space, collection, id). The list is owned by `dn-sync`, so no crate's own tables change for membership.
- **Sharing a project** lists the project, its files, the artifacts made in it and its definitions.
- **New items** made in a shared project are listed when they are created, by the app, through one `dn-sync` call.
- **The device group's adapters skip listed items.** A space item is never also a device-group change, so another member's content is never re-authored as this device's change.
- **Incoming space changes don't echo:** applying one records its write in the space's own `sync_space_fields`, so the next scan sees no local edit.
- **Consequence for devices that aren't members** is part of Open question 12 (§9).
- **Leaving or being removed:** the space's items are **never returned to the device group**, because that would re-author other members' content as this person's own changes. Otherwise the plan follows the ADR: an honest client **offers to delete** the space's data (ADR-0035 §6), and step 9 builds that offer. What happens when the person declines (keep a private, unsynced copy, or nothing else is offered) is Open question 13, listed for the owner (§9). Either way, content from other members stays tainted (ADR-0033 §3.5).
- **Stopping sharing** a project for everyone isn't designed here.

### 2.6 Other crates

| Crate | Change |
|---|---|
| `dn-store` | `sync_rows` lists rows by id set, so a space adapter reads only its items. Project files' content moves to blobs (§1) |
| `dn-artifacts` | dn-sync §6.4 (§1) |
| `dn-data` | `definition_version` as an append collection (§1) |
| `dn-secrets` | **A change, for the maintainers:** a `SecretKind` for space keys, or the flat names in §3.4 under `DeviceKey`. Today ids allow `[A-Za-z0-9-_.:]`, at most 128 characters, a slash only for add-ons, and the store has no list or rename |
| `dn-node` | A Node can be a space's steward: it runs `space::steward` for the spaces it stewards (step 6). No jobs run for a space |
| `dn-relay` | Implements `SpaceRelay` (step 7). No server change is planned; step 7 confirms the caps (§4.3) |
| `dn-core` | Only if the app needs space types in its contracts. Any such change cites ADR-0035 and goes to the maintainers first |
| `apps/desktop` | The adapters (§2.4), the screens (§6), the commands, and tainting content from other members (ADR-0035 §2) |

**New third-party dependencies: none.** Phase 1 uses only primitives already in `dn-sync`: HPKE, Ed25519, X25519, SHA-256, HKDF, AES-256-GCM and canonical JSON. A CRDT or an MLS library would be new; neither is in phase 1. A step that finds it needs a crate stops and lists it for the owner.

## 3. The data model

### 3.1 Space chain entries

**Every entry** is canonical JSON, signed by the steward's space identity, and stored as its exact bytes and signature. Its hash is SHA-256 over the bytes and the signature.

**Common fields:**

| Field | Meaning |
|---|---|
| `v` | Format version, 1 |
| `space` | The space id |
| `pos` | 0 for `Create`, then +1 per entry |
| `prev` | Hash of the entry at `pos − 1` (absent for `Create`) |
| `steward` | The signer's space identity public keys |
| `at` | The steward's HLC time, as hex (§3.2) |
| `answers` | For an entry that answers a request: the request's hash and the nonce it applied |

**Each entry type's own fields:**

| Entry | Its own fields | Checks every device applies |
|---|---|---|
| `Create` | `epoch: 0`; `owner` (member id, name); the steward's device record (as in `AddDevice`); the **request mailbox descriptor**; `org: null` | Only at position 0. Phase 1 refuses a non-null `org` |
| `AddMember` | `member` (id, display name, role); `invited_by` | The id is new; the role is one of the four |
| `AddDevice` | `member`; `device`: space identity keys, kind (`desktop` or `node`, plus `phone` only if Open question 12 allows) and sync mailbox descriptor; `key`: the current epoch's key wrapped to it | The member exists and isn't removed. The keys appear nowhere else in the chain. The member's devices stay under the per-member cap (§4.3). The wrap is for this device and epoch |
| `SetRole` | `member`; `role`; `cutoffs`: each of its devices' last `seq` under the old role | Last-owner rule; the steward's own member needs a `Handover` first (ADR-0035 §3) |
| `RemoveDevice` | `device`; `requested_by`; `last_seq` | Exists, not removed. **Not the steward's own device** (it hands over first). A `Rotate` must follow |
| `RemoveMember` | `member`; `requested_by`; each device's `last_seq` | Last-owner and steward rules. A `Rotate` must follow |
| `Rotate` | `epoch` (+1); `keys`: the new key wrapped to every remaining device; the **new request mailbox descriptor** | The epoch rises by exactly one. One wrap per remaining device, none for a removed one |
| `Checkpoint` | `vector`; `digest`; `records` (a count) | Right after each `Rotate` and each cutoff. Its vector covers each cutoff's `last_seq` |
| `Handover` | `to`: the new steward's space identity; `accepted`: the target's signature over this space, `pos` and its own keys; the **new steward's request mailbox descriptor** | The target is **another owner's device** (ADR-0035 §3), not removed, and its acceptance verifies. From the next entry on, the new steward signs. Handing over between one owner's own devices (for example to their new Node) is a question for the owner (§9) |

**A stolen steward device.** `RemoveDevice` can't target the steward's own device, and only the steward signs a `Handover`. So **a stolen steward device can't be revoked until Open question 3 (lost steward) is answered**: its holder keeps the steward key. Appendix A's "revoke the device; re-key" applies to every other device. This is stated on screen 5 and in the risks (§8).

**Ordering a device enforces:**
- A removal is followed by `Rotate`, then `Checkpoint`. Any other cutoff is followed by `Checkpoint`.
- After a `Handover`, the next entry is the new steward's.
- Two valid entries at one position are a fork, and sync stops.

**Wrapping:**
- The space key is wrapped with HPKE base mode, with `info = "dn-space v1 key" ‖ space ‖ epoch` and the recipient device id as associated data.
- There is no `earlier` list (ADR-0035 §4.1).

**Delivery:** chain entries are sealed to each device's space identity with HPKE, not with the space key (§3.6).

**Equivocation** (ADR-0035 §5.1, dn-sync §9.3):
- **Only signature-valid pairs count.** Two different changes with one (author, `seq`) are equivocation only when **both signatures verify** against the author's key in the chain. A change held under `WaitChain` whose signature can't be checked yet (its author's key is in an entry this device hasn't fetched) is never paired; once the chain reaches its `head` and the signature fails, it is **discarded as forged**, without advancing the vector or counting against anyone. So a member can't suppress another member's (author, `seq`) by planting a fake.
- A device holding two signature-valid changes with one (author, `seq`) holds both and sends the evidence to the steward by request.
- **Which entry records the steward's choice is not in ADR-0035 §3's list.** It goes to the maintainers as an ADR gap (§10). Until it is decided, the space shows the conflict and applies neither.

### 3.2 Changes, values and encoding

**A space change** is `Change` at **version 2**, with two more signed fields:
- `head`: the hash of the chain entry the author had applied last;
- `head_pos`: that entry's position.

They are only the author's claim (ADR-0035 §8 step 1).

**Encoding (plan rule).**
- Every u64 that isn't bounded below 2^53 (`hlc`, `seq` and `pos` in canonical forms) is written as a 16-character lower-case hex string. This is because `canonical_json` accepts integers up to 2^53 − 1 only, and an HLC is about 2^56.

**The space value rule (plan rule).**
- A field value in a space change must be encodable by `canonical_json`: strings, booleans, null, integers in range, arrays and objects. So **no floats and no integers beyond 2^53 − 1**.
- A change with any other value is **refused whole** as malformed. Like any refusal, it counts as applied with no effect.
- Without this rule, one member writing `1.5` would leave every honest device unable to compute a digest.
- Apps that need a number with a fraction store it as a string. This is checked against the collections in step 11.
- **The rule is also enforced when a change is made:** scan refuses to emit a change that breaks it, keeps the local edit unsynced, and shows "This change can't be shared: ‹field› holds a value spaces can't sync." So an honest device never diverges from the others, and never collects a refusal for it.

### 3.3 The verdict

**`verdict(change, chain, prefix) -> Verdict`** is pure in the change and the chain up to `prefix`. Its outcomes:

| Outcome | When |
|---|---|
| `Drop` | The author isn't a device in the chain at `head`. The change is dropped **without** advancing any vector, so a member can't mint author ids that grow the vector. The drop is counted locally, for diagnostics and rate limiting |
| `Hold(WaitChain { pos })` | This device's chain doesn't reach `head_pos`, and `head_pos` is within the plausibility bound (below). It fetches. This is the only kind of hold |
| `Refuse { reason }` | Counts as applied with no effect, and is counted against its author. Includes a `head` that differs from this device's steward-signed entry at `head_pos` (below) |
| `Accept` | — |
| `Fork` | Two steward-signed entries at one position, whether from the chain or produced by an author. Sync stops |

**A head that doesn't match (ADR-0035 §8 step 1, read deterministically).**
- A device whose chain reaches `head_pos`, and whose steward-signed entry there isn't `head`, **refuses the change at once**. The refusal counts as applied (step 5), so the author's later changes aren't stalled behind it, and it is counted against the author.
- The device still asks the author for the steward-signed entry it claims. That answer is only used to **detect a fork**: if the author produces a second valid steward-signed entry at that position, sync stops. The refusal is never reversed by waiting.
- So the verdict depends only on the change and the chain, on every device, the steward included, and no checkpoint is needed to end it.

**Bounds on held changes.** Only `WaitChain` holds, and it is bounded two ways, so no member can fill a device:
- **Plausibility:** a change whose `head_pos` is more than `MAX_HEAD_AHEAD` positions beyond this device's chain length (proposed: 64) is **dropped without advancing the vector**, and triggers one chain fetch. Once the chain catches up, it arrives again through the gap resend (dn-sync), so an honest change is delayed, never lost.
- **Per space:** at most `MAX_HELD_PER_SPACE` held changes (proposed: 10,000, or 64 MiB), on top of the inbox's per-author limits. When full, newly held changes are dropped the same way, and the space shows "Waiting for membership updates from ‹device›".
- **Eviction after a fetch:** after every successful chain fetch, held changes whose `head_pos` is still beyond the fetched tip are **evicted** (dropped without advancing the vector). The chain answered, so they claim a position that doesn't exist; an honest one arrives again through the gap resend. So junk can't fill `MAX_HELD_PER_SPACE` for good.
- Both constants are proposed in step 3 for the maintainers to confirm.

**The other steps** follow ADR-0035 §8 steps 2 to 5, all judged against the chain up to `prefix`:
- the role is the role at `head`;
- a cutoff whose `last_seq` is below the change's `seq` lowers it;
- nothing raises it;
- every operation goes through `role::allows`.

**Monotonic:** for a fixed change, learning more of the chain never raises its role. A verdict can move from `Accept` to `Refuse` only through a back-dated cutoff (handled by undo), never from `Refuse` to `Accept`.

**Undo:**
1. A cutoff refuses a change this device already applied.
2. The device restores the state at the checkpoint written right after that cutoff, and reapplies the kept changes after it.
3. If its base is already past that checkpoint, it **fetches the records at that checkpoint** from any member and verifies them against the digest (ADR-0035 §8).

While no member can serve them, the space shows "Not caught up with ‹member›'s role change yet" and keeps the changes held. It never guesses.

### 3.4 Per-space keys and secret names

**Proposed names** under the existing `DeviceKey` kind (flat, within `dn-secrets`' character set and 128-character limit), pending the maintainers' choice in §2.6:

| Secret | What | Made by |
|---|---|---|
| `device/space.<space hex>.identity` | The device's space identity | Each device, on creating or joining |
| `device/space-pending.<invitation hex>.identity` | A joiner's identity before it knows the space id: the link carries no space id | The joiner. **Copied** to the space name on the welcome, then deleted (the store has no rename) |
| `device/space.<space hex>.epoch.<n>` | The space key of epoch `n` | The steward; others unwrap it |
| `device/space.<space hex>.sync.<mailbox epoch>` | This device's sync mailbox key pair | Each device, on every rotation |
| `device/space.<space hex>.request.<mailbox epoch>` | The request mailbox key pair | The steward |
| `device/space-invite.<invitation hex>` | The one-time invitation key pair | The inviting device; deleted when answered or expired |

- **An index.** The store can't list, so `sync_space_secrets` records every name in use per space. Leaving a space, and "Delete all local data", delete exactly those, after the leave request is sent (ADR-0035 §6).
- **The space device id** is the `DeviceId` made from the space identity's public keys, as `identity.rs` makes one. So a device has a different id in each space.
- **The long-term identity** vouches for a space identity only inside the person's own device group, when a second device joins (ADR-0035 §4.2).
- **A join whose space id already exists on this device is refused.**

### 3.5 Fan-out, the epoch signal and re-sealing

**Fan-out:**
- A change goes to every other current member device's sync mailbox.
- Between a person's own devices it may go over the paired channel instead.
- **The device that asked for a removal stops delivering to the removed devices at once** (ADR-0035 §6 step 1).

**The epoch signal:**
- An envelope whose clear epoch is newer than any this device knows is held. The device fetches the chain by request.
- **Fetches are limited (plan rule):** one per new epoch value, with back-off, and an epoch more than one above the highest known is fetched once and then ignored from that sender until the chain arrives.
- So a member can't make every device hammer the steward.
- **Chain entries the steward pushes** (§4.1) bypass this back-off: they are signed by the steward and checked on arrival, so a forged epoch from a member can't use up the budget that real entries need.

**Re-sealing:**
- The version 2 envelope rule is **the change's signed epoch ≤ the envelope epoch**, and **the signed epoch ≤ the chain's epoch at the change's `head`** (a change can't claim an epoch its own head didn't have). The receiver opens with the envelope epoch's key, and checks the author's signature against the author's key **from the chain at `head`** (not from the epoch).
- A re-sealed change keeps its change hash, so duplicates are still recognised. Its envelope hash differs.
- An envelope sealed under an epoch this device doesn't have yet is held, never opened with a guess.

### 3.6 Labels

Every sealed or signed kind has its own label, and each label binds the space id. A test opens each kind under every other label and expects failure.

| Kind | Primitive | Label (`info` for HPKE, label line for signatures) | Also bound |
|---|---|---|---|
| Space key wrap | HPKE | `dn-space v1 key` ‖ space ‖ epoch | Recipient device id as associated data |
| Chain entry delivery | HPKE | `dn-space v1 chain` ‖ space | Entry `pos` as associated data |
| Welcome | HPKE to the joiner | `dn-space v1 welcome` ‖ space | Invitation id |
| Invitation reply | Ed25519 by the joiner's (pending) space identity, then HPKE to the one-time key | Signature `dn-space-join v1`; seal `dn-space v1 join` | Invitation id; padded to 4 KiB (ADR-0035 §4.2) |
| `Handover` acceptance | Ed25519 by the target's space identity | `dn-space-accept v1` | Space id, `pos`, the target's keys |
| Check phrase | Hash | `dn-space v1 check` | One-time key, joiner's keys |
| Request | Ed25519 signature | `dn-space-request v1` | `space` in the body |
| Refusal, `superseded`, chain-fetch answer | Ed25519 by the steward's space identity, then HPKE to the device | Signature `dn-space-answer v1` ‖ space ‖ request hash; seal `dn-space v1 answer` ‖ space | Request hash. HPKE base mode doesn't authenticate the sender, so the steward's signature inside is what a device trusts (ADR-0035 §3, "signed refusal"). An answer from a former steward counts only if the request it answers was handled before that steward's `Handover` |
| Rotation record (new mailbox descriptors and grants) | Ed25519, then sealed with the space key | `dn-space-record v1` ‖ space ‖ epoch | — |
| Mailbox descriptor | Ed25519 by the space identity | `dn-space-mailbox v1` | Space id, device id, descriptor `epoch`, `relay` |
| First copy (records at a checkpoint) | Sealed with the space key | `dn-space v1 copy` ‖ space ‖ epoch | Checkpoint `pos` |
| State digest | SHA-256 | `dn-space v1 state` | §5 |
| Envelope (changes) | As dn-sync §7.2 | `dn-sync v1` ‖ space ‖ epoch | Unchanged label; version 2 change format |

### 3.7 Requests

- **Shape:** ADR-0035 §3's request shape, signed by the device's space identity. The signer is looked up in the space chain.
- **Times.** `signed_at` may be at most 10 minutes ahead of the steward's clock (clock skew, as ADR-0014 §6a's window). `expires_at` must be after `signed_at`, at most 7 days after it (ADR-0035 §3), and not yet passed. Anything else is refused. **There is no 10-minute bound into the past:** the steward may be offline for hours, and the request's own lifetime is the bound. This is a plan rule for the maintainers (§10).
- **The signer's role is judged at apply time,** against the steward's current chain, not the chain when it was signed. A request from a device that has since been removed, or a member since demoted below what the request needs, is refused.
- **The steward's nonce table** keeps (`signer`, `nonce`) until the request's `expires_at` (so at most 7 days and 10 minutes), with a per-signer cap. The cap is a constant to confirm in step 6.
- **Refusals are kept by nonce.** A refused request's (`signer`, `nonce`) is recorded with its reason until `expires_at`. A replay of that nonce gets the same refusal **whatever its request hash**, so a request refused for its role can't apply later after a promotion.
- **On `Handover`,** the old steward sends its nonce and refusal tables to the target, sealed to it, before signing; the target doesn't sign its first entry until it holds them. A request signed before the `Handover` entry's `at` and not in those tables is answered, signed, "Send again: the steward changed", and the sender signs it again for the new steward.
- **A request whose hash an entry already names** is answered from the chain.
- **`replaces`** works as in ADR-0035 §3. A stale one is answered `superseded`.
- **Refusals** go to the sender's sync mailbox (§3.6, "answer").

## 4. The Relay side

### 4.1 Mailboxes per space

| Mailbox | Kind | Owner key | Who may deliver | Lifetime | Rotated |
|---|---|---|---|---|---|
| **Invitation** | `OneMessage` | One-time key pair | Anyone with the link | Until the invitation's expiry (default 7 days) | Never; one per invitation |
| **Request** | `Restricted` | The steward's request key pair | Every member device, by grant to its space identity | 30-day TTL; grants renewed under 15 days left | On every removal, on `Rotate`, and on `Handover` (the new steward's) |
| **Sync, per device** | `Restricted` | The device's sync key pair | Every other member device | As dn-sync §10.2 | On every removal, by every remaining device |

- **The request mailbox descriptor** is steward-signed in `Create`, `Rotate` and `Handover` (§3.1), so no member can substitute it.
- **Grants for the request mailbox** go to each new device in the welcome, and to all devices in each rotation record.
- **At rotation, the old request mailbox stops taking deliveries.** The steward revokes every grant on it at once, so a removed device loses its grants immediately (ADR-0035 §3). The steward then only **drains what it already holds**, for up to 7 days (the longest request lifetime), and keeps its key until then. Requests found there are judged like any other: one from a device removed since signing is refused by the role check.
- **The steward pushes chain entries.** Every new entry is delivered to each current device's sync mailbox, sealed to that device (§3.1). So a device that missed a rotation learns the new request mailbox without relying on the old one, and a chain fetch is a fallback, not the only path.
- **An invitation link used twice:** the second reply is refused by the one-message mailbox. The second joiner sees "This invitation was already used", and the owner sees that a reply was refused. That is the only sign that a link was intercepted, so both sides are told.

### 4.2 Descriptors and grants

- A descriptor has Amendment C1's shape `{id, x25519, ed25519, epoch, relay}`. **Its `epoch` is Amendment C1's descriptor epoch**, not the space epoch; the plan writes "descriptor epoch" wherever the two could be confused.
- **C1's epoch rules carry over:** a lower or different same-epoch descriptor is dropped, and so is one whose epoch is **more than a day ahead** of the receiver's clock.
- It is signed by the device's space identity under `dn-space-mailbox v1` (§3.6), so nothing links one device's spaces.
- **Descriptors travel only in authenticated places:** `AddDevice`, the welcome, and rotation records.
- **Grants** are the Relay's 136-byte form, with the receiving device's space identity as grantee. The receiver's checks are Amendment C1's, with "device list" read as "the space chain".

### 4.3 Caps and fan-out

- **Fan-out.** Each change goes to `m·d − 1` mailboxes.
- **Relay limits.** The Relay's restricted limits today are 1 MiB per message, 10,000 messages and 256 MiB per mailbox. Step 7 checks them against a member offline for 30 days, a burst of edits, and the request mailbox under load. A full mailbox is reported, never ignored.
- **The request mailbox can be filled by any member,** because every member holds a grant (that hides who the owners are, as the ADR intends). Two defences:
  - each member device's requests are rate-limited by honest clients;
  - the steward drains the mailbox on every wake.

  Step 7 tests that a flood from one member doesn't keep a removal request from landing. A removal asked from the steward's own device needs no mailbox at all. If the Relay's caps can't guarantee that, it goes to the maintainers as a risk (§8).
- **Size limits.** Two constants: the largest space (Open question 6) and devices per member. Both are proposed in step 7 for the owner to confirm (§9). Invitations and `AddDevice` past them are refused with a plain message.

### 4.4 What depends on ADR-0016 Amendment C

| Part | Needs Amendment C? |
|---|---|
| Delivering to a mailbox on **another Relay** (`relay` in the descriptor) | **Yes** (C1). Without it, every member of a space must use the same Relay (ADR-0035 §5.1) |
| The descriptor epoch rule against replayed rotations | **Yes** (C1) |
| Grant checks on receipt and renewal by the issuer | Uses C1 and C3. The grant format itself is ADR-0016 §1 |
| Grantee keys visible per delivery | C6; ADR-0035 §9 counts it |
| Invitation and request mailboxes, sealing, chains, verdicts, checkpoints | No |

**Recommendation:** the owner accepts or amends Amendment C before step 7. If it isn't accepted, phase 1 follows the ADR's own rule, that every member uses the same Relay, and a joiner on another Relay is told why before joining.

## 5. The checkpoint digest

`snapshot.rs` has no digest, and its JSON isn't canonical. Phase 1 adds one.

### 5.1 The canonical state

The **canonical state of checkpoint C** (at chain position `p`, vector `V`) is the state that results from applying exactly the changes in `V`, **each judged with the verdict under the chain prefix before `p`**. It is one canonical JSON object:

```
{
  "v": 1,
  "space": "<space id>",
  "pos": "<p, hex>",
  "prev": "<hash of the entry at p − 1>",
  "vector": { "<device id hex>": "<seq, hex>", … },
  "records": [ … sorted by (collection, id) … ],
  "conflicts": [ … sorted by (collection, id, field, author, seq) … ],
  "tombstones": [ … sorted by (collection, id) … ]
}
```

- **Records:** each is `{collection, id, fields}`. `fields` is sorted by name; each value carries `{value, author, seq, hlc}`, with `seq` and `hlc` in hex (§3.2). Values pass the space value rule.
- **Blobs** appear by SHA-256 only.
- **Binding `pos` and `prev`** ties the state to the chain prefix it was judged under.
- **Left out:** anything only one device has (unsent edits, local settings, its clock), refusal counts, held changes and the knowledge index.

**The digest** is `SHA-256("dn-space v1 state" ‖ 0x0A ‖ canonical_json(state))`.

**Why it is the same everywhere:** the merge rules are deterministic in the set of applied changes (dn-sync §6), a refusal applies with no effect, and verdicts are judged under one fixed prefix. A later back-dated cutoff can't change what checkpoint C means.

### 5.2 Computing it: from the base and the log, never from live rows

`sync_space_fields` stores a value's hash, and a live row may hold an unsent local edit. So the canonical state is always **rebuilt from the base plus the kept changes in the log**, never read from the app's tables. This holds for the steward and for every verifier.

The steward writes a `Checkpoint` at its **applied vector**:
- **What V can contain:** vectors have no gaps, so V never includes a held change or anything after it from the same author.
- **When:** right after every `Rotate` and every cutoff; when it has applied enough changes since the last (Open question 5; step 5 proposes a starting value for the owner to confirm); and when asked, **at most once per 10 minutes per space** (proposed); further asks within that time are answered with the latest checkpoint.

### 5.3 The base and verification

Every device keeps a **base** (the canonical state at the latest checkpoint it verified) and every change after it (`sync_space_log`).

**When a `Checkpoint` C′ at (`p′`, `V′`) arrives:**

| Situation | Outcome |
|---|---|
| This device lacks some change in `V′` | **Pending**, not a mismatch. It fetches the missing changes from any member and tries again |
| The missing changes are no longer held by any member (every log trimmed past them) | It adopts the records at the latest checkpoint as a new device does, digest-checked (below). Its own unsent edits stay in its outbox and are scanned again on top |
| A cutoff between the base's `pos` and `p′` lowers the role for a change already folded into the base | **Never replay.** It takes the undo path: fetch the records at the checkpoint written after that cutoff and verify them (§3.3) |
| It has them all | It replays them onto the base, judging each under the prefix before `p′`. |
| The digest matches | This becomes the new base. Changes covered by `V′` may leave the log |
| The digest doesn't match | Sync for the space stops and says so (screen 12). Either this device applied something the steward didn't, or the steward signed a false digest (ADR-0035 §8) |

**A new device:**
- It receives the records at the **latest checkpoint in the chain it holds** (at or after the welcome's), from any member, in 1 MiB chunks.
- It accepts them only if its recomputed digest matches.
- A sender that only holds a newer base sends that one, if the chain has a checkpoint for it.

**Cost:** linear in the records for a digest, and in the changes since the last checkpoint for a replay. An incremental digest is left to Open question 5.

## 6. Screens (listed only; the Design System designs them)

**Sharing and joining**
1. Share a project: which Relay, what the Relay sees (ADR-0035 §9), who the steward is.
2. Invite a person: name, role, expiry, the link, the steward's identity.
3. Join a space: what the link says (no space name), the check phrase, the Relay notice, and "This invitation was already used".
4. Confirm the check phrase: the owner's side. **Skipping it is a separate, deliberate action,** with the ADR's warning.

**Membership**
5. Members and roles: members, devices, roles, the steward, "Hand over the steward role", refusal counts.
6. Remove a member: ADR-0035 §6's wording, the live count of devices not caught up, and the last-owner and steward rules.
7. Removed from a space: the offer to delete it (Open question 13).
8. Leave a space; the spaces part of "Delete all local data".

**Sync state**
9. Held changes:
   - "‹n› changes from ‹member› are waiting for membership updates from ‹device›";
   - "Membership changes wait for ‹device› to come online";
   - the undo notice;
   - "Not caught up with ‹member›'s role change yet".
10. Sync stopped: a fork, a digest mismatch or an unresolved duplicate (equivocation), what each means, and what to do.
11. Space activity: every chain entry in words, so the steward's actions are visible.

**Content**
12. Conflicts: keep-both for text and files, and artifact and definition forks.
13. Definition edit warning (ADR-0035 §5.3).
14. Space settings: share links off, with the honest limit.

## 7. Build order

Each step is one PR with its tests, in the existing `dn-sync` style (seeded random orderings, no new test dependency). The device group's tests run unchanged in every step. **Adversarial cases from ADR-0035 Appendix A are in bold.** Each step gets a code review and a security review, with the findings in its PR.

| # | Step | Tests |
|---|---|---|
| 0 | **Threat document** `docs/security/shared-spaces.md` from Appendix A, with the phase 1 test map; the ADR-0014 §2 note on per-space identities | Review by the maintainers |
| 1a | **`Scope` refactor** of `records.rs` and `inbox.rs`, no behaviour change | Device-group tests unchanged; byte-for-byte round trip |
| 1b | **Space storage and identities.** `sync_space_*` tables, `SpaceId`, `MemberId`, `SpaceIdentity`, the secret names and index, the value rule, the `SpaceRelay` trait with typed errors and an in-memory implementation | **Two spaces in one database don't see each other's rows. Nothing is shared between a device's spaces, or with its device group: identity keys, device ids, mailbox ids and labels all differ.** Pending identity copied and deleted on welcome. A join for a space already held is refused. Leaving deletes exactly the indexed secrets. Values: floats, 2^60 integers and the maximum HLC are refused or hex-encoded as specified. **`SpaceRelay` and its in-memory implementation:** each typed error is raised and handled; two spaces on one device use separate relay sessions (no shared connection, token or client id) |
| 2 | **The label table and the space chain.** Labels (§3.6), entry types, signing, fold and checks, `Handover` with acceptance, ordering rules, per-device delivery | Cross-label test: each kind fails to open under every other. Each entry's checks. **A fork stops sync. An entry not signed by the current steward is refused. Removing or demoting the steward's own member, or removing the steward's own device, without a `Handover`, is refused. A `Handover` without the target's acceptance is refused. The last owner can't leave or be demoted. A cutoff without its `Rotate` and `Checkpoint` is refused. A `Rotate` with a bad wrap for one device: that device reports "This device's key for ‹space› is wrong" and stops retrying; the others carry on. A back-dated cutoff is shown in the activity list** |
| 3 | **Changes v2 and the verdict.** `head`/`head_pos`, `role::allows`, `verdict` with a prefix, refusal counting, held reasons, unknown authors | Every row of the ADR-0035 §7 table, each role, allowed and refused. Convergence of three or more devices over many orders of changes and chain entries. **A promotion counts only for changes whose `head` includes it. A change whose `head` differs from this device's entry at `head_pos` is refused at once on every device holding that position, the steward included, and the author's next changes still apply. An author that then produces a second steward-signed entry at that position causes a fork. A `head_pos` beyond `MAX_HEAD_AHEAD` is dropped without advancing the vector and applies when **a simulated resend** delivers it again after the chain catches up (the real gap resend over the Relay is tested in step 7). After a chain fetch, held changes beyond the fetched tip are evicted, and the held count drops. A forged change held under `WaitChain` for a victim's (author, `seq`), then the real one: once the chain arrives the fake is discarded as forged, the real one applies, and no equivocation is raised. A flood of held changes stops at `MAX_HELD_PER_SPACE`. Verdicts are monotonic (property test: extending the chain never raises a role). A refused change advances the vector. A change with one forbidden operation is refused whole. A change from an unknown author is dropped without advancing the vector. A v1 change is refused in a space, and a v2 change in the device group** |
| 4 | **The canonical state and digest** | Equal across devices with the same set in different orders. Any change to a field, write, conflict or tombstone changes it. An unsent local edit doesn't enter it. **A cutoff written after checkpoint C doesn't break C's verification on a device that replays later** |
| 5 | **Checkpoints, base, verification and undo, and the first-copy format** (seal, chunk, verify; used by step 8), with a proposed checkpoint cadence for the owner. Tests run over the in-memory `SpaceRelay` | **A base that already holds changes a later cutoff refuses takes the fetch path, never a replay. A device whose missing changes no member still holds adopts the latest checkpoint and keeps its unsent edits. A tampered first copy (a record changed, added or removed) is refused. A digest mismatch stops sync. Checkpoint asks beyond the rate limit get the latest checkpoint, not a new one. A pending checkpoint (missing changes) fetches and retries, and isn't a mismatch. A cutoff that refuses applied changes undoes them, and reapplies the rest exactly, including when the base is past the post-cutoff checkpoint (fetch and verify).** Compaction never drops a change after the latest checkpoint |
| 6 | **Requests and the steward loop.** `dn-space-request v1`, the nonce table kept until `expires_at` with a per-signer cap, `replaces`, resend, signed answers, the steward loop in `dn-sync` (hosting in `dn-node` and the desktop is step 6b). Delivery runs over the in-memory `SpaceRelay` | **A refusal or `superseded` answer not signed by the steward is ignored, and the requester keeps resending. A replayed request is refused (nonce, expiry, request hash in the chain). A request from a signer removed or demoted since signing is refused at apply time. A refused request replayed with the same nonce but a different request hash gets the same refusal, also after a promotion. `signed_at` more than 10 minutes ahead, `expires_at` past, before `signed_at` or more than 7 days after it: each refused. After a `Handover`, the new steward refuses a replay of a nonce the old one saw, and asks for a re-signed copy of a request it has no record of. A stale `replaces` gets `superseded`. A viewer asking to invite is refused. A resend after the answer applies nothing twice.** Nonces past 20 minutes are still held for 7 days |
| 6b | **Hosting the steward** in `dn-node` and the desktop: when it runs, wake on new requests, what the person sees while it's offline | The steward loop runs on a Node and on a desktop; "Membership changes wait for ‹device› to come online" while it's off |
| 7 | **Space sync over the Relay.** The `dn-relay` implementation of `SpaceRelay`; sync and request mailboxes; descriptors, grants, renewal and rotation records; fan-out; the epoch signal with limits; re-sealing; the size constants for the owner | Delivery and catch-up through a fake Relay in `dn-sync`, and one test over the real Relay store. Gaps in `seq` noticed and resent after delay. **An envelope with a newer epoch is held and fetches once (no fetch storm from a forged epoch). A re-sealed change keeps its signature, opens under the v2 rule and is recognised as a duplicate. A re-sealed change whose signed epoch is above the chain's epoch at its `head` is refused. After a request-mailbox rotation, a request left in the old mailbox is still answered within the 7-day drain, a device removed by the rotation can't deliver to the old mailbox (its grant is gone at once), the real gap resend brings back a change dropped for `MAX_HEAD_AHEAD`, and a device that missed the rotation gets the new descriptor from the steward's push. Steward pushes arrive while a forged epoch has a sender in back-off. A descriptor epoch more than a day ahead is dropped. A delivery without a valid grant is refused. A lower or different same-epoch descriptor is dropped. A flood of requests from one member doesn't stop a removal request.** A full mailbox is reported. **The bytes the Relay stores contain no plaintext (no field value, name or label text)** |
| 8 | **Invitations and joining.** Links, the 4 KiB-padded reply, the check phrase, the welcome, the first copy, a member's second device | **Without a confirmed check phrase, a wrong joiner is caught by a mismatched phrase. A link used twice: the second reply is refused and both sides are told. The first copy uses step 5's format. A welcome not from the link's steward (or a `Handover` chain from it) is refused. A different chain shown to one joiner is detected as a fork when it meets a change whose `head` differs. A first copy that doesn't match is refused, whoever sent it.** An expired link is refused. A link holds no space name or member names |
| 9 | **Removal, leaving and rotation** | **The asking device stops delivering at once. After every remaining device applies a removal, nothing new opens for the removed member. Before that, a device that hasn't applied it still delivers to them (the ADR's window), and the count says so. Changes after a removed device's `last_seq` are refused. A removed device can't deliver to the new mailboxes. The steward hands over before its own member leaves** |
| 10 | **Equivocation**, once the maintainers settle the entry (§10) | **Two changes with one (author, `seq`) are both held, evidence reaches the steward, and the steward's choice converges everywhere** |
| 11a | **Item scoping** (`sync_space_items`) and the `project` and `space_setting` adapters; device-group exclusion | A listed item never appears in a device-group change. An incoming space change doesn't echo as a local edit. **An editor's edit of the project record or settings is refused** |
| 11b | `project_file` with blobs and keep-both content | Concurrent replacements keep both, as "‹file› (‹member›'s version)". Oversized blobs show "Too large to sync through the Relay" |
| 11c | `artifact` and `artifact_version` (after dn-sync §6.4) | Forks: "Edited by two people". **An editor's purge is refused; editors' trash and restore work** |
| 11d | `definition`, `definition_version` and `comment` | Versions append; the edit warning; comments in (clock, id) order; a commenter can mark only its own comment removed |
| 11e | **Untrusted content.** Taint and sandbox for content from other members | **Another member's content taints the chat it is read into (ADR-0033 §3.5). Another member's artifact runs sandboxed with network off** |
| 12 | **Screens**, after the Design System review, one PR per group in §6 | UI tests per screen. The removal wording matches ADR-0035 §6 |
| 13 | **Documents:** the privacy policy's Relay section (for the owner's approval); `docs/dependencies.md` for any workspace edge added | Review |

**The threat test map** (step 0) lists each row of ADR-0035 Appendix A that applies to phase 1 next to the steps above that cover it. Organisation, admin, directive and sign-in rows are phase 2.

**What can start now:** steps 0 to 6 need none of the §1 prerequisites: they test over the in-memory `SpaceRelay` from step 1b, and step 5 defines the first-copy format that step 8 uses. Step 7 waits for the Relay route and Amendment C; step 11 waits for blobs, artifact ids and definition versions.

## 8. Risks

| Risk | Mitigation |
|---|---|
| **The steward is a single point of trust and delay** (false checkpoints, back-dated cutoffs, delayed removals; a lost steward freezes membership; **a stolen steward device can't be revoked**) | Every entry visible (screen 11); `Handover` with acceptance in step 2; a lost or stolen steward needs Open question 3 |
| **The storage refactor breaks the device group** | Step 1a alone, no behaviour change, guarded by existing tests and a byte-for-byte round trip |
| **Digest disagreement** from a hidden non-determinism | The value rule, hex encoding, prefix-bound verdicts, rebuilding from base plus log, convergence tests; a mismatch stops loudly |
| **Undo cost** after a back-dated cutoff | A checkpoint after every cutoff, a cadence for the rest, undo measured in step 5 |
| **Requests lost in a mailbox rotation** | The old mailbox stops taking deliveries but drains what it holds for 7 days; the steward pushes chain entries; a step 7 test |
| **Request-mailbox flooding** by a member, aimed at blocking a removal | Honest-client rate limits, draining on every wake, a step 7 test; if the Relay's caps can't guarantee it, a lead decision |
| **Fetch storms** from forged epochs | One fetch per new epoch with back-off (§3.5) |
| **Relay caps and TTL** | Size constants (§4.3), full mailboxes reported, catch-up from any member |
| **The removal window is misunderstood** | Screen 6's wording and live count; the epoch signal shortens the window |
| **Metadata** | The clear space id and epoch tie mailboxes to a space (ADR-0035 §9). **Descriptors show each member's Relay address to every co-member,** so a person on a personal Relay can be linked across spaces by people who share two spaces with them. Both are stated on screen 1 |
| **Prerequisites slip** | Steps 0 to 6 need none of them |
| **Amendment C undecided** | A decision before step 7, or one Relay per space as the ADR states |

## 9. Open questions for the owner

ADR-0035 lists 13 open questions. This plan doesn't answer them. Here is when each is needed.

**Blocks building a step:**
- **9. History limits, for project files:** how many earlier versions of a file a space keeps. Needed for step 11b. Definitions already have a default (32, ADR-0035 §2), which stands unless the owner raises it.
- **12. Phones** as member devices in the first release. Decides whether steps 8 and 12 cover the phone app. Needed before step 8. **It also decides what the person's own phone shows:** a shared project reaches only member devices, so if phones can't be members, the phone stops showing a project once it is shared (screen 1 would say so).

**Blocks release to people, not building:**
- **3. Lost steward.** Phase 1 builds `Handover` only. Without a takeover rule, a lost steward means membership can never change again, and **a stolen steward device can't be revoked** (§3.1). This must be answered before phase 1 reaches people.

**Phase 1 builds on the ADR's stated default; the owner should confirm:**
- **6. Fan-out:** the largest space, and the devices-per-member cap. The ADR gives no number; step 7 proposes two for the owner to confirm before step 7 merges.
- **1. Steward placement:** the creating owner's Node, otherwise their desktop (ADR-0035 §3). The organisation-run Node is phase 2.
- **5. Checkpoint frequency:** after each `Rotate` and cutoff is fixed by the ADR; step 5 proposes a value for the rest.
- **13. Wipe on removal:** the ADR says an honest client offers to delete (§6), and step 9 builds that offer. **For the owner: when the person declines,** does the device keep a private, unsynced copy (still holding other members' content), or is deletion the only choice offered? Automatic deletion would change screen 7.

**Can wait until after phase 1:**
- **7. CRDT.** Phase 1 keeps both versions, as the ADR says.
- **8. Invitations by editors.** Phase 1 follows §7, owners only. Allowing editors later is additive.

**Phase 2 and later:**
- 2 (a Relay per organisation)
- 4 (admin countersignature; organisation steward)
- 10 (SAML bridge and SCIM receiver)
- 11 (guests)

**Also needed, not one of the 13:**
- a decision on **ADR-0016 Amendment C** before step 7;
- **Handover between one owner's own devices** (for example from a desktop to their new Node): the ADR says "another owner's device", which leaves a space with one owner unable to move its steward at all. Needed before step 2.

## 10. For the maintainers: plan rules and ADR gaps

These are mechanism choices this plan makes, or gaps in ADR-0035 it found. They need the maintainers' review; if any changes the ADR's meaning, it needs a new decision.

1. **The space value rule** (§3.2): space values must be canonical-JSON encodable, and a change with a float or an over-range integer is refused whole.
2. **Hex encoding** of u64 values in canonical forms (§3.2).
3. **A head that doesn't match** (§3.3): every device holding that position refuses at once; asking the author is kept only to detect a fork. This is ADR-0035 §8 step 1 read deterministically.
4. **Unknown authors are dropped** without advancing the vector (§3.3).
5. **Verdicts in a checkpoint are judged under the chain prefix before it** (§5.1), so a later back-dated cutoff can't break verification.
6. **Envelope epoch ≥ signed change epoch** for version 2 envelopes, so re-sealing works (§3.5).
7. **`Handover` carries the target's acceptance** and goes only to another owner's device, as the ADR says; `RemoveDevice` can't target the steward's own device, so a stolen steward device waits for Open question 3 (§3.1).
8. **The request mailbox descriptor is steward-signed in `Create`, `Rotate` and `Handover`** (§3.1, §4.1).
9. **Epoch-signal fetches are limited** (§3.5); chain entries the steward pushes bypass the limit.
10. **Gap: equivocation.** ADR-0035 §5.1 says the steward names the copy that stands, but §3's entry list has no entry for it. Step 10 waits for this.
11. **Gap: the space's Relay address is visible to co-members** through descriptors (§8). Not in ADR-0035 §9's list.
12. **`dn-secrets` names** (§3.4): a new `SecretKind`, or flat names under `DeviceKey`.
13. **The value rule is enforced when emitting** (§3.2), so an honest device never makes a change others refuse.
14. **Shared items never return to the device group** on leaving (§2.5); what else happens when the person declines deletion is Open question 13.
15. **Request times** (§3.7): `signed_at` at most 10 minutes ahead, no past bound beyond `expires_at`; the role is judged at apply time; refusals are kept by nonce; the tables move with `Handover`.
16. **Held-change bounds** (§3.3): `MAX_HEAD_AHEAD` and `MAX_HELD_PER_SPACE`.
17. **The old request mailbox takes no deliveries after rotation and drains what it holds for 7 days; the steward pushes chain entries** (§4.1).
18. **Equivocation counts only signature-valid pairs;** a held change that fails its signature once the chain arrives is discarded as forged (§3.1). **Held changes beyond the tip are evicted after a fetch** (§3.3).

**For the owner,** because each changes what people see or can do:
- rule 1 (no floats or integers above 2^53 in space data: a visible product restriction);
- rule 4 (a dropped unknown-author change is never counted against anyone);
- rule 9 (a forged epoch is fetched once, then that sender is in back-off);
- rule 14 and Open question 13 (keep versus delete when the person declines);
- a stolen steward device can't be revoked until Open question 3;
- Handover between one owner's own devices (§9).
