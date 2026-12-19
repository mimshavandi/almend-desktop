# Shared spaces, phase 1: design and build plan

**Status:** Draft for review · **Date:** 2026-12-19 · **Implements:** [ADR-0035](../adr/0035-shared-spaces.md) §11 phase 1 · **Builds on:** [dn-sync design](dn-sync.md), [ADR-0016](../adr/0016-demios-relay.md), [ADR-0014](../adr/0014-demios-node.md), [ADR-0025](../adr/0025-node-is-a-role.md)

This is a plan, not code. **Phase 1** shares one project between people over the Relay, with no organisation and no company sign-in:
- a steward, space chains and per-space identities;
- invitations confirmed with a check phrase;
- the four roles, enforced as in ADR-0035 §8;
- projects, files, artifacts and definitions, with keep-both conflicts;
- removal, stated honestly.

Organisations, directives, OIDC, SAML and SCIM are phases 2 and 3, and are left out here, except where phase 1 must leave room for them.

Section references such as "ADR-0035 §8" and "dn-sync §10.2" point to those documents. Screens are listed here only; their design goes through the Design System first.

## 1. What must exist first

Phase 1 builds on parts of `dn-sync` and other crates that aren't built yet. Each is its own work, by its owner, before the step that needs it (§7).

| Prerequisite | State on `main` today | Needed by |
|---|---|---|
| **The Relay route of `dn-sync`** (dn-sync §10.2, §14 step 5): sync mailboxes, grants, padding to buckets, chunking, catch-up after TTL | Not built. `dn-sync` has the paired channel, Relay pairing (`relay_pair.rs`) and calls (`node_call.rs`), but no sync mailbox | Step 6 |
| **Blobs** (dn-sync §10.3, §14 step 6): content by SHA-256, sealed, in 1 MiB chunks, up to 64 MiB through a Relay | Not built (`envelope::seal_blob` exists for snapshots only) | Step 9 (project files) |
| **Artifact version ids** (dn-sync §6.4): each version gets a UUIDv7 id and names its parent by id | Not done. `dn-artifacts` numbers versions with `n` and `parent_n` | Step 9 (artifacts) |
| **Definition versions as records**: `definition_version` as an append collection (ADR-0035 §2) | `dn-data` keeps up to 32 earlier versions inside the definition record (`MAX_VERSIONS`) | Step 9 (definitions) |
| **ADR-0016 Amendment C** (descriptor with `relay`, epoch rule, grant checks) | Proposed, not yet security-reviewed | Step 6 (see §4.4) |
| **`docs/security/shared-spaces.md`**, from ADR-0035 Appendix A | Not written | Before step 2 is merged (ADR-0035, intro) |

## 2. Crates and modules

### 2.1 Where the code goes

**Space groups live in `dn-sync`** (ADR-0035 Consequences), in a new module tree, `dn_sync::space`. **The device group is unchanged:** its types, tables and wire formats stay as they are, and a test checks that a device-group round trip is byte-for-byte the same after each step.

| Module (new) | Holds |
|---|---|
| `space/mod.rs` | `SpaceId` (a `GroupId`), `MemberId` (16 random bytes), `Role`, re-exports |
| `space/identity.rs` | `SpaceIdentity`: an Ed25519 and an X25519 key pair per space, kept in dn-secrets (§3.4) |
| `space/chain.rs` | The space chain: entry types, building and signing (steward side), checking and folding into state (every device), fork detection |
| `space/role.rs` | The ADR-0035 §7 permission table as one pure function, `allows(role, op) -> bool` |
| `space/verdict.rs` | The ADR-0035 §8 verdict: a pure function of a change and a chain (§3.3) |
| `space/checkpoint.rs` | The canonical state and its digest (§5), the base kept at the latest checkpoint, and replay and undo |
| `space/request.rs` | Signed requests (`dn-space-request v1`), the steward's nonce table, `replaces`, resending and refusals |
| `space/invite.rs` | Invitation links, the joiner's reply, the check phrase and the welcome |
| `space/mailboxes.rs` | The space's mailboxes: per-device sync mailboxes, the steward's request mailbox, the invitation mailbox; descriptors, grants, renewal and rotation (§4) |
| `space/fanout.rs` | Delivering a change to every other member device, epoch-signal fetches and re-sealing (§3.5) |
| `space/store.rs` | The `sync_space_*` tables (§2.3) and their migrations |

### 2.2 Reused and new

| Piece | Reused as is | Changed or new |
|---|---|---|
| HLC (`hlc.rs`), vectors (`change::Vector`) | Yes | — |
| Change and `Op` (`change.rs`) | `Op` and the field rules | **New change version 2** for spaces, with `head` and `head_pos` (§3.2). Version 1 stays for the device group |
| Envelope seal and open (`envelope.rs`) | Yes. The associated data is already `"dn-sync v1" ‖ group ‖ epoch`, so a space id as the group keeps space envelopes apart from every other group's | Re-sealing a change under the current epoch, keeping the author's signature (ADR-0035 §4.3) |
| HPKE sealing to one device (`seal.rs`) | Yes, with new `info` labels (§3.4) | — |
| Signed-message envelope (`signed.rs`) | The label, canonical JSON and nonce-table shape | New kinds `dn-space-request v1` (and in phase 2, `dn-space-directive v1`), signed with a space identity rather than a device identity |
| Membership chain (`membership.rs`) | `Entry` (exact signed bytes plus signature), its hash, chaining by hash, `MAX_ENTRIES`, fork detection | **New entry types and state** (ADR-0035 §3 says new code, not a reuse): members with roles, devices under members, cutoffs, checkpoints, request answers |
| `Handover` (`membership/role.rs`) | The shape (ADR-0025 §3) | A space `Handover` between owners' devices. **`Takeover` waits for Open question 3** (§8) |
| Records, adapters, scan-then-apply (`records.rs`) | The merge rules (last write wins, keep both, append, tombstones) and scan-then-apply | Space-scoped state (§2.3). Adapters filtered by space. Keep-both for file content. Per-author refusal counts |
| Inbox (`inbox.rs`) | Gap-free numbering, held changes, limits | Space-scoped state. A new held reason, "waiting for the chain" (ADR-0035 §8 step 1) |
| Snapshots (`snapshot.rs`) | Chunking (`CHUNK_BYTES`), sealing under a label (`seal_blob`), install in one transaction | A space snapshot comes from any member, not only a Node, and is accepted only against a checkpoint digest (§5). Compaction keeps every change after the latest checkpoint (ADR-0035 §8) |
| Canonical JSON (`dn-plugin-api::canonical`) | Yes, for requests, entries and the digest | — |
| Relay client (`dn-relay`, feature `client`) | Mailbox kinds `OneMessage` and `Restricted`, grants, fetch and acknowledge, the 30-day TTL maximum | No server change is planned for phase 1. Step 6 confirms the caps fit a space's fan-out (§4.3) |

### 2.3 Storage

The device group's tables (`sync_membership`, `sync_fields`, `sync_acks`, …) hold **one** group: none has a group column. A device in five spaces holds six groups (ADR-0035 §1).

**Recommendation:** new tables prefixed `sync_space_`, each keyed by space id first:
- `sync_space_chain`: the space chain;
- `sync_space_inbox` and `sync_space_vector`: changes and vectors;
- `sync_space_held`: held changes, with their reason;
- `sync_space_fields`, `sync_space_conflicts` and `sync_space_tombstones`: records state;
- `sync_space_base`: the state at the latest checkpoint;
- `sync_space_log`: changes kept since that checkpoint;
- `sync_space_mailboxes`: peers' descriptors and grants, and this device's own mailboxes;
- `sync_space_requests`: outgoing requests to resend; on the steward, also the nonce table;
- `sync_space_refusals`: counts per member.

They are added through `dn_sync::migrations()`, as the repository's persistence rule asks.

**To keep one copy of the merge logic,** the SQL in `records.rs` and `inbox.rs` is moved behind a small `Scope` value. It names the table set and, for spaces, the space id. The device group's scope maps to today's tables unchanged. This refactor is its own PR (step 1), with the device group's existing tests as the guard.

### 2.4 Other crates

| Crate | Change |
|---|---|
| `dn-store` | A project can belong to a space (a nullable `space_id` on the project row). `sync_rows` lists rows by space, so a space's adapter sees only its own project. Project files' content moves to blobs (§1) |
| `dn-artifacts` | dn-sync §6.4 (§1), then a space-filtered adapter for `artifact` and `artifact_version` |
| `dn-data` | `definition_version` as an append collection (§1), and a space-filtered adapter for `definition` and `definition_version` |
| `dn-secrets` | Nothing new in the crate: keys are stored under names in the space's namespace (§3.4) |
| `dn-node` | A Node can be a space's steward (ADR-0035 §3): it runs the steward loop for the spaces it stewards. No jobs run for a space |
| `dn-core` | Only if the app needs space types in its contracts (for example `Role`). Any such change cites ADR-0035 and goes to the lead first |
| `apps/desktop` | The screens in §6, the commands behind them, and tainting content from other members (ADR-0035 §2) |

**New dependencies: none.** Phase 1 uses only primitives already in `dn-sync`: HPKE (`hpke`), Ed25519, X25519, SHA-256, HKDF and AES-256-GCM (`aws-lc-rs`), and canonical JSON. A CRDT (ADR-0035 Open question 7) or an MLS library (§12) would be new, and neither is in phase 1. If a step finds it needs a crate, it stops and lists it for the owner.

## 3. The data model

### 3.1 Space chain entries

Every entry is canonical JSON, signed by the steward's space identity, stored as its exact signed bytes and signature (like `membership::Entry`). Its hash is SHA-256 over the bytes and the signature. Every entry has these common fields:

| Field | Meaning |
|---|---|
| `v` | Space chain format version, 1 |
| `space` | The space id |
| `pos` | Position: 0 for `Create`, then +1 per entry |
| `prev` | Hash of the entry at `pos − 1` (absent for `Create`) |
| `steward` | The signer's space identity public keys (it changes only by `Handover`) |
| `at` | The steward's HLC time |
| `answers` | For an entry that answers a request: the request's hash and the nonce it applied (`replaces` bookkeeping, ADR-0035 §3) |

Each entry type's own fields:

| Entry | Its own fields | Checks every device applies |
|---|---|---|
| `Create` | `epoch: 0`; `owner`: the creating member (id, name); the steward's device record (as in `AddDevice`); `org: null` | Only at position 0. Phase 1 refuses a non-null `org` |
| `AddMember` | `member` (id, display name, role); `invited_by` (member id) | The member id is new. The role is one of the four |
| `AddDevice` | `member`; `device`: space identity public keys, kind (`desktop`, `node`; `phone` only if Open question 12 allows), and sync mailbox descriptor (id, keys, epoch, Relay); `key`: the current epoch's key, wrapped to this device | The member exists and isn't removed. The device's keys appear nowhere else in the chain. The wrap is for this device and the current epoch |
| `SetRole` | `member`; `role`; `cutoffs`: for each of the member's devices, the last `seq` judged under the old role | The member exists. The last owner can't be demoted. The steward's own member can't be demoted unless a `Handover` came first (ADR-0035 §3) |
| `RemoveDevice` | `device`; `requested_by`; `last_seq` | The device exists and isn't removed. A `Rotate` must follow (§3.1, below) |
| `RemoveMember` | `member`; `requested_by`; for each of its devices, `last_seq` | As for `SetRole`: the last owner and the steward's own member are protected. A `Rotate` must follow |
| `Rotate` | `epoch` (+1); `keys`: the new key wrapped to every remaining device | The epoch rises by exactly one. There is one wrap per remaining device and none for a removed one |
| `Checkpoint` | `vector`; `digest` (§5); `records` (count, for a size check) | Must come right after each `Rotate` and each cutoff entry (`SetRole` to a lower role, `RemoveDevice`, `RemoveMember`). Its vector covers each cutoff's `last_seq` |
| `Handover` | `to`: the new steward's space identity, which must be a device of an owner | Its member is an owner and isn't removed. From the next entry on, the new steward signs |

**Ordering rules a device enforces while folding the chain:**
- a cutoff entry is followed by a `Rotate`, when it removes, and then by a `Checkpoint`;
- after a `Handover`, the next entry is signed by the new steward;
- two valid entries at the same position are a fork, and sync stops (ADR-0035 §8 step 1).

**Wrapping:**
- **The space key** is wrapped with HPKE base mode, with `info = "dn-space v1 key" ‖ space ‖ epoch` and the recipient device id as associated data. This follows `membership`'s `WRAP_INFO`, with its own label so a group key wrap and a space key wrap can't be swapped.
- **Unlike the device group's `Add`, there is no `earlier` list:** a new device gets only the current epoch (ADR-0035 §4.1).

**Delivery:** chain entries are **not** sealed with the space key. Each entry is sealed to each device's space identity with HPKE (`info = "dn-space v1 chain"`), so a device that lacks the newest epoch can still read them (ADR-0035 §3).

### 3.2 Changes: `head` and `head_pos`

A space change is `change.rs`'s `Change` at **version 2**, with two more signed fields:
- `head`: the hash of the chain entry the author had applied last (32 bytes, base64url);
- `head_pos`: that entry's position.

They are inside the signature, so the author can't be impersonated through them. They are still only the author's claim (ADR-0035 §8 step 1). The envelope format is unchanged: the epoch stays in the clear header, which is what the epoch signal reads (§3.5).

### 3.3 The verdict

`verdict(change, chain) -> Verdict` is pure. Its result is one of:
- `Hold(WaitChain { pos })`: this device doesn't have the chain up to `head_pos`; it holds the change and fetches the chain.
- `Hold(AskAuthor)`: this device's entry at `head_pos` isn't `head`; it asks the author for the steward-signed entry it claims.
- `Refuse { reason }`: the change counts as applied with no effect, and is counted against its author.
- `Accept`.
- `Fork`: this device holds two steward-signed entries at one position, and stops.

The steps are ADR-0035 §8 steps 1 to 5:
- the role is the role at `head`;
- a later cutoff whose `last_seq` is below the change's `seq` lowers the role;
- nothing later raises it;
- every operation is checked with `role::allows`.

**Undo** (ADR-0035 §8):
- When a later cutoff refuses a change already applied, the device restores the base at the checkpoint written right after that cutoff (§5.3) and replays the kept changes after it.
- The member sees "‹member›'s changes after ‹time› were not accepted, because their role changed."

### 3.4 Per-space device keys and secret names

| Secret (dn-secrets name) | What | Made by |
|---|---|---|
| `space/<id>/identity` | The device's space identity: Ed25519 and X25519 private keys | Each device, on joining or creating |
| `space/<id>/epoch/<n>` | The space key of epoch `n` | The steward; other devices unwrap it from `AddDevice` or `Rotate` |
| `space/<id>/mailbox/sync/<epoch>` | This device's sync mailbox key pair (X25519 and Ed25519) | Each device; a new pair on every rotation |
| `space/<id>/mailbox/request/<epoch>` | The request mailbox key pair | The steward only |
| `space/<id>/invite/<invitation id>` | The one-time invitation key pair, deleted when the invitation is answered or expires | The inviting device |

- **The space device id** is the `DeviceId` of the space identity, made the way `identity.rs` makes one from public keys, so a device has a different id in each space.
- **The device's long-term identity vouches for its space identity only inside its own device group:** this is how a member's second device joins (ADR-0035 §4.2). It is never shown to other members.
- **Leaving a space,** and "Delete all local data", delete every `space/<id>/…` secret after the leave request is sent (ADR-0035 §6).

### 3.5 Fan-out, the epoch signal and re-sealing

- **Fan-out.** A device delivers each change to the sync mailbox of every other current member device. On the person's own devices, it uses the paired channel where it is open (ADR-0035 §1).
- **The epoch signal.** An envelope whose clear epoch is newer than any this device knows makes it:
  1. hold the envelope;
  2. send a chain-fetch request through the request mailbox;
  3. apply the chain and unwrap the new key when the answer reaches its sync mailbox.

  The space shows "Membership changes wait for ‹device› to come online" until then.
- **Re-sealing.** When forwarding a change sealed under an older epoch to a device that joined later, the forwarder opens it and seals the same signed change bytes under the current epoch (ADR-0035 §4.3). A test checks that the author's signature still verifies and that a re-sealed envelope's hash differs while its change hash is equal, so duplicates are still recognised (dn-sync §9.3).

## 4. The Relay side

### 4.1 Mailboxes per space

| Mailbox | Kind (`dn_relay::limits::Kind`) | Owner key | Who may deliver | TTL and lifetime | Rotated |
|---|---|---|---|---|---|
| **Invitation** | `OneMessage` | The one-time invitation key pair | Anyone holding the link | Ends at the invitation's expiry (default 7 days) | Never: one per invitation |
| **Request** | `Restricted` | The steward's request-mailbox key pair | Every member device, whatever its role, by grant to its space identity | 30 days (ADR-0016 §6 maximum); grants renewed under 15 days left | On every removal; on `Handover` (the new steward makes its own) |
| **Sync, per device** | `Restricted` | That device's sync-mailbox key pair | Every other member device, by grant to its space identity | As dn-sync §10.2 | On every removal, by every remaining device |

The joiner's reply goes to the invitation mailbox. The **welcome**, refusals and chain-fetch answers go to the device's sync mailbox. A device tells a sync message from a chain entry, a welcome or a refusal by its sealed label, never by the mailbox.

### 4.2 Descriptors and grants in a space

- **A space mailbox descriptor** has the shape of Amendment C1: `{id, x25519, ed25519, epoch, relay}`. It is signed by the device's **space identity**, not its long-term identity, so nothing links its spaces.
- **It travels in authenticated places only:**
  - in `AddDevice` (steward-signed);
  - in the welcome;
  - in a signed space record on rotation, the space version of dn-sync §10.2's record, sent to every remaining member's sync mailbox.
- **Grants** are the Relay's own 136-byte form. The grantee is the receiving device's space identity Ed25519 key. The checks a receiver applies are Amendment C1's, with "device list" read as "the space chain".

### 4.3 Caps and fan-out

- **Size.** A space of `m` members with `d` devices each delivers each change `m·d − 1` times: 19 for 10 people with two devices each.
- **What step 6 confirms against the Relay's limits** (ADR-0016 §5):
  - per-mailbox message and byte caps, for a member who was offline for a while;
  - per-sender rate limits, for a burst of edits;
  - the 30-day TTL, against dn-sync §10.2's catch-up rule.

  A full mailbox is reported to the member, never ignored.
- **The largest space phase 1 allows** is Open question 6 (§8). Until the owner answers, invitations past a fixed member count are refused with a plain message, not queued.

### 4.4 What depends on ADR-0016 Amendment C

| Part | Needs Amendment C? |
|---|---|
| Delivering to a member whose mailbox is on **another Relay** (the `relay` field in the descriptor) | **Yes** (C1). Without it, ADR-0035 §5.1 says every member of a space must use the same Relay |
| The descriptor **epoch rule** (only goes up; a same-epoch descriptor is identical or dropped), so rotations can't be rolled back by replay | **Yes** (C1). Phase 1 reuses the rule as written |
| **Grant checks** on receipt (C1), and renewal by the issuer (C3) | Uses Amendment C's rules. The Relay's grant format itself is in ADR-0016 §1 |
| What the Relay sees: grantee keys per delivery (C6) | ADR-0035 §9 already counts it |
| Invitation and request mailboxes, sealing, chains, verdicts, checkpoints | No |

**Recommendation:** the owner accepts or amends Amendment C before step 6 starts. If it isn't accepted, phase 1 is built for **one Relay per space** (the steward's): a member on another Relay sees why, before joining. That is the ADR's own stated rule (§5.1), not a hidden fallback.

## 5. The checkpoint digest

`snapshot.rs` has no digest today. Its JSON is signed, not canonical. Phase 1 adds one.

### 5.1 The canonical state

The **canonical state at vector V** is one canonical JSON object:

```
{
  "v": 1,
  "space": "<space id>",
  "vector": { "<device id hex>": <seq>, … },
  "records": [ … sorted by (collection, id) … ],
  "conflicts": [ … sorted by (collection, id, field, author, seq) … ],
  "tombstones": [ … sorted by (collection, id) … ]
}
```

- **Each record** is `{collection, id, fields}`. `fields` is sorted by name, and each value carries its write `{value, author, seq, hlc}`, the same information a snapshot already holds, so later merges are exact.
- **Blob content** is named by its SHA-256 hash only. A blob's bytes are checked against that hash when they arrive (dn-sync §10.3).
- **Left out:**
  - anything only one device has: this device's unsent edits, local settings, the clock;
  - refusal counts and held changes, which aren't state;
  - the knowledge index, which each device rebuilds.

**The digest** is `SHA-256("dn-space v1 state" ‖ 0x0A ‖ canonical_json(state))`.

**Why it is the same on every device.** The merge rules are deterministic in the set of applied changes (dn-sync §6), and a refused change applies with no effect. So any two devices that applied exactly the changes in V hold equal canonical states, whatever order they received them in. The convergence tests in step 4 check this.

### 5.2 Writing a checkpoint (the steward)

The steward writes a `Checkpoint` at its own applied vector V:
- right after every `Rotate` and every cutoff entry;
- when it has applied enough changes since the last one (Open question 5; a starting value is proposed in step 4 for the owner to confirm);
- when asked.

It computes the digest from its records at V. If it holds a change it can't yet judge (held), it waits, because V must be a vector it has fully applied.

### 5.3 The base and replay (every device)

**Every device keeps:**
- a **base**: the canonical state at the latest checkpoint it has verified, sealed at rest under the current space key;
- every change after the base (`sync_space_log`).

**When a new `Checkpoint` at V′ arrives:**
1. Start from the base.
2. Replay the kept changes that V′ covers, in an order consistent with their `deps`.
3. Compare the digest with the entry.
4. **On a match:** this becomes the new base, and changes covered by V′ may leave the log.
5. **On a mismatch:** sync for the space stops and says so. Either this device applied something the steward didn't, or the steward signed a false digest (ADR-0035 §8). Both need a person to look.

The base is also what **undo** restores (§3.3), and what **a new device** receives: records at the welcome's checkpoint, from any member, in 1 MiB chunks, accepted only if its own recomputed digest equals the checkpoint's (ADR-0035 §4.3).

**Cost:**
- Computing a digest is linear in the space's records.
- Replaying is linear in the changes since the last checkpoint.
- An incremental digest (for example over per-collection hashes) is left for Open question 5. It isn't needed to be correct.

## 6. Screens (listed only; the Design System designs them)

1. **Share a project:** turn sharing on for a project. Shows which Relay, what the Relay can see (ADR-0035 §9) and who the steward will be.
2. **Invite a person:** name, role and expiry; the invitation link; the steward's identity.
3. **Join a space:** the joiner's side. What the link says (never a space name), the check phrase, and the Relay notice.
4. **Confirm the check phrase:** the owner's side. Compare and confirm by call or in person. **Skipping it is a separate, deliberate action,** with the ADR's warning that whoever got the link first could join.
5. **Members and roles:** members, their devices and roles; change a role; the steward and "Hand over the steward role"; per-member refusal counts.
6. **Remove a member:**
   - the honest wording of ADR-0035 §6, with the live count of devices that haven't caught up;
   - the last-owner and steward rules.
7. **Removed from a space:** the removed member's side. The offer to delete the space (or automatic deletion, Open question 13).
8. **Held changes:**
   - "‹n› changes from ‹member› are waiting for membership updates from ‹device›";
   - "Membership changes wait for ‹device› to come online";
   - the undo notice after a role change.
9. **Conflicts in a space:** keep-both for text, files ("‹file› (‹member›'s version)"), and artifact and definition forks ("Edited by two people").
10. **Definition edit warning:** the definition is shared, who set it, and what uses it (ADR-0035 §5.3).
11. **Space activity:** every chain entry in words, including checkpoints and handovers, so the steward's actions are visible.
12. **Sync stopped:** a fork or a digest mismatch, what it means, and what to do.
13. **Leave a space,** and the spaces part of "Delete all local data".
14. **Share links off:** the owner's space setting, with its honest limit.

## 7. Build order

Each step is one PR with its tests. Tests use the existing `dn-sync` style: seeded random orderings, no new test dependency. The device group's tests run unchanged in every step. **Adversarial cases from ADR-0035 Appendix A are in bold.**

| # | Step | Tests |
|---|---|---|
| 0 | **Prerequisites** (§1), each by its owner | Their own |
| 1 | **Scope refactor and space storage.** Move the SQL in `records.rs` and `inbox.rs` behind `Scope`; add the `sync_space_*` tables; `SpaceId`, `MemberId`, `SpaceIdentity`, secret names | Device-group tests pass unchanged. A byte-for-byte device-group round trip. Two spaces in one database don't see each other's rows. Space secrets are deleted on leave |
| 2 | **The space chain.** Entry types, steward signing, fold and checks, `Handover`, ordering rules, per-device HPKE delivery of entries | Each entry's checks, refused when broken. **A fork (two entries at one position) stops sync. An entry signed by anyone but the current steward is refused. A `RemoveMember` or `SetRole` aimed at the steward's own member without a `Handover` is refused. The last owner can't leave or be demoted. A cutoff without its `Rotate` and `Checkpoint` is refused. A back-dated cutoff is accepted (it's the steward's right) but appears in the activity list and triggers undo (step 4)** |
| 3 | **Changes v2 and the verdict.** `head`/`head_pos`, `role::allows`, `verdict`, refusal counting, held reasons | Every row of the ADR-0035 §7 table, for each role, allowed and refused. Convergence of three or more devices over many random orders of changes and chain entries. **A promotion counts only for changes whose `head` includes it. A false `head` that the author can't back is refused and counted. An unknown `head_pos` holds and doesn't refuse. A refused change advances the vector. A change with one forbidden operation is refused whole** |
| 4 | **Checkpoints, digest, base, replay and undo** | The digest is equal across devices that applied the same set in different orders. Any change to a field, a write, a conflict or a tombstone changes it. **A tampered first copy (a record changed, added or removed) is refused against the digest. A checkpoint whose digest doesn't match stops sync. A cutoff that refuses already-applied changes undoes them and reapplies the rest exactly.** Compaction never drops a change after the latest checkpoint |
| 5 | **Requests.** `dn-space-request v1`, the steward's checks by role, the nonce table, `replaces`, resend until answered, refusals to the sender's sync mailbox | **A replayed request is refused (nonce, expiry, request hash already in the chain). A stale `replaces` gets `superseded`. A viewer asking to invite is refused. A resend after the answer applies nothing twice** |
| 6 | **Space sync over the Relay.** Per-device sync mailboxes, the request mailbox, descriptors and grants (§4.2), fan-out, the epoch signal, re-sealing, renewal, caps | Delivery and catch-up between offline devices through a test Relay. **An envelope with a newer epoch is held and makes the device fetch the chain. A re-sealed change keeps its author signature and is recognised as a duplicate. A delivery without a valid grant is refused by the Relay. A descriptor with a lower epoch, or a different one at the same epoch, is dropped.** A full mailbox is reported |
| 7 | **Invitations, joining and the first copy.** Links, the joiner's reply, the check phrase, the welcome, the first copy from any member, a member's second device | **An intercepted link: without the check phrase confirmed, the wrong joiner is detected by a mismatched phrase. A welcome not signed by the link's steward (or a `Handover` chain from it) is refused. A different chain shown to one joiner is detected as a fork when that joiner meets a change whose `head` differs. A first copy that doesn't match its checkpoint is refused, whoever sent it.** An expired link is refused. A link carries no space name or member names |
| 8 | **Removal, leaving and rotation.** `RemoveDevice`, `RemoveMember`, `Rotate`, mailbox rotation by every remaining device, the request mailbox rotated, leave, "Delete all local data", the counts behind the honest wording | **After every remaining device applies a removal, nothing new opens for the removed member. Before that, a device that hasn't applied it still delivers to the removed member (the ADR's window), and the screen's count says so. Changes from a removed device after its `last_seq` are refused. A removed device can't deliver to the new mailboxes. The steward hands over before its own member is removed** |
| 9 | **Collections and content.** Adapters for `project`, `project_file` (keep-both content, blobs), `artifact`/`artifact_version` (forks), `definition`/`definition_version`, `comment`, `space_setting`; tainting content from other members; artifacts in the sandbox | Keep-both for concurrent file replacements and text. Artifact and definition forks. Comments in (clock, id) order. **Content written by another member taints the chat it is read into (ADR-0033 §3.5). Another member's artifact runs sandboxed with network off. An editor's purge is refused (owners only). An editor's edit of the project record is refused** |
| 10 | **Screens** (§6), after the Design System review | UI tests per screen. The removal wording matches ADR-0035 §6 |

**A consolidated threat test** maps each row of ADR-0035 Appendix A that applies to phase 1 to the test above that covers it. It is listed in `docs/security/shared-spaces.md` and reviewed with it. Organisation, admin, directive and sign-in rows are phase 2.

**Reviews:** each step gets a code review plus a security review, with the findings in its PR. Steps 2 to 8 are security-critical, and their reviews read the threat document.

## 8. Risks

| Risk | Why | Mitigation in the plan |
|---|---|---|
| **The steward is a single point of trust and of delay** | It can sign false checkpoints, back-date cutoffs and delay removals (ADR-0035 §8). A lost steward freezes membership | Every entry is visible in the activity list (screen 11). `Handover` is in step 2. A lost steward needs Open question 3 answered |
| **Storage refactor breaks the device group** | Step 1 touches the SQL behind every sync | One refactor PR with no behaviour change; the existing device-group tests and a byte-for-byte round trip as the guard |
| **Digest disagreement** | A tiny non-determinism (field order, number encoding, a merge rule with a hidden local input) makes honest devices disagree and stop | Canonical JSON with a fixed schema. Convergence tests over many orders. Mismatch stops loudly instead of guessing |
| **Undo cost** | A back-dated cutoff can force a replay of everything since a checkpoint | Checkpoints after every cutoff; a cadence for the rest (Open question 5); undo measured in step 4 |
| **Relay caps and fan-out** | Large spaces or long offline periods hit mailbox caps; members miss changes past the TTL | Member cap (Open question 6); full mailboxes reported; catch-up from any member through the request and sync mailboxes |
| **The removal window is misunderstood** | People read "removed" as "can't see new changes" at once | Screen 6's wording and live count; the epoch signal shortens the window |
| **Metadata** | The Relay can tie mailboxes to one space by the clear space id and epoch (ADR-0035 §9) | Stated on screen 1; per-space identities prevent cross-space key linking |
| **Prerequisites slip** | The Relay route, blobs and artifact ids aren't built (§1) | Steps 1 to 5 need none of them and can start now |
| **Amendment C undecided** | Cross-Relay delivery and the descriptor rules depend on it | Owner decision before step 6, or one Relay per space as the ADR states |

## 9. Open questions for the owner

ADR-0035 lists 13 open questions. This plan doesn't answer them. Here is when each is needed.

**Block phase 1** (needed before the step named):
- **3. Lost steward.** Who may take over a space whose steward is lost. Without an answer, phase 1 ships `Handover` only, and a lost steward means membership can never change again. Needed before step 2 is released, and before any release to people.
- **6. Fan-out.** The largest space phase 1 allows. Needed for step 6.
- **9. History limits.** How many earlier versions of a file a space keeps, and whether the 32-version limit for definitions should be higher in spaces. Needed for step 9.
- **12. Phones** as member devices in the first release. Decides whether step 7 and the screens cover the phone app. Needed before step 7.
- **13. Wipe on removal.** Automatic, or only offered (the ADR's §6 says offered). Decides screen 7 and step 8's behaviour. Needed before step 8.

**Phase 1 can start on the ADR's stated default; the owner should confirm:**
- **1. Steward placement.** ADR-0035 §3 gives a default: the creating owner's Node if they have one, otherwise their desktop. The organisation-run Node part is phase 2.
- **5. Checkpoint frequency.** Step 4 proposes a starting value. Checkpoints after each `Rotate` and cutoff are fixed by the ADR.

**Can wait until after phase 1:**
- **7. CRDT.** Phase 1 keeps both versions, as the ADR says for the first release.
- **8. Invitations by editors.** Phase 1 follows §7: owners only. Allowing editors later is additive.

**Phase 2 and later** (organisations):
- 2 (a Relay per organisation)
- 4 (admin countersignature; organisation steward)
- 10 (SAML bridge and SCIM receiver)
- 11 (guests from outside the organisation)

**Also needed, not one of the 13:** a decision on **ADR-0016 Amendment C** (§4.4) before step 6.
