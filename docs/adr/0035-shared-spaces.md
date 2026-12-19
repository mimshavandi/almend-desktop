# ADR-0035: Shared spaces: team sharing over the Relay, end-to-end encrypted, with a full copy on every member's device

**Status:** Proposed · **Date:** 2026-12-19 (revised 2026-12-19 after security review) · **Deciders:** project owner, lead · **Extends:** [ADR-0014](0014-demios-node.md) (§2, §3), [ADR-0016](0016-demios-relay.md) (§4.4 says shared spaces get their own ADR; this is it), [ADR-0025](0025-node-is-a-role.md), the `dn-sync` design note ([docs/design/dn-sync.md](../design/dn-sync.md)) · **Relates to:** [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0009](0009-security-baseline.md), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0033](0033-roles.md), the data definitions design ([docs/design/data-definitions.md](../design/data-definitions.md))

This ADR decides the design. It doesn't implement it. Screens go to the Design System for the owner's review before any code. Anything undecided is listed under Open questions. The threat detail is in Appendix A and moves to `docs/security/shared-spaces.md` before phase 1 is built.

## Context

Today `dn-sync` keeps one person's desktop, phone and Node in step through a **device group**. One Node orders membership, one group key seals every change, and the Relay carries sealed envelopes between devices that aren't online together (dn-sync §8, §10.2; ADR-0016 §4.3).

People who work together need to share a project, its files and artifacts, and its definitions (terms, metrics and joins, and the ontology built on them), so that "revenue" means one thing for everyone. They also need control: who is in, who may change what, how someone is removed, and for organisations, sign-in with the company's identity provider.

**The owner's direction (2026-12-19):**
1. Team sharing runs over the **blind Relay** (ADR-0016). **No central server stores team data.** This replaces an earlier design in which a central team server stored every space's operations and could optionally read them.
2. Shared spaces are **always end-to-end encrypted**.
3. In the first release, **every member, viewers included, holds a full local copy**. Per-member keys and precise revocation come later (§12).
4. **Roles per space:** owner, editor, commenter (reads and comments) and viewer. An **organisation admin** manages membership.
5. Organisation sign-in supports **OIDC, SAML and SCIM**.
6. A team uses an **Almend-hosted or organisation-hosted Relay**.
7. **Shared first:** projects, artifacts and definitions. **Shared Roles come later,** after the Role loader and the Roles evaluation (ADR-0033 §10).
8. **Connectors:** Slack first, then Microsoft Teams, through official APIs only (§13).
9. **No libraries are chosen.** CRDT, OIDC and SAML libraries are options only. Each new dependency needs the owner's approval.

A device group has one person and one Node. A space has several people, each with several devices, any of whom may be offline for days. It needs its own membership, key, ordering and permissions, and they have to hold even though the Relay can't read anything.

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

A person's own data and their spaces never mix. A space change carries that space's id, is signed with a space identity and is sealed with that space's key. A device in five spaces is in six groups: its own and five spaces.

**Routes between people.** In the first release, envelopes between different people's devices travel **only through Relay mailboxes**. No direct channel between different people's devices is defined. A person's own devices may pass space envelopes to each other over their existing paired channel (ADR-0014 §2), because they are already authenticated to each other.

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

**Share links.** Any member who can read an artifact could share it by link (ADR-0015), and that copy leaves the space. An owner can turn share links off for the space. Honest clients obey that setting; nothing stops a member from copying the artifact by other means.

### 3. The space chain and the steward

| Entry | Holds |
|---|---|
| `Create` | Space id, the steward's space identity, the creating owner, epoch 0, and for an organisation space the organisation id and its chain's root hash (§10.1) |
| `AddMember` | Member id (16 random bytes), display name, role, and for an organisation space the sign-in identity (`iss`, `sub`) (§10.3) |
| `AddDevice` | A device's space identity public keys, its kind, its member, its sync mailbox (id, keys, Relay), and the **current** epoch's key wrapped to it |
| `SetRole` | A member's new role, and for each of their devices the last `seq` judged under the old role |
| `RemoveDevice`, `RemoveMember` | Who, who asked, and for each device the last `seq` accepted from it |
| `Rotate` | The new epoch, and its key wrapped to each remaining device |
| `Checkpoint` | A state digest at a vector (§4.3) |
| `Handover`, `Takeover` | The steward role moves, in the shape of ADR-0025 §3 |

Every entry that answers a request names the **hash of the request or directive** it answers, so a resent request finds its answer already in the chain and is not applied twice.

**Why one steward.** A chain with a single signer can't fork unless its key is misused, so every member converges on one membership order. The device group works this way. The space chain follows the shape of `dn_sync::membership`, but its entries, role field and checkpoint are new code, not a reuse.

**Who the steward is.** At creation it is the creating owner's Node if they have one, otherwise the desktop they used. It runs no jobs and holds nothing the others don't. It signs entries, wraps keys and checks requests. It moves by `Handover` to another owner's device. **The steward hands over before its own member is removed or demoted.** A `RemoveMember` or `SetRole` aimed at the steward's own member is refused unless a `Handover` comes first. Who may take over a space whose steward is lost is open (Open question 3).

**Content sync never waits for the steward.** Adding, removing, re-keying, role changes and checkpoints do. The space's page says "Membership changes wait for ‹device› to come online."

**Requests and directives: a durable path.** The call mailbox (ADR-0016 Amendment B) doesn't fit these. Its one-hour TTL, 10-minute freshness, no-resend rule and member-only senders are wrong for a steward that may be offline for days. So:
- **The steward owns a restricted request mailbox** for the space, with a 30-day TTL (ADR-0016 §6's maximum). It grants delivery to every owner device in the space, and in an organisation space to every admin device listed in the current organisation chain (§10.1). It renews the grants as membership changes.
- **A request** (from an owner) or **directive** (from an admin) is a signed message in ADR-0014 §6a's envelope shape: a label (`dn-space-request v1` or `dn-space-directive v1`), a newline, and a `canonical_json` object with `space`, `signer`, `signed_at`, `nonce`, `replaces`, `expires_at` (at most 7 days after `signed_at`) and the kind's fields. A directive also names the organisation chain head it was made under (§10.2).
- **The sender resends** until the answering entry appears in the chain, or a signed refusal comes back. Sending again is safe, because the steward refuses a request whose hash an entry already names, and its nonce table keeps (`signer`, `nonce`) until `expires_at`.
- **Who may ask:** an owner device, checked against the space chain. An admin who is not a member of the space is authorised by the organisation chain the space's `Create` pins (§10.2).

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
2. **The owner's device makes the invitation:** a one-time key pair and an invitation mailbox. The link carries:
   - the Relay address and mailbox id;
   - the one-time X25519 public key;
   - the steward's space identity;
   - the expiry (default 7 days);
   - in an organisation space, the organisation id and its chain root hash.

   The link carries **no space name, member names or content**.
3. **The invitee's app** makes a space identity and a sync mailbox. In an organisation space it also signs in (§10.3).
4. **The reply** is signed with the joining device's space identity, sealed with HPKE to the one-time key and padded to 4 KiB (as in dn-sync §10.4). It carries:
   - the public keys;
   - the person's name;
   - the sync mailbox, with grants for the steward and the inviting device;
   - in an organisation space, the sign-in proof.
5. **The inviting device checks who replied:**
   - **With company sign-in:** the proof must pass §10.3, and its (`iss`, `sub`) must equal the invited identity.
   - **Without it:** both devices show a check phrase (a hash of the one-time key and the joiner's keys, like ADR-0014 §2's), and the owner confirms it with the invitee by call or in person. **If the owner skips this, whoever got the link first could join.** The screen says so, and skipping is a separate, deliberate action.
6. **The steward adds the member.** The inviting device sends a request (§3). The steward writes `AddMember` and `AddDevice`, then delivers a **welcome** to the new device's mailbox: the chain, the latest checkpoint, and every member device's sync mailbox with a grant. The joiner believes the welcome only under the steward identity from the link, or through a `Handover` chain from it.

**A member's other devices** join through a request from an existing device of that member. It carries the new device's space identity, which the two devices exchanged inside the person's own device group.

#### 4.3 The first copy, and checkpoints
- **The steward writes `Checkpoint` entries:** a vector, and a SHA-256 **state digest** over the space's records at that vector, in a canonical form. That form is new: `snapshot.rs` builds a Node snapshot but defines no digest, and compaction keeps no per-field proofs. It writes one when it has applied enough changes since the last, and when asked.
- **A new device** receives the records at a checkpoint's vector from any member device, sealed with the current space key under the snapshot label, through its mailbox in 1 MiB chunks. Blobs follow under dn-sync §10.3's limits; a blob over 64 MiB waits for one of the person's own devices or is skipped with "Too large to sync through the Relay".
- **It accepts the state only if its recomputed digest equals a checkpoint in the chain.** Then it applies the changes after that vector as normal. Who sends the state doesn't matter; the steward's signature on the digest is what counts.
- **Whoever vouches can forge.** The steward could sign a digest of false state, and a new device couldn't tell. This is listed under steward compromise (§8) and in Appendix A.

### 5. Ordering and merging

#### 5.1 What carries over from dn-sync, and what's new
Unchanged:
- change numbers and vectors (§4.1);
- the hybrid logical clock and its 10-minute limit (§4.2, §4.3);
- scan, then apply (§3.6);
- duplicates and equivocation (§9.3), where the steward, not a Node, names the copy that stands;
- compaction (§9.2);
- padding to buckets (§10.2).

**New: each space change names the chain head** it was made under (a `head` field, so a space change is a new change format version). Two things follow:
- A receiver that doesn't hold that head **holds the change** and fetches the chain from the sender or the steward before judging it (§8).
- **Stale devices learn of membership changes.** Any change from an up-to-date member carries a newer head, so the first such change a stale device receives makes it fetch the chain and apply the removal (§6).

**Fan-out.** A change goes to every other member device's mailbox: 19 deliveries in a space of 10 people with two devices each. That's fine at first. Larger spaces would need a mailbox that several devices read, which the Relay doesn't have (Open question 6).

**Relays.** Each device's mailbox descriptor names its Relay, and senders deliver there. This relies on ADR-0016 Amendment C1's descriptor, which is still Proposed. ADR-0016 §7 ("one Relay at a time") governs the device's own mailboxes, not where it delivers. If Amendment C isn't accepted, every member of a space must use the same Relay.

#### 5.2 Conflicts

| What | Rule |
|---|---|
| Scalar fields | Last write wins (dn-sync §6.1) |
| Text fields | Keep both (dn-sync §6.2): "Changed by ‹member› and ‹member› at the same time. Keep this, keep the other, or edit." |
| Project file content | **Keep both**: the later is the file, the other stays beside it as "‹file› (‹member›'s version)" |
| Artifact versions, definition versions | Keep both as a fork (dn-sync §6.4): "Edited by two people"; a person picks which carries on |
| Comments | Append, in (clock, id) order |

**Sync never merges text in the first release.** Keep-both suits short fields and whole files, where concurrent edits are rare. It becomes tiresome for long text that several people edit at once, such as an artifact's source. A CRDT would help there. Options only: **Automerge** and **Yrs**. A CRDT document would travel inside the same signed, sealed envelopes, so it changes the merge, not the security model (Open question 7).

#### 5.3 Shared definitions
- **No approval gate:** an editor's change takes effect at once.
- **Every change is a new version,** naming the member who made it.
- **Every member is told** of the change in the space's activity list.
- **The editor is warned first** that the definition is shared, who set it and what uses it.
- **Inside each device the existing rule holds:** the assistant only suggests, and only the person saves. Sharing adds the role check.

### 6. Removing a member, and what they keep

**In the first release, removal re-keys the space going forward. It doesn't take back what the removed member has, and it takes effect for each member only when that member's device applies it.**

1. **The device that asked** stops delivering to the removed member's devices at once and holds their new changes, as dn-sync §8.2 does.
2. **The steward writes `RemoveMember`**, with the last `seq` accepted from each removed device, then **`Rotate`**, with the new key wrapped to the remaining devices only.
3. **Each remaining device, once it applies the removal:**
   - stops delivering to the removed devices;
   - seals new changes with the new epoch;
   - rotates its sync mailbox and issues new grants to the remaining devices (dn-sync §10.2).
4. Changes from removed devices after their last accepted `seq` are refused by every member.

**The window.** The removed member's own mailboxes stay open under grants they issued. **A member device that hasn't applied the removal keeps sealing with the old key and delivering to the removed member, so the removed member can read new changes from that device until it catches up.** Several things shorten the window:
- the steward delivers the removal to every member's mailbox;
- in an organisation space, a removal directive reaches every member device, which stops delivering to the removed member at once (§10.2);
- any change from an up-to-date member carries the new head (§5.1).

A device that stays offline keeps the window open for its own changes until it returns. The removal screen says how many devices haven't confirmed it yet.

**What the removed member keeps:** everything their devices already hold, including the history, files, artifacts, definitions and comments, and every key up to the old epoch. That is enough to open any old envelope they captured. Their copy isn't wiped. An honest client offers to delete the space when it applies its own removal. A modified client, an offline device or a backup keeps everything.

**The removal confirmation says:** "‹member› keeps everything they already have from this space. They won't get changes made after every member's device has caught up. ‹n› devices haven't caught up yet."

**A role change** is a `SetRole` entry with no re-key: a demoted member still reads, so a new key would protect nothing.

**"Delete all local data"** (ADR-0016 §6) also leaves every space. It sends a leave request to each steward and closes the device's space mailboxes. A mailbox it can't close is listed with the date its messages expire.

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

1. **Hold until the head is known.** If the change's `head` isn't in the device's chain, the device holds the change and fetches the chain. A `head` that is still unknown after the full chain is fetched is a forgery or a fork, so the change is refused.
2. **Open and verify** the change against the author's space identity at that head (dn-sync §7.2).
3. **The author's role** is the role at `head`, unless a later entry fixes a cutoff for that device (`SetRole`, `RemoveDevice`, `RemoveMember`) below the change's `seq`. Then it is the role after the cutoff, or no role. Nothing in the change itself is trusted for the role.
4. **Each operation is checked against that role** (§7). A change with any operation the role doesn't allow is refused whole.
5. **A refused change still counts as applied, with no effect.** It advances the author's vector, so the author's later changes don't stall: change numbers have no gaps (dn-sync §4.1). Refusals are counted per member and shown.

**The verdict only moves one way.** `head` is fixed in the change, and later entries only add cutoffs, so a verdict can go from accepted to refused, never back. When a cutoff refuses a change a device already applied, the device undoes it. It does so by installing the steward's next checkpoint (§4.3) and reapplying the changes after it. The member sees: "‹member›'s changes after ‹time› were not accepted, because their role changed."

**A malicious member can:**
- read, copy and leak the space, and keep it after removal (§6);
- do anything its role allows, badly (an editor can overwrite files and definitions; history, versions and trash remain, within Open question 9);
- change its own copy freely;
- fill other members' mailboxes up to the Relay's caps (ADR-0016 §5);
- withhold changes it holds;
- sign two histories under one number, which is detected (§5.1).

**It can't, while the others run honest clients:**
- make them accept an operation its role doesn't allow;
- forge another member's change;
- change membership or roles;
- read what is sealed after every member has applied its removal.

**A compromised or malicious steward can:**
- add a device it controls, and so read the space from then on;
- remove members, change roles, and hand the role to a device it controls;
- wrap a bad key to some members in `Rotate`, cutting them off;
- refuse or delay requests and directives, **including removals**, so a removed member keeps receiving from devices that never learn of it;
- sign a **false checkpoint**, forging the state every new device starts from (§4.3);
- name the wrong copy in an equivocation (§5.1);
- fork the chain, which every device that sees both branches detects and stops on.

Everything it signs is in the chain every member holds, so none of this is secret, and the activity list shows each entry. It is the trust a person gives their own Node, extended to the owner whose device is the steward. Whether organisation spaces should need an admin's countersignature on membership entries is open (Open question 4).

### 9. What the Relay can still see

Nothing new in kind beyond ADR-0016 §3, but a space links several people:
- **Mailbox ids** of every member device in the space.
- **The grantee's space identity on each delivery** (ADR-0016 Amendment C6). It can link one device's deliveries within the space, and so infer **which devices share a space and roughly how many**. Per-space identities (§4.1) keep it from linking a device across spaces by key.
- **Network addresses** at each request, held in memory as a daily salted hash (ADR-0016 §6). **The same address fetching several mailboxes, or the same timing, can still link a device across spaces and to its owner's personal mailboxes.** Separate connections reduce this; they don't remove it.
- **Fan-out:** one change delivered to N mailboxes within moments, which suggests the space's size.
- **Sizes** (padded), **timing** (when people work), and **invitations**: an invitation mailbox is created from the inviter's address and answered from the invitee's, so the Relay can link the two at that moment.

**It doesn't see:** names, emails, roles, the space's name, content, the chain, keys or sign-in identities.

**Almend-hosted or organisation-hosted Relay:** with an organisation-hosted Relay, the organisation's operator sees this metadata, not Almend. With the Almend-hosted Relay, Almend's operator sees it, as a processor (ADR-0016 §9). Whether an organisation can require its Relay for its spaces while members' own devices use another is open (Open question 2). The sharing screen says in plain words what the Relay operator can see.

### 10. Organisations, admins and sign-in

#### 10.1 The organisation chain
- **The first admin's device creates it:** a hash-chained list in the shape of the space chain, signed by an **organisation steward** device. Its `Create` hash is the **root**. Every organisation space pins the root in its `Create`, and every member device pins it when it joins.
- **Entries:**
  - admins, each with their own admin public key;
  - members, with member id, name, sign-in identity (`iss`, `sub`) and their space identities by space;
  - the sign-in policy: OIDC issuer (a tenant-specific issuer, never a multi-tenant one such as a "common" endpoint) and client id, or SAML entity id and signing certificate;
  - the organisation's Relay, if it has one;
  - and **admin revocations**.
- **A current admin** adds or revokes admins and changes the policy, by request to the organisation steward. An admin key is revoked by an entry, and a revoked key's later directives are refused.
- **The chain travels sealed** through members' mailboxes, like a space change. The Relay never holds it in the clear.

#### 10.2 Directives
A directive uses the signed message shape of §3, signed with the admin's own key, and names the organisation chain head it was made under (`org_head`). It can:
- add a person to the organisation, so owners can invite them;
- add a person to a space with a role, or change their role;
- remove a person from the organisation;
- revoke a device across spaces.

**A steward accepts a directive only if all of these hold:**
- its organisation chain descends from the root the space pins;
- the signer is an admin at `org_head`, and **not revoked in the latest organisation chain the steward holds** (the steward fetches it before acting, and holds the directive if it can't);
- `signed_at` and `expires_at` are valid;
- (`signer`, `nonce`) is new;
- `replaces` matches its last directive of that kind for that person;
- no chain entry already names the directive's hash.

**Removal from the organisation** reaches every member device too. Each one checks the directive the same way and stops delivering to that person's devices at once, without waiting for its steward (§6).

**The admin panel**, in the app, shows members, invitations, spaces (names reported to admins by stewards, sealed to the admin keys) and the audit history. There is no admin website and no server holding the directory.

#### 10.3 Sign-in: the identity provider says who; keys stay on devices
**OIDC.**
- The app signs in as a native public client, with authorisation code, PKCE and a loopback redirect (RFC 8252). It does so **only at the issuer the organisation's policy names**. The joiner sees that issuer's domain and confirms it before the browser opens.
- The OIDC `nonce` is a hash of a fixed label, the joining device's space identity and the invitation or request id.
- **The ID token is the sign-in proof.** The inviting device and the steward check:
  - its signature against the issuer's published keys;
  - `iss` equal to the pinned, tenant-specific issuer;
  - `aud` equal to the client id;
  - the `nonce` against the device key and invitation;
  - `iat` within the invitation's lifetime;
  - and identity by **(`iss`, `sub`)**, never by email alone. An email used to show who was invited must come with `email_verified` true.
- **The nonce binds the token to one device key,** and the reply must be signed by that key, so a stolen token can't be used by another device.
- No Almend server is involved.

**SAML.** SAML has no native-app profile like RFC 8252, so it needs a **sign-in bridge** registered with the identity provider. The bridge receives the signed assertion and passes it to the app.
- The app sets the `AuthnRequest` ID to the same label-key-invitation hash, and requires `InResponseTo` to equal it.
- The app checks the assertion's signature against the certificate in the organisation chain, and its audience, validity window and subject.
- **Where the bridge runs is open** (Open question 10). On organisation infrastructure, Almend sees nothing. Hosted by Almend, Almend's operator would see each assertion's identity claims in the clear.
- XML signature checking is a known source of vulnerabilities, so the library gets its own security review.

**SCIM, an option, not decided.** In SCIM the identity provider calls a service's API to create and remove users and queries it for their state. That needs an always-on HTTPS endpoint that holds the directory, which a Relay can't be. The options are in the Options table; the choice is Open question 10. In every option, provisioning becomes signed directives (§10.2), and deprovisioning becomes a removal that every steward carries out (§6).

**Without company sign-in,** spaces use check phrases (§4.2). An organisation can require sign-in for its spaces.

#### 10.4 Audit
The audit history is what every member already holds: the signed space chain and the signed changes. Admins also see the organisation chain. Nothing is stored centrally.

#### 10.5 Retention
Retention (for example "purge comments after a year") is a space setting that honest clients apply. It can't reach removed members' copies or backups, and the setting says so.

### 11. Phases
1. **One shared project between people, no organisation:**
   - steward, space chain, space key and per-space identities;
   - invitations with the check phrase;
   - the four roles, enforced as in §8, with heads, checkpoints and comments;
   - projects, files, artifacts (after dn-sync §6.4) and definitions;
   - keep-both conflicts;
   - removal with re-key, stated honestly (§6);
   - Almend-hosted or organisation-hosted Relay.
2. **Organisations:** organisation chain, directives, admin panel, OIDC sign-in.
3. **SAML and SCIM,** once Open question 10 is answered.
4. **Shared Roles,** after the Role loader and the Roles evaluation.
5. **Later:** per-member keys (§12), a CRDT for long text, and a multi-reader mailbox.

### 12. Future work
- **Per-member keys and precise revocation:** partial access, limited viewers, and removal without re-keying everything. Group key agreement (for example MLS, RFC 9420) is an option for this work.
- **Shared Roles** (ADR-0033). A shared Role only narrows. It never grants more than each member's own approvals (ADR-0033 §3.4).
- **A shared task board and findings log** (ADR-0033 §9).
- **Access rules in the ontology.** With full copies they could only be advisory, so they wait for per-member keys.

### 13. Connectors
Slack first, then Microsoft Teams, through **official APIs only**. A connector posts results, notices or approval requests into a team channel, and reads context a member chooses to share. It runs on the member's device with that member's approvals (ADR-0013 §9, ADR-0018). Content sent to Slack or Teams leaves the space's encryption, and the setup screen says so. The connectors get their own design.

## Options considered

| Question | Options | Chosen |
|---|---|---|
| Where team data lives | Blind Relay, full copies, clients enforce · a central team server storing operations, encryption optional · peer-to-peer with no Relay | **Blind Relay.** A server would hold team data, which the owner ruled out. Peer-to-peer can't deliver while members are offline |
| Who orders membership | One movable steward · any owner signs, chain merges · the admin signs every chain | **One steward.** Merging concurrent removals risks readmitting someone. Admin signing would need every space key and an organisation for every space |
| Device identity in spaces | One identity across spaces · a space identity per device per space | **Per space**, so the Relay can't link spaces by key (§9) |
| Keys | One space key per epoch · per-member or per-item keys · MLS | **One per epoch** for now; the others are future work |
| First copy | Any owner vouches · per-field proofs · a steward-signed digest | **Steward digest.** Owner vouching lets any owner forge, and per-field proofs can't be built from today's compaction |
| Long text | Keep both · CRDT (Automerge, Yrs) | **Keep both** for now |
| SCIM | A receiver on a machine the organisation controls · a receiver hosted by Almend, which holds the directory in the clear · no SCIM, admins remove people by hand | **Not decided** (Open question 10) |

## Trade-offs
- **Privacy over central features.** No server holds team data, so removal is weak with full copies (§6), permissions rest on honest clients (§8), and there is no server-side search or agents on shared data.
- **Trust in the steward and admins** is made visible, not prevented (§8, §10).
- **More Relay metadata** than for one person's devices (§9), and fan-out that grows with members times devices.
- **SAML and SCIM need an endpoint that sees identity data,** at the organisation or at Almend.

## Consequences
- **`dn-sync`** gains space groups: the space chain with its new entries, per-space identities, a `head` on each change, checkpoints with a canonical state digest, the verdict rules of §8 (including refused changes counted as applied), keep-both for file content, and first copies through the Relay. The device group is unchanged.
- **ADR-0016** is used for invitations, mailboxes and grants. Cross-Relay delivery depends on Amendment C (Proposed). The request mailbox is an ordinary restricted mailbox.
- **ADR-0014 §2** gains a note: devices hold a separate identity per space.
- **`dn-data`** syncs definitions with versions and member ids. **`dn-artifacts`** needs the dn-sync §6.4 migration.
- **The app** gains sharing, invitations, roles, members and activity, conflict views, the Relay notice, honest removal screens, and later the admin panel and sign-in, all through the Design System first.
- **ADR-0007's** expectation of stable ids and clocks for synced tables is met by `dn-sync`.
- **Dependencies:** none chosen. CRDT, OIDC/JWT and SAML libraries need the owner's approval.
- **Documents:** `docs/security/shared-spaces.md` (from Appendix A), and the privacy policy's Relay section, for the owner's approval.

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
2. `head` on changes; the verdict rules and undo (§5.1, §8), with tests for every row of §7 and for convergence when chains arrive in different orders.
3. Checkpoints with a canonical state digest; first copy through the Relay (§4.3).
4. Invitations with check phrase and welcome (§4.2).
5. Removal: re-key, mailbox rotation, honest screens, "Delete all" leaving spaces (§6).
6. Keep-both for files; definitions, versions and comments as collections (§2, §5).
7. Untrusted-content handling for other members' content (§2).
8. Screens, through the Design System first.
9. `docs/security/shared-spaces.md` from Appendix A.
10. Organisation chain, directives, admin panel (phase 2).
11. OIDC sign-in (phase 2), after the owner approves a library.
12. SAML and SCIM (phase 3), after Open question 10.
13. Per-member keys (future work).
14. Shared Roles, after the Roles evaluation.

## Appendix A: threat summary

| Threat | Protection | What remains |
|---|---|---|
| The Relay reads content | Space key; author and content sealed | — |
| The Relay links people | Per-space identities; ids name no one | Grantee keys within a space, fan-out, addresses, timing, invitations (§9) |
| The Relay drops or delays envelopes | Gaps in `seq` noticed; resend | Delay |
| Invitation link intercepted | Sign-in bound to the device key, or the check phrase | An owner who skips the check without sign-in |
| A member edits beyond its role | Each honest client judges each change (§8) | Its own copy |
| A member leaks the space | — | Full copies by design |
| A removed member reads new changes | Rotate, mailbox rotation, heads, removal directives | Changes from devices that haven't applied the removal (§6), and everything held before |
| A removed member keeps sending | Cutoff `seq`; grants die with old mailboxes | Mailbox filling until rotation |
| An editor destroys content | Only owners purge; trash, versions | Overwrites beyond kept versions |
| The steward is compromised | Every entry signed and visible; forks stop sync | Every case in §8, including false checkpoints: whoever vouches can forge |
| An admin key is stolen | Revocation entries; directives checked against the latest organisation chain | Until revoked: adding itself or others, removals |
| A directive is replayed | Nonce, expiry, `replaces`, request hash in the chain | — |
| A forged ID token or SAML assertion | Signature, pinned tenant issuer, audience, (`iss`, `sub`), nonce or `InResponseTo` bound to the key | A compromised identity provider |
| A phishing issuer in an invitation link | Sign-in only at the issuer the pinned organisation chain names | A first-time joiner who confirms the wrong domain |
| Content from another member carries injected instructions | Taint under ADR-0033 §3.5; artifact sandbox | Changes to the person's own files at standing approval (ADR-0033 §3.5) |
| A member's device is stolen | Revoke the device; re-key | The copy it held |
