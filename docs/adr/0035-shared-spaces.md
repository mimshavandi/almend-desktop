# ADR-0035: Shared spaces: team sharing over the Relay, end-to-end encrypted, with a full copy on every member's device

**Status:** Accepted 2026-12-19 by the project owner · **Date:** 2026-12-19 (revised 2026-12-19 after security review; Amendment A, backup owner, urgent removal and big files, accepted by the project owner 2026-12-24) · **Deciders:** project owner, lead · **Extends:** [ADR-0014](0014-almend-node.md) (§2, §3), [ADR-0016](0016-almend-relay.md) (§4.4 says shared spaces get their own ADR; this is it), [ADR-0025](0025-node-is-a-role.md), the `dn-sync` design note ([docs/design/dn-sync.md](../design/dn-sync.md)) · **Relates to:** [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0009](0009-security-baseline.md), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0033](0033-roles.md), the data definitions design ([docs/design/data-definitions.md](../design/data-definitions.md))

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

**Who the steward is.** At creation it is the creating owner's Node if they have one, otherwise the desktop they used. It runs no jobs and holds nothing the others don't. It signs entries, wraps keys and checks requests. It moves by `Handover` to another owner's device. **The steward hands over before its own member is removed or demoted.** A `RemoveMember` or `SetRole` aimed at the steward's own member is refused unless a `Handover` comes first. Who may take over a space whose steward is lost is open (Open question 3; Amendment A1 proposes a backup owner).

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
6. **The steward adds the member.** The inviting device sends a request (§3). The steward writes `AddMember` and `AddDevice` together and stores them in one transaction, so a crash leaves both or neither, and nothing is left to repair: with neither, the inviting device resends. It then delivers a **welcome** to the new device's mailbox: the chain, the latest checkpoint, and every member device's sync mailbox with a grant. The joiner believes the welcome only under the steward identity from the link, or through a `Handover` chain from it.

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
3. **Lost steward:** who may take over: any owner after a wait (as ADR-0025 §4.2), a second owner's countersignature, or an admin? *Answered by Amendment A1 (accepted 2026-12-24): a backup owner the steward named, after 24 hours.*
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

## Amendment A (accepted by the project owner, 2026-12-24): a backup owner, urgent removal, and direct transfer for big files

> **Status of this section: accepted by the project owner, 2026-12-24,** with every answer in A5 as recommended. It covers a backup owner who takes over after 24 hours, an urgent removal any owner can start, and direct device-to-device transfer for big files, with the Relay's size limit unchanged. A3 is accepted as the limits for the phase-2 ADR, not as its protocol. This section changes the parts of the ADR that A4 lists, and it answers Open question 3. Phase 1 isn't built yet, so the space chain gets these entries from its first version and nothing needs to be upgraded.

**Why:**
- **Membership changes stall while the steward is offline** (§3). The steward is often a laptop, so an invitation or a removal can wait days. A slow removal is the worse case: §6's window stays open the whole time.
- **A blob over 64 MiB can't go through the Relay** (§4.3, dn-sync §10.3). Between different people there is no other route (§1), so a big file never reaches another member.

**Phases.** A1 (backup owner) and A2 (urgent removal) join phase 1 (§11). A3 (big files) is phase 2. It needs choices about NAT traversal, possibly a new dependency, and amendments to ADR-0014 §4a and ADR-0016 (A3.3), so its protocol gets its own ADR. A3 sets the limits that ADR must keep.

### A1. A backup owner

#### A1.1 Naming the backup owner
- **The create flow offers "Add a backup owner (recommended)".** The creator picks a person and invites them as an owner, marked as the backup (§4.2). A `Create` can't name someone who hasn't joined yet. So the invitee's join reply carries a **standby statement**, and the steward writes `AddMember`, `AddDevice` and `SetStandby` in one answer. A backup owner can also be named or changed later. For that, the chosen device sends a fresh statement in a request.
- **The standby statement** is signed by the standby device's space identity. It covers the label `dn-space-standby v1`, the space id, the steward's space identity, its own space identity, `signed_at` and `expires_at` (at most 7 days later). It names no chain position, so it can be signed before the device is a member. A steward can't name a device that didn't agree.
- **`SetStandby`** is a new chain entry, signed by the steward like every entry. It holds `standby` (the device's space identity, or `null` to clear it) and the statement. Devices check the statement's signature, its expiry at the entry's `signed_at`, and that it names the current steward.
- **Who may name it:** only the person whose device is the steward, on the steward device itself or by a request from one of their own devices. Any other request for `SetStandby` is refused. A backup owner can become steward without anyone else's approval, so naming one is the steward's choice alone. Other owners can request removals and invitations (§7), but they don't get the steward's own powers (§8).
- **Which device can be the standby:** a desktop or Node member device of **another** owner, never a phone (as in ADR-0025 §4.3), and never a device of the steward's own person, because both could be lost together.
- **A designation is void** at any head where its device is removed, its member is removed or demoted below owner, or the steward changes (by `Handover` or `Takeover`). These are facts of the chain, so every device agrees on them. An urgent removal against the standby doesn't void it: an owner who objects to a takeover refuses to co-sign the claim (A1.2 step 3). *(Changed by the project owner, 2026-12-24: the takeover is co-signed, and marks no longer block it.)* The steward clears it with `SetStandby { standby: null }` in the same answer, and the new steward's person is asked to name one.
- **Every member sees** "‹backup› is the backup owner" in the activity list, as for every chain entry. A space with none keeps §3's behaviour, and the membership screen says "Membership changes stop while ‹device› is offline. Add a backup owner so they don't."

#### A1.2 When the backup owner takes over
The trigger is: **the steward has been offline for 24 hours while a membership change waits.** Nothing outside the space can vouch for "offline", and the Relay is blind. So the test devices actually apply is narrower and checkable: **the standby claimed, another owner co-signed the claim, and no steward entry followed for 24 hours on each device's own clock.** "A change waits" only gates who may start a claim. Because the standby is an owner, it can always make a change that waits (A1.5).

*(Changed by the project owner, 2026-12-24: **the takeover is co-signed.** The earlier text let an urgent removal against the standby block a takeover on the devices that held it. A mark that reached only some devices split them for good. Now an objection is a refusal to co-sign, which is signed data, so every device decides the same way. The 24-hour wait stays as a safety delay.)*

**Urgent removals don't block a takeover in any space.** In a space with no third owner, the takeover needs no co-signature and follows the plain 24-hour wait. There, the only defence against a wrongful takeover is the old steward acting within the race window: writing an entry before the takeover counts as signed, or one that removes or demotes the backup owner or clears its designation before the race closes (A1.4).

1. **A waiting change reaches the standby.** A device whose request (§3) has had no answer for 1 hour also delivers it, unchanged, to the standby device's sync mailbox. If the standby's own member made the request, it already holds it.
2. **Claim.** The standby holds a request that is unexpired, not answered in the chain, and from a member allowed to make it. It signs `dn-space-takeover-claim v1` (§3's signed message shape). The claim holds:
   - `space`, `signer`, `signed_at` and `nonce`;
   - `standby_entry`: the hash of the `SetStandby` that names it;
   - `based_on`: the hash and position of its chain head;
   - `old_steward`: read from the chain;
   - `waiting`: the waiting request itself;
   - `reason`: `offline` or `lost` (A1.3).
3. **Co-signature.** If the chain at `based_on` holds a **third owner**, an owner member that is neither the steward's member nor the standby's, the claim needs a co-signature from a current device of one such owner. The standby sends the claim to those owners' devices (A5 question 2 named this countersignature). The co-signer's person sees the claim, its `reason` and the waiting change, and chooses. **Not co-signing is how an owner objects;** there is no other way to block a takeover. The co-signature, `dn-space-takeover-cosign v1` (§3's signed message shape), holds:
   - `space`, `signer` (the co-signing device), `signed_at` and `nonce`;
   - `term`, `based_on` (hash and position), `standby` (the standby device) and `claim`: the hash of the signed claim.
   It sits beside the claim, not inside it, since it signs the claim's hash. A device co-signs only a claim dated no earlier than 5 minutes before its own clock and no later than it, and dates the co-signature by its own clock. In a space with no third owner, no co-signature is needed, and none is accepted.
   The claim and its co-signature go inside an ordinary space envelope to every member device's sync mailbox, the steward's included, and to the steward's request mailbox, so a steward that returns sees it first.
4. **Each device checks the claim at first sight**, and refuses it unless:
   - the signer is the standby that `standby_entry` names, and that designation isn't void at the device's head (A1.1);
   - if the chain at `based_on` holds a third owner, the co-signature is valid: signed by a current device, at `based_on`, of an owner member that is neither the steward's member nor the standby's, naming this space, term, `based_on`, standby and claim, and `signed_at` is no earlier than the claim's;
   - `waiting` is validly signed, unexpired at the claim's `signed_at`, not answered at the device's head, and of a kind its signer may request;
   - `signed_at` is no more than 5 minutes ahead of the device's clock and no more than 7 days old. A co-signed claim that a device still at `based_on` first sees inside a `Takeover` the chain accepted may be older, up to 30 days after the co-signature: such a device holds nothing a `Takeover` could void (step 6);
   - `based_on` is the device's own head. If the device holds steward entries after it, the claim is superseded, and the device sends those entries to the standby.
   The device records the time of first sight and shows "‹backup› will take over as steward unless ‹steward device› comes online. Waiting: ‹change›." With reason `lost`, it shows "‹backup› says ‹steward device› is lost and will take over as steward. Waiting: ‹change›." instead. A device that was online when the claim's `signed_at` passed, but first sees the claim more than 10 minutes later, also shows "‹backup› dated its claim ‹n› hours before this device received it."
5. **The steward stops it** by writing any entry at `based_on` + 1 that reaches the standby before it writes `Takeover`. That includes the new entry **`StandbyStop { claim }`**, for a steward that has nothing else to write. A steward that is signing isn't offline. If its entry comes too late and a `Takeover` exists, A1.4 decides between them. With reason `lost`, a stop or any other benign entry then loses, and only an entry that removes or demotes the backup owner or clears its designation wins, and with a co-signature not even that. Before it signs at that position while a claim is pending, an honest steward fetches the chain from at least one member. If it learns of a `Takeover`, it signs nothing at that position and discards any entry there it hasn't delivered yet.
6. **Takeover.** The standby writes **`Takeover`** at `based_on` + 1 once 24 hours have passed on its own clock since the claim's `signed_at`, provided it holds no stop and its head is still `based_on`. A device follows it only when all of these hold:
   - the `Takeover`'s `signed_at` is at least 24 hours after the claim's and, where it carries a co-signature, at least 24 hours after the co-signature's; and no more than 5 minutes ahead of the device's clock;
   - **24 hours have passed on the device's own clock since it first saw the claim.** This holds for every device, as in ADR-0025 §4.2. A device that first sees the claim and the `Takeover` together, after being offline, waits too. Meanwhile it shows "‹backup› took over as steward. This device follows at ‹time›." and holds changes whose `head` is in the new steward's branch;
   - it carries the claim's co-signature where step 3 needs one, and the chain checks it as in step 4, at `based_on`;
   - it holds no old-steward entry at that position that wins under A1.4.
   A claim not taken up within 7 days of its `signed_at` expires. A device that holds entries after `based_on` refuses a `Takeover` resting on it once the claim has ended, 7 days after its `signed_at` plus 24 hours, co-signed or not: the `Takeover`'s own date is the standby's to choose, so a claim held back for months can't void the entries that came since. **Only at the head** is there an exception: in a co-signed space, a device whose head is still `based_on` and that first sees the claim and its `Takeover` after the 7 days still follows, after its own 24 hours, up to 30 days after the co-signature's `signed_at`, or after the claim's `signed_at` plus 5 minutes if that is earlier, since an honest co-signer signs no later, so a colluding one can't stretch the 30 days. It voids nothing by doing so. After 30 days it refuses, so a claim held back that long doesn't take over a device dormant for months; that device fetches the chain from another member instead.

#### A1.3 What `Takeover` holds, and what changes after it
**`Takeover`** follows ADR-0025 §3's shape where it fits. Every space chain entry carries `term`, as in ADR-0025 §3: 0 at `Create`, +1 at each `Handover` or `Takeover`. `Takeover` holds:
- `term` (+1);
- `new_steward` (the standby's space identity) and `old_steward` (from the chain);
- `based_on`;
- `standby_entry` and `claim` (the signed claim, which carries `waiting` and `reason`);
- `cosign`: the claim's co-signature (A1.2 step 3), or nothing in a space with no third owner;
- `request_mailbox`: the new request mailbox's descriptor.

It is signed with the standby's space identity, so devices check that signature, not the old steward's.

- **The `reason` decides what happens to the old steward device:**
  - **`offline`:** it stays a member. It is an owner's device that was offline, and it already holds every key it could take. If it later turns out to be lost, an owner removes it with an ordinary request, and the removal re-keys (§6).
  - **`lost`:** the new steward's next entries are `RemoveDevice` for the old steward device, then `Rotate`, as ADR-0025 §4.2 step 3 does, so whoever holds it can't read what is synced from then on. The claim screen asks the backup owner which reason applies, and every member sees it.
- **The new steward answers the waiting request first,** then the others, in the next entries. It writes a `Checkpoint` right after the `Takeover` (or after the `lost` case's `Rotate`), so new devices have a digest it vouches for (§4.3).
- **The request mailbox moves.** Only the old steward holds the old request mailbox's keys. The new steward creates a new one and issues grants to every member device, and in an organisation space to each admin device's delivery key for this space (§3, §10.1). Each device gets its grant with its sealed copy of the `Takeover`. Senders resend unanswered requests and directives to the new mailbox, as §3's "resend until answered" rule already says. The old steward closes the old mailbox when it learns of the takeover.
- **No state is handed over.** Request checks rest on the chain: a request is applied once, because its hash is in the chain, and `replaces` is checked against the nonce the chain records. So the new steward needs nothing from the old steward's request store. A request the old steward refused is judged again if it is resent. Its verdict depends on the request and the chain, so the result is normally the same.
- **Epochs** continue from the chain at `based_on`. Only the `lost` case rotates at once. Otherwise the next removal does, as always.
- **Handover** (§3) is unchanged and still the normal way to move the role. A `Handover` signed during a pending claim is an old-steward entry at `based_on` + 1, so it stops the claim. This differs from ADR-0025 §4.2, which refuses such a `Handover`. There, a claim can mean the old Node was stolen. Here, a steward that signs is present, and a `lost` claim protects the space through the removal in the `Takeover` branch.

#### A1.4 How a fork is avoided, and what happens when one starts
The rules in A1.2 make a fork unlikely: an honest steward that returns fetches the chain before it signs, and an honest standby signs only while it holds no stop. A stop can still reach the standby late. The rules below decide every case from signed data only, so all devices converge. They apply between an old-steward entry `E` at `based_on` + 1 and a `Takeover` `T` naming the same `based_on`:

| Case | Winner |
|---|---|
| `T` is co-signed and its reason is `lost` | `T`, whatever `E` is |
| `E` removes the standby's device or member, demotes its member below owner, clears the designation or names another device; or, with reason `offline`, is a `Handover` | `E`, whatever its `signed_at` |
| Otherwise, with no co-signature and reason `offline`: `E` is signed before `T` (`E.signed_at` < `T`'s time, below) | `E`: the steward was present before the takeover |
| Otherwise | `T` |

*(Changed by the project owner, 2026-12-24: the rows are in the order they are tried. A co-signed takeover is decided from signed data alone: with reason `lost` it beats every old-steward entry, and with reason `offline` only the second row can beat it. In a space with no third owner, the third row applies to reason `offline` only, `T`'s time is bounded by this device's first sight, and an old-steward entry that comes late is held, as below. The race closes, as below.)*

- **Why a co-signed takeover ignores `E`'s date.** A device that was offline for the whole window gets `E` and `T` together, with nothing of its own to judge `E` by, and `E.signed_at` is chosen by whoever holds the old key. So in a co-signed space no row reads it:
  - **Reason `lost`:** a third owner agreed the old key is lost, so nothing it signs at `based_on` + 1 counts, and the voided branch's cutoffs aren't kept (below). A steward wrongly called lost was defended earlier, by the third owner refusing to co-sign. After the takeover it is still an owner, and the new steward can add its device again or hand the role back.
  - **Reason `offline`:** only the second row can beat `T`. An honest steward that comes back in the last hours of the wait, and whose entry misses the standby, loses the role. Its changes are undone, but its cutoffs stand, its device stays an owner's, and it can ask for a handover. Naming the same standby again doesn't stand against it, so a holder of the old key can't undo the takeover by re-signing the designation.
  - **Only `lost` is fully robust.** With `offline`, an entry from the old key against the standby (a removal or demotion of it, a `SetStandby` that clears the designation or names another device, or a `Handover`) wins on any device whose race is still open when it arrives, and is refused on a device whose race has closed. So such an entry decides by its arrival, and devices can split, which they then show (§8 step 1). With `lost` no entry from the old key counts, so arrival never matters.
  - Every device, the one that was offline all along included, then decides the same way, provided it comes back before the claim ends. A device that holds an old-steward entry and comes back later refuses the `Takeover` (A1.2 step 6), stays on the old branch and shows the fork (§8 step 1). *Showing it here depends on the caller that delivers chain entries (#1540): it keeps a durable marker that a `Takeover` exists which this device didn't follow, with the `Takeover` as evidence, shows a lasting warning, and acts on membership changes from neither branch until an owner resolves it.* The one exception is an old steward that back-dates a removal of the standby and delivers it only after the others' races closed: a steward that is present and hostile (A1.5).
  - The chain holds `T`'s `signed_at` to at least 24 hours after the co-signature's (A1.2 step 6). An honest co-signer dates its co-signature by its own clock and co-signs only a claim dated within the 5 minutes before it, so **back-dating a co-signed takeover needs the co-signer to collude.** A co-signed takeover gives the old steward no grace from its own first sight of the claim.
- **The second row** keeps a back-dated `Takeover` from discarding the steward's removal of the backup owner itself. A `Handover` replaces the designation's term, so it counts with reason `offline`; with reason `lost` it is the lost key's, and it doesn't. A compromised old steward key can already win the race (A1.5), so it gives the steward no new power.
- **With no co-signature and reason `lost`, the third row doesn't apply.** `E.signed_at` is chosen by the key the claim calls lost. So a benign entry from that key never beats the `Takeover`. The old key wins only through the second row, which a steward wrongly called lost can still use to defend itself.
- **`T`'s time** in the third row is the later of `T`'s `signed_at` and the time this device first saw the claim, plus 24 hours, less 5 minutes; for the standby that wrote `T`, it is `T`'s `signed_at`. So a back-dated `T` can't beat an entry signed while a device was still waiting, which it could have held in time. An old-steward entry signed near the end of the wait can rank differently on devices that first saw the claim at different times. Then they show the fork (§8 step 1), as below.
- **A late entry is held (no co-signature).** A device that has seen a claim takes an old-steward entry at `based_on` + 1 as a stop only if it comes within 48 hours of first sight: its own wait, then the race window. One that comes later is held, not applied, until the claim can no longer be taken over (7 days after its `signed_at`, plus 24 hours). If `T` comes meanwhile, the device follows it, and the held entry is too late to race it. If not, the device applies the held entry then.
- **The race closes.** A device that follows `T` records when, on its own clock. For 24 hours after that, an old-steward entry at `based_on` + 1 races `T` under this table; with no co-signature, no later than 48 hours after this device first saw the claim either. After that, the device refuses it: it doesn't apply it or settle a race with it, and it shows "‹steward device› signed an entry after ‹backup› had taken over; it was not kept." A device that is asleep or offline catches up in one batch before it follows, so it already holds an honest steward's entry by then. Only a delivery that stalls more than 24 hours after a device's own wait arrives too late. So a stolen old-steward key can win the race only in the 24 hours after each device follows, the same window in which it could have written a stop (A1.5). Like any rule on a device's own clock, a delivery stalled past that window can leave devices on different branches. Then they show the fork (§8 step 1), and an owner starts a new space.

- **The losing branch is void**, with one exception: **its cutoffs stand**, except those of an old-steward branch that lost to a co-signed `T` with reason `lost`. A device doesn't keep such a branch from another device either. A `RemoveMember`, `RemoveDevice`, or `SetRole` to a lower role from a voided branch is treated on each device as a standing urgent removal (A2): the device stops delivering to the target and holds its new changes. This lasts until the winning steward writes the same cutoff, or a `DismissRemoval` naming the voided entry's hash (A2.3). The requester's answer has disappeared from the chain, so the requester resends, as §3 says. A voided cutoff aimed at the winning branch's steward member or device is dropped, because §3 doesn't allow removing the steward. This follows ADR-0025 §3's rule that no fork rule brings back a removed device.
- **Everything else in the losing branch is undone:** additions, promotions, settings, standby designations and checkpoints.
  - A device added only in the voided branch isn't a member. Its requester resends, and its changes are held until it is added in the winning chain.
  - A change whose `head` lies in a voided branch is judged as if its `head` were the last entry the two branches share (§8).
- **Keys from a voided branch.** Two epochs can share a number across branches. A device keeps a voided branch's keys until every change sealed under them has been re-sealed under the winning branch's current key (§4.3's re-sealing), then deletes them. Where two keys share a number, it tries both, and AES-256-GCM tells them apart. A device that can't open an envelope under any key it holds for that epoch fetches the chain, as for a newer epoch (§5.1).
- **Two entries at one position signed by the same key** are still a fork, and sync stops (§8 step 1).
- **The losing side is told.** A returning steward whose entries lost sees "‹backup› took over as steward at ‹time›. Changes this device made to membership after that were not kept." The space shows one message for the whole event: **"‹backup› and ‹steward device› both acted as steward. ‹winner› stays steward. ‹n› changes were undone; removals were kept."**

#### A1.5 What a backup owner can and can't do (adds to §8)
- **An honest backup owner** takes over only after 24 hours of the steward's silence with a change waiting. Every member device sees the claim for at least 24 hours on its own clock before following.
- **A malicious backup owner, or one whose device is compromised,**
  - can make the waiting change itself, because it is an owner and may request. So it can become steward after any 24 hours in which the steward is offline, **if a third owner co-signs, or the space has none** (A1.2 step 3). Where there is a third owner, a takeover needs two people to agree. From then on it holds every steward power in §8. That is the trust the steward's person gives by naming it, and it is why only that person may name it (A1.1);
  - can, in a space with no third owner, back-date its claim and `Takeover` so that a steward that came back during the wait loses the race in A1.4, unless the steward's entry removes or demotes the backup owner or clears its designation (A1.4, second row). In a co-signed space no row reads a date the backup owner chose, and the 24 hours run from the co-signer's clock, so shortening them needs the co-signer's collusion (A1.4). It still can't make any device follow sooner than 24 hours after that device first saw the claim. Devices that were online show the back-dating (A1.2 step 4), and removals stand;
  - **can't** take over without a designation the steward signed, without a third owner's co-signature where there is one, make any device follow before that device's own 24 hours, or undo a removal.
- **A malicious co-signer** only adds its agreement. It can't take over itself, and an honest backup owner never claims without a waiting change.
- **A compromised old steward key**
  - **in a co-signed space with reason `lost`,** wins nothing: no entry it signs at `based_on` + 1 beats the `Takeover`, its voided cutoffs aren't kept, and the old device's removal stands on every device;
  - **in a co-signed space with reason `offline`,** wins only with an entry against the backup owner, in the 24 hours after each device follows. That is the residual of a steward that is present and hostile, below;
  - **in a space with no third owner,** can win the race with a back-dated entry in the 24 hours after each device follows, or within 48 hours of its first sight of the claim, whichever comes first (A1.4, the race closes). So a takeover is final only against an honest old steward until then. That is §8's compromised steward, which can already do everything listed there. Removals still stand. **With reason `lost`, the old device's removal stands once the race has closed on a device** (A1.4). Before that, the old key can still win, through the second row only, since signed data can't tell a thief from a steward that came back. *(Changed by the project owner, 2026-12-24: the earlier text said the `lost` removal always stands, which A1.4 contradicted: a voided cutoff aimed at the winning steward is dropped.)*
- **Residual of a space with no third owner:** a device that was offline for the whole window never saw the claim before the old steward's entry, so it can't hold it, and ranks it by the date the old key gave it. A stolen old-steward key can thus keep such a device on its own branch with a back-dated entry, or with reason `lost`, with an entry against the backup owner. That device and the others then show the fork (§8 step 1). In such a space the one defence, the old steward acting within the race window, is exactly what a thief with the old key can fake for devices that weren't online. **The cure is a third owner:** a co-signed takeover is decided from signed data alone (A1.4). *(Accepted by the project owner, 2026-12-24.)*
- **Residual:** a stolen steward device that stays online and keeps writing stops blocks the takeover. The takeover restores liveness when the steward is absent. It doesn't defend against a steward that is present and hostile (owner question 2).

### A2. Urgent removal

#### A2.1 What is signed, and by whom
- **An urgent removal is a space change, not a separate message.** It is one operation in a new append collection, `removal_mark`. It is signed, sealed and delivered like every change (§5.1), with the author's `seq`, `head` and `head_pos`. So §8 judges it like any change: the author's role at `head`, lowered by later cutoffs whose last `seq` is below the mark's. A demoted or removed owner can't make a valid mark after its cutoff, and a mark made before the cutoff stays valid.
- **It holds** `target` (a member id, or one device's space identity) and **`request`: the signed `RemoveMember` or `RemoveDevice` request itself**, so the steward can apply it from the mark alone. The request must name the same target and be signed by the same device as the mark; otherwise the mark is refused whole.
- **Who may make one** (a new row in §7):
  - an owner, for any member except the steward's member;
  - any member, for one of its own devices (a lost phone), except the steward device.
  A mark with any other target is refused whole (§8 step 4).
- **It travels by ordinary fan-out** to every member device, the steward and the standby included. Members forward changes as usual (dn-sync §10.1), and a device that was offline gets it like any other change, or through a checkpoint. The Relay sees an ordinary padded envelope.
- **The mark changes nothing in the chain.** It makes each device act on a removal the author was already allowed to request, before the steward confirms it. The steward answers the embedded request as it answers any removal (§3, §6). While the mark stands, the steward ignores the request's `expires_at`: the mark's time is already fixed by its acceptance under §8.

#### A2.2 What a device does on receipt
1. **Judge it** under §8 like any change. If the device's chain doesn't reach `head_pos`, it holds the mark and fetches the chain, as for every change. **A device doesn't act on a mark whose target is the steward's member or device at the device's own head,** even if the mark names an older `head` where it wasn't. That changes only when the device holds the target's changes, never a verdict.
2. **Once accepted, act at once, without waiting for the steward.** The device:
   - stops delivering new changes to the target's devices, and leaves them out of fan-out, forwarding, checkpoint and snapshot serving, and direct transfer (A3);
   - **holds** the target's changes from then on. It neither applies nor refuses them. If the steward confirms the removal, §6's cutoff `seq` decides which count; if the steward dismisses it, they are judged as usual. The point where holding starts is local to each device and is only a hold boundary: every verdict on a held change still comes from the chain (§8).
   - It does **not** rotate its mailbox; the removal does that (§6 step 3). The target can still deliver into it, but whatever it delivers is held.
3. **Show it.** "‹owner› removed ‹member›. Waiting for ‹steward device› to confirm. This device has stopped sending ‹member› changes."

#### A2.3 How a mark ends
A mark has **no time limit.** It ends only through the chain, so an offline steward can't let a real removal lapse:
- **Confirmed:** the steward's `RemoveMember` or `RemoveDevice` names the mark's request, and §6 applies from there.
- **Dismissed:** the steward writes the new entry **`DismissRemoval { targets, reason }`**. `targets` lists the hashes of marks, or of cutoffs from a voided branch (A1.4), that it dismisses. It does so when a request is invalid under its check by role (§3): the target is the steward's, or the request is superseded. Each device lifts those holds and judges the held changes as usual (§8). **A steward can't dismiss a mark against its own device or member**, so one a backup owner carried into a `Takeover` can't be dismissed by that backup owner. It holds the backup owner's changes on those devices until the backup owner, now steward, hands over or the mark's author's request is applied by a later steward; it never decides whether a `Takeover` is followed (A1.2).
- **Pruned:** once the chain confirms or dismisses a mark, the mark is an ordinary applied change and is compacted like any other (dn-sync §9.2).

#### A2.4 What misuse of a mark is bounded by
- **A mark carries only a right the author already has.** The steward's check is by role (§3), so an owner's valid removal request is applied anyway. A mark doesn't add anyone, change a role, read more, touch the chain or the space key, or cut off the steward. What it adds is speed: honest devices act before the steward checks.
- **While the steward is offline, a malicious owner's marks act without that check.** In a space with no backup owner, that lasts until the steward returns. The steward then confirms valid removals and dismisses invalid ones. The targets' work is held, not lost.
- **Every mark is signed and shown to every member,** so misuse is attributed to its author.
- **Two owners who mark each other** are both cut off until the steward answers. The steward applies the first valid removal. The second mark's author is then cut off, so §8 refuses any mark it made after its cutoff `seq`, and the steward dismisses a pending one. This fails closed.

#### A2.5 How this shortens §6's window
§6's window had two parts: delivering the removal needed the steward, and every device had to apply it. With a mark:
- **Delivery no longer waits for the steward.** A device stops delivering to the removed member as soon as it accepts the mark. The mark travels as fast as any change, whether or not the steward is online.
- **What remains:**
  - a device that is offline keeps the window open for its own changes until it returns (unchanged);
  - **until the steward's `Rotate`, the removed member still holds the current key.** A mark stops delivery, not encryption. A removed member who gets envelopes another way (a Relay operator colluding with it, or a captured envelope) can read changes made before the `Rotate`. With a backup owner (A1), and an online backup device, the earliest `Rotate` comes about 25 hours after the request (1 hour before it reaches the standby, then the 24-hour wait). It can come later than that.
- **§6's removal confirmation becomes:** "‹member› keeps everything they already have from this space. Devices stop sending them changes as soon as they hear of this removal; ‹n› haven't yet. The space is re-keyed when ‹steward device› confirms."

### A3. Big files: direct transfer between devices (phase 2, own ADR)

#### A3.1 The rule
- **The Relay's limit stays:** blobs up to 64 MiB go through it as today (§4.3, dn-sync §10.3).
- **A blob over 64 MiB goes directly, end-to-end encrypted, from a member device that holds it (the holder) to the one that needs it (the requester),** when both are online and can connect (A3.3). Any current member device that holds the blob can be the holder, not only its author's. The requester checks every byte (A3.5).
- **When no device holding it is online:** the file shows **"Waiting for ‹name› to come online."**
- **When both are online but no connection can be made,** the file says so rather than waiting silently: "‹name› is online, but your devices can't connect directly. ‹what would help›." For example: "Connect to the same network, or ask ‹name› to turn on their Node."
- **A Node does the sending** when either side has one that is a member device of the space (§3, `AddDevice` of kind node):
  - **holder's side:** the Node holds the space like any member device, including the blob, and it is always on, so it serves the blob while the author's laptop is closed;
  - **requester's side:** the requester's Node fetches the blob when a holder is online, then passes it to the person's other devices over their own paired channel (§1 allows a person's own devices to pass space data over it).
  A Node helps with **time**, not with **reachability**. It listens only on local-network addresses unless its person opened a path (ADR-0014 §4a), so it faces the same NAT limits as any device (A3.3).
- This replaces §4.3's "a blob over 64 MiB waits for one of the person's own devices or is skipped" once phase 2 ships. Until then, §4.3 stands.

#### A3.2 Transport: the paired channel's design, keyed by space identities
**No new transport and no new crate.** The connection reuses the design and code of `dn-sync`'s paired channel (ADR-0014 §2, `transport.rs`): TLS 1.3 only, with rustls and the aws-lc-rs provider; raw public keys (RFC 7250); no certificate authority and no session resumption; length-prefixed frames; channel binding from the TLS exporter. With the existing dependencies (tokio, rustls, tokio-rustls), it runs over TCP. What is new code in `dn-sync`:
- **Space identities on both sides.** Each side presents its space identity's Ed25519 key (§4.1), never its device identity. Space identities are per space, so the peer learns nothing that links this device to its other spaces by key.
- **Pinned on both sides.** Today the Node side accepts any client key and decides afterwards. Here, **the requester is the TLS client and pins the holder's key; the holder is the TLS server and pins the requester's key.** Both keys come from the space chain at each side's own head, and the handshake fails for a key that isn't a current, unmarked member device's. That needs a new verifier for the server side.
- **Separate names.** It has its own ALPN, protocol name and exporter label (for example `almend-space-blob`, decided in the phase-2 ADR), so a space key can't open a device-group session, and the reverse.
- **One blob per request, by hash.** Before sending, the holder checks three things: the hash is named by a record in the space whose verdict is accepted (§8); the requester is a current member device; and the requester isn't marked (A2). It closes open transfers to a device as soon as it applies that device's removal or mark.

The other crates: `dn-relay` carries the set-up messages through existing mailboxes, unchanged unless owner question 5 adds address reflection. `dn-node` serves and fetches as a member device.

#### A3.3 Connection set-up through Relay signalling, and NAT
1. **Request and offer.**
   - The requester sends `BlobRequest` to the holder's sync mailbox. It holds the blob hash, `signed_at`, a nonce, an expiry of at most 10 minutes, and the requester's TLS client key.
   - The holder answers `BlobOffer` to the requester's sync mailbox, with the same hash and nonce, and its **candidate addresses** (step 2).
   - Each is signed with its sender's space identity, sealed with HPKE to the receiver's space identity, padded to 4 KiB, and delivered under the grants each already holds (§3, dn-sync §10.2). Each side keeps a table of (`signer`, `nonce`) until expiry and refuses repeats.
   The Relay carries them like any envelope and learns no address from their content.
2. **Candidates.** The holder offers only:
   - **local-network addresses:** RFC 1918, IPv6 unique-local and link-local, as ADR-0014 §4a allows a Node to listen on;
   - **a path the user opened** under ADR-0014 §4a item 3: an overlay or VPN interface, or a forwarded port. These are offered only if the user chose them for that device.
   - **Never UPnP or NAT-PMP** (ADR-0014 §4a).
   The holder listens on them **only for the life of that offer**, and accepts only the pinned requester key.
3. **Only the requester dials.** It tries the holder's candidates. The holder never dials addresses a requester names, so a member can't use it to probe the holder's network. The holder limits requests per requester, and how many transfers run at once. Phase 2a stops here: same network, or an opened path.
4. **Across two NATs with nothing opened,** phase 2a can't connect, and the screen says so (A3.1). Getting through needs one of two things, each a decision for the phase-2 ADR and the owner (owner question 5):
   - **TCP hole punching with no new dependency.** Each device needs to learn its public address and port. The simplest source is a small **address reflection** call on the Relay ("this is the address I see you at"). The Relay already sees that address (§9); returning it to the device adds nothing to what the Relay knows, as long as it stores nothing. Then both sides do a TCP simultaneous open with tokio, and the requester stays the TLS client. This works behind fewer NATs than UDP.
   - **QUIC over UDP with hole punching**, which gets through more NATs. It needs a QUIC library (for example `quinn` with its dependencies). That is a **new dependency** and needs the owner's approval. It also needs the same address reflection.
   Either way, the phase-2 ADR also amends ADR-0014 §4a (a device accepting a connection from a public address) and ADR-0016 §2 (the reflection call in the Relay's API).
5. **No stream relay.** A server that forwards the transfer when no direct path exists would be the Relay carrying big files by another name. That contradicts the Relay limit, so it isn't proposed.

#### A3.4 What the Relay and others learn (adds to §9)
- **The Relay:** a request and an offer between two mailboxes in one space, each padded to 4 KiB, with their timing. A request and an offer with no change envelopes after them suggest a direct transfer. With address reflection, it also learns that a device asked for its address, which it already sees. **It sees neither the transfer, nor the file's size, nor its content.**
- **The other member learns this device's network addresses.** That is new: until now different people reached each other only through the Relay (§1). Local-network candidates also show the internal address of the network the device is on.
- **So direct transfer is asked for, per space and on each device, before its first use:**
  - **on the requester:** "To get ‹file› (1.2 GB) from ‹name›, your devices connect directly. ‹name›'s device will see your network address, and yours will see theirs.";
  - **on the holder, before it first offers:** "‹name› wants to get files from this device directly. Their device will see this device's network address." The holder answers "not allowed" until its person agrees, and the requester shows A3.1's message.
  Each answer is remembered per space and can be changed in the space's settings.
- **Networks in between** see a TLS 1.3 connection between two addresses, with its volume and timing. They see neither keys nor content.

#### A3.5 Blob integrity
- **The record names the blob** by SHA-256 and size, as today (dn-sync §10.3). A blob over 64 MiB also names **`chunks`**: the SHA-256 of the list of its 1 MiB chunks' SHA-256 hashes. The record is signed by its author, so the list is bound to the author's signature.
- **The requester:**
  - gets the chunk list first, and checks it against `chunks`;
  - checks each chunk as it arrives, and resumes from the last good chunk;
  - refuses anything past the named size;
  - checks the whole SHA-256 before the blob is used.
  A holder that sends a bad chunk is disconnected, and the requester tries another holder.
- **Before downloading,** the requester checks free disk space against the named size, and the space's size cap for downloads without asking (owner question 7). A member who may add files can name a blob of any size, and the cap stops it from making everyone download huge files.
- **A blob whose record is refused** (§8) is never fetched, and one no record uses any more is deleted (dn-sync §10.3).

### A4. Changes to the rest of this ADR
- **§3, entries:** every entry carries `term` (A1.3). Adds `SetStandby`, `StandbyStop` and `DismissRemoval`. `Takeover` gets the fields in A1.3.
- **§3, "Who the steward is":** a lost steward is replaced by the backup owner (A1). Open question 3 is answered by A1.
- **§2, collections:** adds `removal_mark` (A2.1).
- **§4.3:** the 64 MiB rule changes in phase 2 (A3.1).
- **§5.1 and §8 step 1, forks:** a fork is two entries at one position signed by the same key. An old-steward entry and a `Takeover` at one position are settled by A1.4. After a `Takeover`, the current steward names the copy that stands in an equivocation.
- **§6:** step 1 becomes "every honest device stops delivering as soon as it accepts the mark (A2)". The window and the confirmation change as A2.5 says.
- **§7, the role table:**
  - "Mark a member removed at once" is allowed for owners;
  - "Mark one's own device removed at once" is allowed for every role;
  - "Be the backup owner" is allowed for owners only.
- **§8:** a backup owner's powers (A1.5), and an owner's powers through marks (A2.4). Verdicts stay a pure function of the change and the chain. A mark's hold, and the wait before following a `Takeover`, only delay when a device applies a verdict; they never change one.
- **§9:** A3.4. A claim travels in an ordinary space envelope, so the Relay sees one more fan-out, not a claim.
- **Appendix A**, new rows:

| Threat | Protection | What remains |
|---|---|---|
| The steward is offline and a removal waits | Urgent removal (A2) stops delivery once each device accepts the mark; the backup owner takes over after 24 hours (A1) | Devices that are offline; the old key until `Rotate` |
| A backup owner takes over wrongly | Only the steward's person names it; a third owner co-signs where there is one; every device waits 24 hours from its own first sight of the claim; in a space with no third owner, any steward entry signed earlier wins; removals stand, except those a lost key signs after a co-signed claim | Two owners who agree; in a space with no third owner, a back-dated claim that wins a race against a steward that came back during the wait (A1.5) |
| A stolen steward device blocks or voids the takeover | Reason `lost` removes it and re-keys; with a co-signature none of its entries win, and otherwise its benign entries never win; the race closes 24 hours after each device follows | A steward that is present and hostile; in a space with no third owner, its key used in the race window, or against a device that was offline all along (A1.5, §8) |
| An owner misuses urgent removal | It needs the right to remove, judged under §8; it is signed and shown; the targets' work is held, not lost | Delivery to the targets stops until the steward answers |
| A big file is swapped in transit | Chunk list and whole-file hash bound to the author's signed record | — |
| A member learns another's network address, or probes their network | Both sides agree per space; only the requester dials, and only addresses the holder offers | Once allowed, by design |

### A5. Questions for the owner, and the owner's answers (2026-12-24)
The owner accepted every recommendation below.

1. **Who may name the backup owner?** *Decided, as recommended:* only the person whose device is the steward (A1.1). If any owner could name one, they could make themselves steward after 24 hours.
2. **A stolen steward device that stays online can keep stopping takeovers,** and a stolen steward key can void one with a back-dated entry. Accept this for now, or add an override? An override would need a second owner's countersignature, which two-owner spaces don't have. *Decided, as recommended:* accept it, and say it on screen. The remedy is a new space, and a real fix belongs with Open question 4 (an admin countersignature).
3. **Should an urgent removal lapse after some time?** *Decided, as recommended:* no. It ends only through the chain (A2.3). Otherwise an offline steward would readmit someone by its silence. The cost of misuse is delivery stopped to the targets, and it can only come from someone with the right to remove.
4. **Should any member be able to mark its own device removed** (a lost phone)? *Decided, as recommended:* yes. It is the same right as removing its own device (§3), only faster.
5. **Getting through NAT for big files.** *Decided, as recommended:*
   - phase 2a: same network and user-opened paths only, with no new dependency and no Relay change;
   - then measure how often it fails;
   - in the phase-2 ADR, choose between address reflection on the Relay with TCP simultaneous open (no new dependency) and QUIC over UDP (a new dependency, for example `quinn`, for the owner to approve).
   No stream relay in either case.
6. **Direct transfer shows network addresses between members.** Should it be on by default? *Decided, as recommended:* no. Ask on both devices, per space, before the first transfer (A3.4), and remember the answer.
7. **The size cap for a blob fetched without asking.** *Decided, as recommended:* 4 GiB by default; owners can change it per space. Bigger files show "‹file› is ‹size›. Download?".
8. **A separate ADR for big files?** *Decided, as recommended:* yes. A3 sets its limits; the protocol, the NAT choice and any new dependency go there.
9. **Organisation spaces.** Should an admin be told of a claim, or be able to name the backup owner? *Decided, as recommended:* admins see each `Takeover`, with the claim inside it, in the audit history (§10.4), as they see every chain entry, and naming stays with the steward's person. An admin countersignature is Open question 4.

### A6. Notes from building it (proposed, for the owner)
These are details the build settled. They narrow Amendment A and change none of its answers.

- **A standby statement also names the steward's term** (A1.1), so it can't be used in a later term of the same steward.
- **A statement's expiry is checked at the `SetStandby`'s `signed_at`, which the steward sets.** A steward that back-dates the entry could use a lapsed statement within its own term. This rests on an honest steward, which already holds every power in §8; the standby's agreement still can't be made up.
- **Only the standby that stands is answered about the chain** (A1.2 step 4). A claim from anyone else, including a standby since cleared or demoted, is refused, and no entries are sent back.
- **A device keeps one claim per standby and term.** A later claim by the same standby replaces the earlier one, and its 24 hours start when it is seen, so sending new claims only makes the standby wait longer.
- **A device checks a claim at its first sight, even when it first sees it inside a `Takeover`** (A1.2 steps 4 and 6). It checks it on its own clock against the chain up to the claim's `based_on`: the standby that stood there, at most 7 days old, and a waiting request that still held. A claim too old at first sight is never followed, however its `Takeover` is dated, except a co-signed one on a device still at `based_on`, within 30 days of the co-signature (A1.2 step 6).
- **A claim the chain stopped is kept until no device could still follow it**: 7 days after its `signed_at`, or its first sight here if later, plus the 24 hours after that. A `Takeover` resting on it can still win a race against the entry that stopped it (A1.4), and its first sight must not start again.
- **A device that kept its branch learns the other branch's cutoffs** from a device that held it. The branch must check out entry by entry and lose the race, so the voided cutoffs stand on every device (A1.4).
- **Only the backup owner that stood after the entry before a `Takeover` can sign it**, so a junk `Takeover` costs a device one signature check before any replay.
- **A chain from another device that holds a `Takeover` is refused whole.** A device follows a `Takeover` only one entry at a time, after its own checks and wait (A1.2 step 6); only a chain it stored itself is read back with the `Takeover`s it followed.
- **A device keeps one losing branch per race position and signer** from other devices, of at most 64 entries and 8 cutoffs, as many as one change of urgent removals (A2.4), since the old steward's key can sign any number of branches. At one position a branch starting with a `Takeover` has one possible signer, the standby that stood, and any other branch the old steward, so the slot is kept by which of the two it starts with. A `Takeover` branch whose standby the winning branch removed or demoted isn't kept, so a standby the steward removed plants no cutoffs. Junk from the old key itself can still take its own slot first: the honest old steward's real branch and a thief's share a signer.
- **Voided entries that cut nobody off are forgotten after 7 days**, once changes made on them could be re-sealed and judged. Voided cutoffs end only as A1.4 says.
- **Winning a race stores the winning chain and the voided branch in one transaction**, so a crash leaves the device on one branch or the other, never between.
