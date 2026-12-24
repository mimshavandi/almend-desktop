# ADR-0035: Shared spaces: team sharing over the Relay, end-to-end encrypted, with a full copy on every member's device

**Status:** Accepted 2026-12-19 by the project owner · **Date:** 2026-12-19 (revised 2026-12-19 after security review) · **Deciders:** project owner, lead · **Extends:** [ADR-0014](0014-almend-node.md) (§2, §3), [ADR-0016](0016-almend-relay.md) (§4.4 says shared spaces get their own ADR; this is it), [ADR-0025](0025-node-is-a-role.md), the `dn-sync` design note ([docs/design/dn-sync.md](../design/dn-sync.md)) · **Relates to:** [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0009](0009-security-baseline.md), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0033](0033-roles.md), the data definitions design ([docs/design/data-definitions.md](../design/data-definitions.md))

This ADR decides the design. It doesn't implement it. Screens go to the Design System for the owner's review before any code. Anything undecided is listed under Open questions. The threat detail is in Appendix A and moves to `docs/security/shared-spaces.md` before phase 1 is built.

## Context

Today `dn-sync` keeps one person's desktop, phone and Node in step through a **device group**. One Node orders membership, one group key seals every change, and the Relay carries sealed envelopes between devices that aren't online together (dn-sync §8, §10.2; ADR-0016 §4.3).

Teams need to share a project, its files, artifacts and definitions (so "revenue" means one thing), and to control who is in, who may change what, how someone is removed, and company sign-in.

**The owner's direction (2026-12-19):**
1. Team sharing runs over the **blind Relay** (ADR-0016); **no central server stores team data.** This replaces an earlier design with a central team server that stored every space's operations.
2. Shared spaces are **always end-to-end encrypted**.
3. At first, **every member, viewers included, holds a full copy**; per-member keys come later (§12).
4. **Roles per space:** owner, editor, commenter and viewer; an **organisation admin** manages membership.
5. Sign-in supports **OIDC, SAML and SCIM**.
6. An **Almend-hosted or organisation-hosted Relay**.
7. **Shared first:** projects, artifacts and definitions; **shared Roles** after the Role loader and the Roles evaluation (ADR-0033 §10).
8. **Connectors:** Slack, then Microsoft Teams, official APIs only (§13).
9. **No libraries chosen;** each new dependency needs the owner's approval.

A space has several people, each with several devices, any of whom may be offline for days. It needs its own membership, key, ordering and permissions, and they must hold although the Relay reads nothing.

**The limits, stated first:**
- **A member's device holds the space decrypted.** Permissions limit what a member can change in other members' copies. They don't limit what a member can read, and removal doesn't take back what a member already has (§6).
- **The Relay can't read content, but it sees metadata** (§9).
- **Each member's client enforces permissions,** not a server (§8). A modified client can do anything to its own copy. It can't make honest clients accept a change its role doesn't allow.
- **The steward, and any organisation admin, can give themselves read access** (§3, §10). Members trust them as a person trusts their own Node.

## Decision

### 1. Terms

| Term | Meaning |
|---|---|
| **Shared space** | One project its owner opted into sharing. It has a random 16-byte id (a `dn-sync` `GroupId`). |
| **Member** | A person in the space, with a role (§7) and one or more member devices. |
| **Member device** | One install that holds the space, with a **space identity**: an Ed25519 and an X25519 key pair made for this space only (§4.1). |
| **Space chain** | The space's membership: a hash-chained list of signed entries, in the shape of dn-sync §8.2. Its **head** is the hash of its latest entry. |
| **Steward** | The one member device that signs the space chain. It belongs to an owner. |
| **Space key** | The symmetric key, per epoch, that seals the space's envelopes. |
| **Organisation** | People under one or more admins, with an organisation chain (§10.1). A space belongs to one organisation or to none. |
| **Directive** | A signed membership instruction from an organisation admin to stewards (§10.2). |

A person's own data and their spaces never mix: a device in five spaces is in six groups.

**Routes between people.** In the first release, envelopes between different people's devices travel **only through Relay mailboxes**; no direct channel between people is defined. A person's own devices may pass space envelopes over their existing paired channel (ADR-0014 §2).

### 2. What a space holds

| Collection | Kind (dn-sync §3.3) | Notes |
|---|---|---|
| `project` | fields | Name, instructions, settings. **Owners only** (§7), because instructions reach every member's model |
| `project_file` | fields + blob | Content as a blob by SHA-256 (dn-sync §10.3). Concurrent replacements keep both (§5.2) |
| `artifact`, `artifact_version` | fields, append | Needs dn-sync §6.4's version-id migration first |
| `definition` | fields | A term, metric or join (data definitions design) |
| `definition_version` | append | One per edit, naming its definition. The design's limit of 32 earlier versions per definition applies, so 32 edits push out older history (Open question 9) |
| `comment` | append | Names its target (collection, id, and an artifact's version) and holds text. Removing one sets a `removed` flag; it is not a purge (§7) |
| `space_setting` | fields | Space-wide settings, owners only: name, comments on or off, share links allowed (below), retention (§10.5) |

**Not shared:** chats (a chat that uses a space stays the person's own), add-on memory, approvals, secrets, models and the knowledge index (each device rebuilds it). Shared Roles come later (§12).

**Content from other members is untrusted.**
- Every record carries its author member. Under ADR-0033 §3.5, an item whose source is neither the person nor Almend taints the context it is rendered into. Content written by another member is such an item, so a chat that reads it needs fresh approval for risky calls.
- A shared artifact written by another member runs in the artifact sandbox ([threat model](../security/artifact-sandbox.md)), with network access off and anything more asked through the permission bridge (ADR-0024 §4), until this person grants it.

**Share links.** A member could share an artifact by link (ADR-0015), and that copy leaves the space. An owner can turn share links off; honest clients obey, but nothing stops copying by other means.

### 3. The space chain and the steward

| Entry | Holds |
|---|---|
| `Create` | Space id, the steward's space identity, the creating owner, epoch 0, and for an organisation space the organisation id and its chain's root hash (§10.1) |
| `AddMember` | Member id (16 random bytes), display name, role, and for an organisation space the sign-in identity (`iss`, `sub`) (§10.3) |
| `AddDevice` | A device's space identity public keys, its kind, its member, its sync mailbox (id, keys, Relay), and the **current** epoch's key wrapped to it |
| `SetRole` | A member's new role, and for each of their devices the last `seq` judged under the old role |
| `RemoveDevice`, `RemoveMember` | Who, who asked, and for each device the last `seq` accepted from it |
| `Rotate` | The new epoch, and its key wrapped to each remaining device |
| `Checkpoint` | A state digest at a vector (§4.3). The steward writes one right after every `Rotate` and every cutoff entry |
| `Handover`, `Takeover` | The steward role moves, in the shape of ADR-0025 §3 |

Every entry that answers a request names the **hash of the request or directive** it answers, so a resent request finds its answer already in the chain and is not applied twice. Entries are numbered by **position** (0 for `Create`). **Chain entries travel sealed with HPKE to each device's space identity, not with the space key,** so a device that lacks the newest epoch can still read them.

**Why one steward.** A chain with a single signer can't fork unless its key is misused, so every member converges on one membership order. The device group works this way. The space chain follows the shape of `dn_sync::membership`, but its entries, role field and checkpoint are new code, not a reuse.

**Who the steward is.** At creation it is the creating owner's Node if they have one, otherwise the desktop they used. It runs no jobs and holds nothing the others don't. It signs entries, wraps keys and checks requests. It moves by `Handover` to another owner's device. **The steward hands over before its own member is removed or demoted.** A `RemoveMember` or `SetRole` aimed at the steward's own member is refused unless a `Handover` comes first. Who may take over a space whose steward is lost is open (Open question 3).

**Content sync never waits for the steward;** membership changes and checkpoints do ("Membership changes wait for ‹device› to come online.").

**Requests and directives: a durable path.** The call mailbox (ADR-0016 Amendment B) doesn't fit these. Its one-hour TTL, 10-minute freshness, no-resend rule and member-only senders are wrong for a steward that may be offline for days. So:
- **The steward owns a restricted request mailbox** for the space, with its own key pair and a 30-day TTL (ADR-0016 §6's maximum). It grants delivery to **every member device**, whatever its role, and in an organisation space to each admin device's **delivery key for this space** (§10.1). It renews the grants as membership changes, and **rotates the mailbox on every removal**, so removed devices lose their grants. Because every member holds a grant, the grants don't tell the Relay who the owners are, and the mailbox's own key doesn't tell it which device is the steward. Addresses and timing still can (§9).
- **A request** (from a member) or **directive** (from an admin) is a signed message in ADR-0014 §6a's envelope shape: a label (`dn-space-request v1` or `dn-space-directive v1`), a newline, and a `canonical_json` object with `space`, `signer`, `signed_at`, `nonce`, `replaces`, `expires_at` (at most 7 days after `signed_at`), with `nonce` 16 random bytes, and the kind's fields. A directive also names the organisation chain head it was made under (§10.2).
- **`replaces`** is scoped to **any signer, per kind and target** (member, device or setting): it is `null` for the first request of that kind and target, otherwise the nonce of the last applied one. Each answering chain entry records the nonce it applied, so the steward applies a request only if `replaces` equals that recorded nonce, and otherwise answers `superseded`.
- **The sender resends** until the answering entry appears in the chain or a signed refusal comes back. Sending again is safe: the steward refuses a request whose hash an entry already names, and its nonce table keeps (`signer`, `nonce`) until `expires_at`.
- **Refusals** go to the requesting member device's sync mailbox. A directive from an admin who isn't a member names a **reply mailbox** of its per-space delivery key, with a grant for the steward, and the refusal goes there.
- **Who may ask, and for what, is the steward's check, by role:**
  - any member may leave or add and remove its own devices;
  - owners may invite, remove and change roles (§7);
  - an admin who isn't a member is authorised by the organisation chain the space's `Create` pins (§10.2).

### 4. Keys, invitations and joining

#### 4.1 Space identities and the space key
- **Each member device makes a fresh space identity for each space it joins.** That is an Ed25519 and an X25519 key pair, kept in dn-secrets under the space's id. It signs the device's space changes, requests and grants, and it owns the device's mailboxes for that space. It is never used anywhere else. Because the Relay sees the grantee key on each delivery (ADR-0016 Amendment C6), one identity key across spaces would let the Relay link a device across all its spaces.
  - **This differs from ADR-0014 §2**, which gives each device one long-term identity. It adds keys, not primitives. The device's own identity vouches for its space identity only inside the person's own device group, never toward other members.
- **The space key:** 32 random bytes per epoch, made by the steward and kept in dn-secrets, as dn-sync §8.3 does. It is wrapped with HPKE base mode (RFC 9180: X25519, HKDF-SHA256, AES-256-GCM, as in ADR-0016 §1) in `AddDevice` and `Rotate`.
- **A new device gets only the current epoch's key.** It can't open envelopes from before it joined. It gets the earlier state through a checkpoint (§4.3), not old envelopes.
- **Envelopes** are signed and sealed as in dn-sync §7.2, with the space id and epoch as associated data, so a space envelope doesn't open as another group's.
- **Rotation** happens on every removal (§6), and when an owner asks.

#### 4.2 Invitations
Invitations use ADR-0016 §4.4's **open, one-message invitation mailbox**.

1. **An owner invites a person** by name, and in an organisation space by their sign-in identity. The owner picks the role.
2. **The owner's device makes the invitation:** a one-time key pair and an invitation mailbox. The link carries the Relay address and mailbox id, the one-time X25519 public key, the steward's space identity, the expiry (default 7 days), and in an organisation space the organisation id and chain root. It carries **no space name, member names or content**.
3. **The invitee's app** makes a space identity and a sync mailbox. In an organisation space it also signs in (§10.3).
4. **The reply** is signed with the joining device's space identity, sealed with HPKE to the one-time key and padded to 4 KiB (as in dn-sync §10.4). It carries the public keys, the person's name, the sync mailbox with grants for the steward and the inviting device, and in an organisation space the sign-in proof.
5. **The inviting device checks who replied:**
   - **With company sign-in:** the proof must pass §10.3, and its (`iss`, `sub`) must equal the invited identity.
   - **Without it:** both devices show a check phrase (a hash of the one-time key and the joiner's keys, like ADR-0014 §2's), and the owner confirms it with the invitee by call or in person. **If the owner skips this, whoever got the link first could join.** The screen says so, and skipping is a separate, deliberate action.
6. **The steward adds the member.** The inviting device sends a request (§3). The steward writes `AddMember` and `AddDevice`, then delivers a **welcome** to the new device's mailbox: the chain, the latest checkpoint, and every member device's sync mailbox with a grant. The joiner believes the welcome only under the steward identity from the link, or through a `Handover` chain from it.

**A member's other devices** join through a request from an existing device of that member. It carries the new device's space identity, which the two devices exchanged inside the person's own device group.

#### 4.3 The first copy, and checkpoints
- **The steward writes `Checkpoint` entries:** a vector, and a SHA-256 **state digest** over the space's records at that vector, in a canonical form. That form is new: `snapshot.rs` defines no digest. It writes one right after every `Rotate` and every cutoff entry, when it has applied enough changes since the last, and when asked.
- **A new device** receives the records at a checkpoint's vector from any member device, sealed with the current space key under the snapshot label, through its mailbox in 1 MiB chunks. Blobs follow under dn-sync §10.3's limits; a blob over 64 MiB waits for one of the person's own devices or is skipped with "Too large to sync through the Relay".
- **It accepts the state only if its recomputed digest equals a checkpoint in the chain,** whoever sent it. Then it applies the changes after that vector as normal.
- **The welcome names a checkpoint at or after the latest `Rotate`,** so every change after it is sealed under the current epoch, the only key the new device holds. A change sealed under an earlier epoch (a member that hadn't yet seen the `Rotate`) is **re-sealed under the current key** by the member that forwards it. Re-sealing is new (dn-sync §7.2 only passes envelopes on), but it forges nothing: the author's signature is inside and unchanged.
- **Whoever vouches can forge:** a steward could sign a digest of false state, and a new device couldn't tell (§8).

### 5. Ordering and merging

#### 5.1 What carries over from dn-sync, and what's new
Unchanged:
- change numbers and vectors (§4.1);
- the hybrid logical clock and its 10-minute limit (§4.2, §4.3);
- scan, then apply (§3.6);
- duplicates and equivocation (§9.3), where the steward, not a Node, names the copy that stands;
- compaction (§9.2);
- padding to buckets (§10.2).

**New: each space change names the chain head** it was made under: its hash and its position (`head`, `head_pos`; a new change format version for spaces). Three things follow:
- A receiver that doesn't hold that head **holds the change** and fetches the chain before judging it (§8).
- **Stale devices learn of membership changes.** Any change from an up-to-date member carries a newer head.
- **A newer epoch is a signal too.** After a `Rotate`, a stale device can't open new-epoch envelopes, so it can't read their `head`. But the epoch is in the envelope's clear header (dn-sync §7.2). **An envelope whose epoch is newer than any the device knows makes it fetch the chain at once** (from the steward through the request mailbox, answered to its sync mailbox) and hold the envelope until it has the key.

**Fan-out.** A change goes to every other member device's mailbox: 19 deliveries for 10 people with two devices each. Larger spaces would need a multi-reader mailbox (Open question 6).

**Relays.** Each device's mailbox descriptor names its Relay, and senders deliver there. This relies on ADR-0016 Amendment C1's descriptor, which is still Proposed. ADR-0016 §7 ("one Relay at a time") governs the device's own mailboxes, not where it delivers. If Amendment C isn't accepted, every member of a space must use the same Relay.

#### 5.2 Conflicts

| What | Rule |
|---|---|
| Scalar fields | Last write wins (dn-sync §6.1) |
| Text fields | Keep both (dn-sync §6.2): "Changed by ‹member› and ‹member› at the same time. Keep this, keep the other, or edit." |
| Project file content | **Keep both**: the later is the file, the other stays beside it as "‹file› (‹member›'s version)" |
| Artifact versions, definition versions | Keep both as a fork (dn-sync §6.4): "Edited by two people"; a person picks which carries on |
| Comments | Append, in (clock, id) order |

**Sync never merges text in the first release.** Keep-both becomes tiresome for long text several people edit at once; a CRDT (options only: **Automerge**, **Yrs**) would help there, travelling inside the same signed, sealed envelopes (Open question 7).

#### 5.3 Shared definitions
There is no approval gate. Every change is a new version naming its member, every member is told, and the editor is first warned that the definition is shared, who set it and what uses it. Inside each device the assistant still only suggests, and only the person saves.

### 6. Removing a member, and what they keep

**In the first release, removal re-keys the space going forward. It doesn't take back what the removed member has, and it takes effect for each member only when that member's device applies it.**

1. **The device that asked** stops delivering to the removed member's devices at once and holds their new changes, as dn-sync §8.2 does.
2. **The steward writes `RemoveMember`**, with the last `seq` accepted from each removed device, then **`Rotate`**, with the new key wrapped to the remaining devices only.
3. **Each remaining device, once it applies the removal,** stops delivering to the removed devices, seals with the new epoch, and rotates its sync mailbox with new grants (dn-sync §10.2). Changes from removed devices after their last accepted `seq` are refused.

**The window.** The removed member's own mailboxes stay open under grants they issued. **A member device that hasn't applied the removal keeps sealing with the old key and delivering to the removed member, so the removed member can read new changes from that device until it catches up.** The steward's delivery of the removal, an organisation's removal directive (§10.2), and the new epoch in any up-to-date envelope's clear header (§5.1) shorten it. A device that stays offline keeps it open for its own changes until it returns.

**What the removed member keeps:** everything their devices hold, with every key up to the old epoch, enough to open any old envelope they captured. An honest client offers to delete the space when it applies its removal; a modified client, an offline device or a backup keeps everything.

**The removal confirmation says:** "‹member› keeps everything they already have from this space. They won't get changes made after every member's device has caught up. ‹n› devices haven't caught up yet."

**A role change** is a `SetRole` entry with no re-key: a demoted member still reads, so a new key would protect nothing.

**"Delete all local data"** (ADR-0016 §6) also leaves every space: a leave request to each steward, and its space mailboxes closed (or listed with their expiry if it can't).

### 7. Roles

| Action | Owner | Editor | Commenter | Viewer |
|---|---|---|---|---|
| Read the space; write its own sync vector | yes | yes | yes | yes |
| Add comments; mark its own as removed | yes | yes | yes | – |
| Add and edit files, artifacts and definitions; move them to trash | yes | yes | – | – |
| Edit the project record and space settings | yes | – | – | – |
| Mark anyone's comment as removed | yes | – | – | – |
| Purge (delete for good) | yes | – | – | – |
| Invite, remove, change roles (by request to the steward) | yes | – | – | – |
| Hold the steward role | yes | – | – | – |

- **Only owners purge,** because a tombstone wins everywhere and can't be undone (dn-sync §5). Editors move things to trash, which any editor can restore.
- **Only owners edit the project record,** because its instructions go into every member's model context.
- **An organisation admin** has no role inside a space. But an admin can add itself to any of the organisation's spaces by directive, and so give itself read access (§10.2). Every such entry is visible to members.
- **The last owner** can't leave or be demoted until another owner exists.

### 8. Enforcing permissions when the Relay is blind

**Every member device judges every change itself. The verdict is a pure function of the change and the chain,** so every device that holds the same chain reaches the same verdict.

1. **Hold until the head is known.** If the device's chain doesn't reach `head_pos`, it holds the change and fetches the chain. **A fetch that fails for now** (steward offline, peer behind) **doesn't refuse**: the change stays held, and the space shows "‹n› changes from ‹member› are waiting for membership updates from ‹device›." `head` and `head_pos` are only the author's claim. **If the device's own steward-signed entry at `head_pos` differs from `head`,** it asks the author for the steward-signed entry it claims. If the author can't produce one, the change is **refused and counted against its author** (it counts as applied, step 5). If it can, that is a fork. **Sync stops only when the device holds two steward-signed entries at the same position**, a fork (dn-sync §8.2). Held changes count against the inbox's limits per author.
2. **Open and verify** the change against the author's space identity at that head (dn-sync §7.2).
3. **The author's role is the role at `head`.** A later entry can only **lower** it: a cutoff (`SetRole` to a lower role, `RemoveDevice`, `RemoveMember`) whose last `seq` is below the change's `seq` gives the lower role, or none. **A later entry never raises it.** A promotion counts only for changes whose `head` includes the `SetRole`, so a device that judged a change before seeing the promotion and one that judges it after reach the same verdict. Nothing in the change itself is trusted for the role.
4. **Each operation is checked against that role** (§7). A change with any operation the role doesn't allow is refused whole.
5. **A refused change still counts as applied, with no effect.** It advances the author's vector, so the author's later changes don't stall: change numbers have no gaps (dn-sync §4.1). Refusals are counted per member and shown.

**The verdict only moves one way.** `head` is fixed in the change, and later entries can only lower the role, so a verdict can go from accepted to refused, never back. When a cutoff refuses a change a device already applied, the device undoes it. It uses the checkpoint the steward writes right after the cutoff entry (§3): a checkpoint holds only a digest, so the device fetches the records at that checkpoint from any member and checks them against the digest, as in §4.3, then reapplies the changes after it. **Devices keep every change after the latest checkpoint,** even ones compaction would otherwise drop (an exception to dn-sync §9.2), so the reapply is always possible. The member sees: "‹member›'s changes after ‹time› were not accepted, because their role changed."

**A malicious member can** read, copy and leak the space and keep it after removal (§6); do anything its role allows, badly (history, versions and trash remain, within Open question 9); change its own copy; fill other members' mailboxes up to the Relay's caps (ADR-0016 §5); withhold changes; and sign two histories, which is detected (§5.1). **While the others run honest clients, it can't** make them accept an operation its role doesn't allow, forge another member's change, change membership, or read what is sealed after every member has applied its removal.

**A compromised or malicious steward can:**
- add a device it controls, and so read the space from then on;
- remove members, change roles, and hand the role to a device it controls;
- wrap a bad key to some members in `Rotate`, cutting them off;
- refuse or delay requests and directives, **including removals**, so a removed member keeps receiving from devices that never learn of it;
- sign a **false checkpoint**, forging the state every new device starts from (§4.3);
- **back-date a cutoff:** a `SetRole` or `RemoveDevice` naming a low last `seq` rolls back work every member had already accepted;
- **show one joiner a different chain or welcome.** When the joiner meets a change whose `head` differs from its own entry at `head_pos`, it fetches the steward-signed entry at that position; if that yields a second steward-signed entry at the same position, it has a detected fork and stops;
- name the wrong copy in an equivocation (§5.1);
- fork the chain, which every device that sees both branches detects and stops on.

Everything it signs is in the chain every member holds, so none of this is secret, and the activity list shows each entry. It is the trust a person gives their own Node, extended to the owner whose device is the steward. Whether organisation spaces should need an admin's countersignature on membership entries is open (Open question 4).

### 9. What the Relay can still see

Nothing new in kind beyond ADR-0016 §3, but a space links several people:
- **Mailbox ids** of every member device in the space.
- **The envelope's clear header:** the space id and epoch (dn-sync §7.2). They tie every mailbox that receives them to one space for certain, and each epoch increase shows that a removal or re-key happened, so the Relay can count them.
- **Admin delivery keys:** each admin device delivers to a space under a delivery key for that space only (§10.1), so the Relay can't link an admin across spaces by key. Addresses and timing still can.
- **The organisation steward's key** is the grantee on every organisation mailbox (§10.1), so the Relay can group one organisation's mailboxes and roughly count its devices.
- **The grantee's space identity on each delivery** (ADR-0016 Amendment C6). It can link one device's deliveries within the space, and so infer **which devices share a space and roughly how many**. Per-space identities (§4.1) keep it from linking a device across spaces by key.
- **Network addresses** at each request, held in memory as a daily salted hash (ADR-0016 §6). **The same address fetching several mailboxes, or the same timing, can still link a device across spaces and to its owner's personal mailboxes.** Separate connections reduce this; they don't remove it.
- **Fan-out** (suggesting the space's size), padded **sizes**, **timing**, and **invitations**, created from the inviter's address and answered from the invitee's, linking the two.

**It doesn't see:** names, emails, roles, the space's name, content, the chain, keys or sign-in identities.

**Almend-hosted or organisation-hosted Relay:** the operator of whichever Relay is used sees this metadata; for the Almend-hosted Relay, as a processor (ADR-0016 §9). The sharing screen says so in plain words.

### 10. Organisations, admins and sign-in

#### 10.1 The organisation chain
- **The first admin's device creates it:** a hash-chained list in the shape of the space chain, signed by an **organisation steward** device. Its `Create` hash is the **root**. Every organisation space pins the root in its `Create`, and every member device pins it when it joins.
- **Entries:**
  - admins, with one **admin key** per admin device (the key that signs directives), and that device's **delivery key** for each organisation space (§3);
  - members, with member id, name, sign-in identity (`iss`, `sub`), their space identities by space, and each member device's **organisation identity** (below);
  - the sign-in policy: OIDC issuer (a tenant-specific issuer, never a multi-tenant one such as a "common" endpoint) and client id, or SAML entity id and signing certificate;
  - the organisation's Relay, if it has one;
  - and **admin revocations**.
- **A current admin** adds or revokes admins and changes the policy, by request to the organisation steward. An admin key is revoked by an entry, and a revoked key's later directives are refused.
- **How it travels.** Each member and admin device makes an **organisation identity** (Ed25519 and X25519, for this organisation only) and an **organisation mailbox**, restricted, with a grant for the organisation steward. The organisation steward delivers each entry sealed with HPKE to every organisation identity. The Relay never holds the chain in the clear.

#### 10.2 Directives
A directive uses the signed message shape of §3, signed with the admin's own key, and names the organisation chain head it was made under (`org_head`). It can:
- add a person to the organisation, so owners can invite them;
- add a person to a space with a role, or change their role;
- remove a person from the organisation;
- revoke a device across spaces.

**A steward accepts a directive only if** its organisation chain descends from the pinned root; the signer's admin key is listed at `org_head` and **not revoked in the latest organisation chain the steward holds** (fetched before acting; the directive is held if it can't be); the times are valid; (`signer`, `nonce`) is new; `replaces` matches (§3); and no chain entry names its hash yet.

**Removal from the organisation** reaches every member device too: the organisation steward relays the directive, sealed, to every organisation mailbox (§10.1). Each device checks it the same way and stops delivering to that person's devices at once, without waiting for its steward (§6). An organisation steward that is offline, or withholds the directive, delays this, and removal then waits for each space's steward.

**The admin panel** is in the app: members, invitations, spaces (names reported by stewards, sealed to the admins) and audit history. No admin website, no directory server.

#### 10.3 Sign-in: the identity provider says who; keys stay on devices
**OIDC.**
- The app signs in as a native public client, with authorisation code, PKCE and a loopback redirect (RFC 8252). It does so **only at the issuer the organisation's policy names**. The joiner sees that issuer's domain and confirms it before the browser opens.
- The OIDC `nonce` is a hash of a fixed label, the joining device's space identity and the invitation or request id.
- **The ID token is the sign-in proof.** The inviting device and the steward check its signature against the issuer's published keys, `iss` against the pinned tenant-specific issuer, `aud`, the `nonce`, `iat` within the invitation's lifetime, and identity by **(`iss`, `sub`)**, never by email alone (an email shown must have `email_verified` true).
- **The nonce binds the token to one device key,** and the reply is signed by that key, so a stolen token can't serve another device. No Almend server is involved.

**SAML.** SAML has no native-app profile like RFC 8252, so it needs a **sign-in bridge** registered with the identity provider. The bridge receives the signed assertion and passes it to the app.
- The app sets the `AuthnRequest` ID to the same label-key-invitation hash, and requires `InResponseTo` to equal it.
- The app checks the assertion's signature against the certificate in the organisation chain, and its audience, validity window and subject.
- **Where the bridge runs is open** (Open question 10). On organisation infrastructure, Almend sees nothing. Hosted by Almend, Almend's operator would see each assertion's identity claims in the clear.
- XML signature checking is a known source of vulnerabilities, so the library gets its own security review.

**SCIM.** The owner decided SCIM is supported. In SCIM the identity provider calls a service's API to create and remove users and queries it for their state. That needs an always-on HTTPS endpoint that holds the directory, which a Relay can't be. **Where that receiver runs is open** (Open question 10): on a machine the organisation controls, or hosted by Almend, which would then hold the directory in the clear. In every option, provisioning becomes signed directives (§10.2), and deprovisioning becomes a removal that every steward carries out (§6).

**Without company sign-in,** spaces use check phrases (§4.2). An organisation can require sign-in for its spaces.

#### 10.4 Audit
The audit history is what every member already holds: the signed space chain and the signed changes. Admins also see the organisation chain. Nothing is stored centrally.

#### 10.5 Retention
Retention (for example "purge comments after a year") is a space setting that honest clients apply. It can't reach removed members' copies or backups, and the setting says so.

### 11. Phases
1. **One shared project between people, no organisation:** steward, chains, keys and per-space identities; invitations with check phrase; the four roles enforced as in §8; projects, files, artifacts (after dn-sync §6.4) and definitions; keep-both; removal stated honestly (§6).
2. **Organisations:** organisation chain, directives, admin panel, OIDC.
3. **SAML and SCIM,** once Open question 10 is answered.
4. **Shared Roles,** after the Role loader and the Roles evaluation. A shared Role only narrows; it never grants more than each member's own approvals (ADR-0033 §3.4).
5. **Later:** per-member keys and precise revocation (§12), a CRDT for long text, a multi-reader mailbox.

### 12. Future work
**Per-member keys and precise revocation:** partial access, limited viewers, removal without re-keying everything (group key agreement such as MLS, RFC 9420, is an option). Access rules in the ontology wait for them, since with full copies they could only be advisory. A shared task board and findings log follow the Roles evaluation (ADR-0033 §9).

### 13. Connectors
Slack first, then Microsoft Teams, through **official APIs only**, on the member's device with that member's approvals (ADR-0013 §9, ADR-0018). Content sent there leaves the space's encryption, and the setup says so. They get their own design.

## Options considered

| Question | Options | Chosen |
|---|---|---|
| Where team data lives | Blind Relay, full copies, clients enforce · a central team server storing operations, encryption optional · peer-to-peer with no Relay | **Blind Relay.** A server would hold team data, which the owner ruled out. Peer-to-peer can't deliver while members are offline |
| Who orders membership | One movable steward · any owner signs, chain merges · the admin signs every chain | **One steward.** Merging concurrent removals risks readmitting someone. Admin signing would need every space key and an organisation for every space |
| Keys | One space key per epoch · per-member or per-item keys · MLS | **One per epoch** for now; the others are future work |
| Where the SCIM receiver runs | A machine the organisation controls · hosted by Almend, which holds the directory in the clear | **Not decided** (Open question 10) |

## Trade-offs
- **Privacy over central features.** No server holds team data, so removal is weak with full copies (§6), permissions rest on honest clients (§8), and there is no server-side search or agents on shared data.
- **Trust in the steward and admins** is made visible, not prevented (§8, §10).
- **More Relay metadata** than for one person's devices (§9), and fan-out that grows with members times devices.
- **SAML and SCIM need an endpoint that sees identity data,** at the organisation or at Almend.

## Consequences
- **`dn-sync`** gains space groups: the space chain with its entries, per-space identities, `head` and `head_pos`, checkpoints with a canonical digest, re-sealing for new devices, per-device sealed chain entries, and the verdict rules of §8. The device group is unchanged.
- **ADR-0016** is used as it stands; cross-Relay delivery depends on Amendment C (Proposed). **ADR-0014 §2** gains a note on per-space identities. **ADR-0007's** stable ids and clocks are met by `dn-sync`.
- **`dn-data`** syncs definitions with versions; **`dn-artifacts`** needs dn-sync §6.4.
- **The app** gains the sharing, membership, conflict, Relay-notice and removal screens, and later admin and sign-in, through the Design System first.
- **Dependencies:** none chosen. **Documents:** `docs/security/shared-spaces.md` (from Appendix A) and the privacy policy's Relay section, for the owner's approval.

## Open questions
1. **Steward placement:** the owner's Node or desktop, or a Node the organisation runs?
2. **Relay per organisation:** should an organisation be able to require its Relay for its spaces while members' own devices use another (ADR-0016 §7)?
3. **Lost steward:** who may take over: any owner after a wait (as ADR-0025 §4.2), a second owner's countersignature, or an admin?
4. **Admin countersignature:** should membership entries in organisation spaces need one? And who is the organisation steward when there are several admins?
5. **Checkpoint frequency** and the cost of the canonical state digest.
6. **Fan-out:** at what size does the Relay need a multi-reader mailbox?
7. **CRDT:** is keep-both enough for long text at first? If not, which fields, and which library?
8. **Invitations by editors:** owners only, or editors too?
9. **History limits:** how many earlier versions of a file a space keeps, and whether the 32-version limit for definitions should be higher in spaces.
10. **SAML bridge and SCIM receiver:** organisation-hosted only, or Almend-hosted too?
11. **Guests** from outside the organisation: allowed, and with which roles?
12. **Phones** as member devices in the first release?
13. **Wipe on removal:** should an honest client delete the space automatically, or only offer to?

## Action items (to be filed as issues)
1. Space chain, steward, per-space identities, space key, request mailbox (§3, §4.1).
2. `head`/`head_pos`, epoch signal, verdict rules and undo (§5.1, §8), with tests for every row of §7 and for convergence when chains arrive in different orders.
3. Checkpoints, digest, first copy and re-sealing (§4.3).
4. Invitations (§4.2) and removal (§6).
5. Collections and keep-both for files (§2, §5), and untrusted-content handling (§2).
6. Screens; `docs/security/shared-spaces.md`.
7. Phase 2 and 3: organisation chain, directives, OIDC, then SAML and SCIM, after library approval and Open question 10.
8. Per-member keys; shared Roles.

## Appendix A: threat summary

| Threat | Protection | What remains |
|---|---|---|
| The Relay reads content | Space key; author and content sealed | — |
| The Relay links people | Per-space identities and admin delivery keys; ids name no one | The clear space id and epoch, grantee keys within a space, fan-out, addresses, timing, invitations (§9) |
| The Relay drops or delays envelopes | Gaps in `seq` noticed; resend | Delay |
| Invitation link intercepted | Sign-in bound to the device key, or the check phrase | An owner who skips the check without sign-in |
| A member edits beyond its role, or names a false head | Each honest client judges each change; a false head is refused and counted against its author (§8) | Its own copy |
| A member leaks the space | — | Full copies by design |
| A removed member reads new changes | Rotate, mailbox rotation, heads, newer-epoch fetch, removal directives | Changes from devices that haven't applied the removal (§6), and everything held before |
| A removed member keeps sending | Cutoff `seq`; grants die with old mailboxes | Mailbox filling until rotation |
| An editor destroys content | Only owners purge; trash, versions | Overwrites beyond kept versions |
| The steward is compromised | Every entry signed and visible; forks stop sync | Every case in §8: false checkpoints (whoever vouches can forge), back-dated cutoffs, a different chain shown to one joiner |
| The organisation steward is compromised | Its entries are signed and visible to every organisation device | It can add admin keys, revoke real ones, change the sign-in policy, and withhold or delay removal directives, and so control membership of every organisation space |
| An admin key is stolen | Revocation entries; directives checked against the latest organisation chain | Until revoked: adding itself or others, removals |
| A directive is replayed | Nonce, expiry, `replaces`, request hash in the chain | — |
| A forged ID token or SAML assertion | Signature, pinned tenant issuer, audience, (`iss`, `sub`), nonce or `InResponseTo` bound to the key | A compromised identity provider |
| A phishing issuer in an invitation link | Sign-in only at the issuer the pinned organisation chain names | A first-time joiner who confirms the wrong domain |
| Content from another member carries injected instructions | Taint under ADR-0033 §3.5; artifact sandbox | Changes to the person's own files at standing approval (ADR-0033 §3.5) |
| A member's device is stolen | Revoke the device; re-key | The copy it held |
