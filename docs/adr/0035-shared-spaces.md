# ADR-0035: Shared spaces: team sharing over the Relay, end-to-end encrypted, with a full copy on every member's device

**Status:** Proposed · **Date:** 2026-12-19 · **Deciders:** project owner, lead · **Extends:** [ADR-0014](0014-demios-node.md) (§2, §3), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0016](0016-demios-relay.md) (§4.4 says shared spaces get their own ADR; this is it), [ADR-0025](0025-node-is-a-role.md), the `dn-sync` design note ([docs/design/dn-sync.md](../design/dn-sync.md)) · **Relates to:** [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0009](0009-security-baseline.md), [ADR-0033](0033-roles.md), the data definitions design ([docs/design/data-definitions.md](../design/data-definitions.md))

This ADR decides the design. It doesn't implement it. Screens go to the Design System for the owner's review before any code. Where something is undecided, it is listed under Open questions rather than decided here.

## Context

Today Almend keeps one person's data on that person's devices. `dn-sync` keeps a person's desktop, phone and Node in step through a **device group**: one Node orders membership, one group key seals every change, and the Relay carries sealed envelopes between devices that aren't online together (dn-sync §8, §10.2; ADR-0016 §4.3).

People who work together need to share some of their work:
- a project, with its files, so everyone works from the same material;
- its artifacts, the finished work and its versions;
- its definitions (the shared dictionary of terms, metrics and joins, and the ontology built on them), so "revenue" means one thing for everyone.

They also need control: who is in, who may change what, a way to remove someone, and for organisations, sign-in with the company's identity provider.

**The direction, decided by the owner on 2026-12-19:**
1. Team sharing runs over the **blind Relay** (ADR-0016). There is **no central server that stores team data**. An earlier internal direction, a central team server with a database that stored every space's operations and could optionally read them, is replaced by this ADR.
2. Shared spaces are **always end-to-end encrypted**. There is no unencrypted mode.
3. In the first release, **every member, viewers included, holds a full local copy** of the space. Per-member keys and precise revocation come later (§12).
4. **Permissions per space:** owner, editor, commenter (reads and comments) and viewer. An **organisation admin** manages membership.
5. Organisation sign-in supports **OIDC, SAML and SCIM**.
6. The Relay for a team is an **Almend-hosted or organisation-hosted Relay**.
7. **First shared:** projects, artifacts and definitions. **Shared Roles come later,** after the Role loader and the Roles evaluation (ADR-0033 §10).
8. **Connectors:** Slack first, then Microsoft Teams, through their official APIs only. Mostly out of scope here (§13).
9. **No libraries are chosen.** CRDT and OIDC/SAML libraries appear here as options only. Every new dependency needs the owner's approval.

**What the device group doesn't cover.** A device group belongs to one person and has one Node. A shared space has several people, each with several devices, any of whom may be offline for days. They need their own membership, their own key, an order for membership changes, and permissions that hold even though the Relay can't read anything. This ADR designs those, reusing `dn-sync`'s formats wherever they fit.

**Be honest about the limits from the start.**
- **A member's device holds the space decrypted.** Anyone who can read a space can copy it. Permissions limit what a member can change in everyone else's copy. They don't limit what a member can read, once it's shared, and removal can't take back what a member already has (§6).
- **The Relay can't read content, but it isn't blind to metadata** (§9).
- **Permissions are enforced by every member's client,** not by a server (§8). A member with a modified client can do anything to their own copy. What it can't do is make honest clients accept a change its role doesn't allow.

## Decision

### 1. Terms

| Term | Meaning |
|---|---|
| **Shared space** | One project that its owner opted into sharing, with its files, artifacts, definitions and comments. A space has a random 16-byte id (a `dn-sync` `GroupId`). Opting in is per project; nothing else is shared. |
| **Member** | A person in the space, with a role (§7). A member has one or more **member devices**. |
| **Member device** | One install (desktop, Node, later a phone) that holds the space. Each has its own identity keys, as in ADR-0014 §2. |
| **Space chain** | The space's membership, as a hash-chained list of signed entries, in the shape of dn-sync §8.2. |
| **Steward** | The one member device that signs the space chain and so orders membership changes. It belongs to an owner. It is to a space what the Node is to a device group (dn-sync §8.1). |
| **Space key** | The symmetric key, per epoch, that seals the space's envelopes. It is separate from every member's personal group key. |
| **Organisation** | A group of people under one admin, who can require company sign-in and manage membership across its spaces (§10). A space may belong to an organisation or to nobody. |
| **Organisation admin** | A person whose devices hold the organisation's admin key and sign directives (§10.2). |

A person's own device group and their shared spaces never mix. A change to a shared space is sealed with that space's key and carries that space's id. A change to the person's own data is sealed with their personal group key. A device that is in five spaces is in six groups: its own and the five spaces.

### 2. What a space holds

**In the first release:**

| Collection | Kind (dn-sync §3.3) | Notes |
|---|---|---|
| `project` | fields | The space's own project record: name and instructions (text), settings (scalars) |
| `project_file` | fields + blob | The file's content is a blob by SHA-256 (dn-sync §10.3). Concurrent replacements keep both (§5.2) |
| `artifact`, `artifact_version` | fields, append | Needs the version-id migration of dn-sync §6.4 before artifacts sync at all |
| `definition` | fields + versions | A term, metric or join, as in the data definitions design. Each edit is a new version (§5.3) |
| `comment` | append | New. A comment names its target (collection, id, and for an artifact, the version) and holds text. Comments are never edited; a comment's author or an owner can remove it (§7) |
| `space_setting` | fields | Space-wide settings an owner sets, for example the space's name, whether comments are on, and retention (§10.4) |

**Not shared:** chats (a chat that uses a space stays the person's own), add-on memory, approvals, secrets, models, the knowledge index (each device rebuilds it from the shared files), and anything dn-sync §3.2 lists as never synced. **Shared Roles** come later (§12).

### 3. The space chain and the steward

The space chain reuses dn-sync §8.2's hash-chained, signed list, with these entries:

| Entry | Holds |
|---|---|
| `Create` | The space id, the steward's public keys, the owner who created it, the organisation id and its admin public key if the space belongs to one, epoch 0 |
| `AddMember` | The person's display name, a member id (16 random bytes), their role, and, for an organisation space, the identity they signed in with (§10.3) |
| `AddDevice` | A member device's Ed25519 and X25519 keys, its kind, its sync mailbox descriptor (ADR-0016 Amendment C1's form), which member it belongs to, and the space key of the current epoch wrapped to it |
| `SetRole` | A member's new role, and for each of their devices the **last change accepted under the old role** (its `seq`) |
| `RemoveDevice`, `RemoveMember` | The device or member, who asked, and for each device the last change accepted from it |
| `Rotate` | The new epoch, and the new space key wrapped to each remaining device |
| `Handover`, `Takeover` | The steward role moves to another owner's device, in the shape of ADR-0025 §3 |

**Why one steward.** A chain with a single signer can't fork without a misused key, so membership has one order and every member converges on it. That is how the device group works today, and the code exists (`dn_sync::membership`, `dn_sync::group`). A space without a single orderer would need a way to merge concurrent removals and key rotations, and getting that wrong lets a removed member back in.

**Who the steward is.**
- At creation, the steward is the creating owner's **Node** if they have one (ADR-0025: often their own desktop), otherwise the desktop they created the space on.
- The steward role is **not** a Node in the ADR-0014 sense. It runs no jobs for the space and holds nothing others don't. It only signs chain entries, wraps keys and checks requests.
- **The steward moves** by `Handover` to another owner's device, which that device's member accepts, as in ADR-0025 §4.1.
- **If the steward is lost,** membership can't change until a `Takeover`. Who may take over a space whose steward is gone is open (Open question 3).

**What waits for the steward and what doesn't.** Content sync between members never waits for the steward: members exchange envelopes directly or through each other's mailboxes. Adding, removing, re-keying and changing roles wait until the steward is online. The space's page says so: "Membership changes wait for ‹device› to come online."

**Requests to the steward.** An owner's device asks for an add, a removal or a role change with a signed request, sent as a call to the steward's call mailbox (ADR-0016 Amendment B's wrapper, with a new inner message kind for spaces) or over a direct channel. An organisation admin's directive (§10.2) arrives the same way. The steward checks the signer's role in the chain, or the admin's key in the organisation record, writes the entry and delivers it.

### 4. Keys, invitations and joining

#### 4.1 The space key
- **Created by the steward** at `Create`: 32 random bytes, epoch 0. It is kept in each member device's secret store (dn-secrets), under the space's id and epoch, never in SQLite and never in logs, as dn-sync §8.3 does for the group key.
- **Wrapped to each member device** with HPKE base mode (RFC 9180: X25519, HKDF-SHA256, AES-256-GCM), the suite ADR-0016 §1 uses, in the `AddDevice` and `Rotate` entries.
- **Rotated** on every removal (§6), and when an owner asks ("Re-key this space").
- **Envelopes** are sealed exactly as dn-sync §7.2 seals them: signed by the author device's Ed25519 key, sealed with the space key of the epoch, with the space id and epoch as associated data. A space envelope can't be opened as a personal one, or as another space's, because the id is bound in.

#### 4.2 Invitations
Invitations use ADR-0016 §4.4's **open, one-message invitation mailbox**.

1. **An owner invites** by name, and for an organisation space, by the identity the person signs in with (an email address or the identity provider's subject). They pick the role.
2. The owner's device makes a **fresh key pair for this invitation** and an invitation mailbox on the space's Relay. The **invitation link** carries:
   - the Relay's address and the mailbox id;
   - the invitation's one-time X25519 public key;
   - the steward's identity public key, so the joiner can check the welcome (step 6);
   - the expiry (default 7 days, the mailbox's TTL);
   - for an organisation space, the organisation's id and which sign-in it requires.

   The link carries **no space name, no member names and no content.** The owner sends it by whatever channel they like.
3. **The invitee's app** opens the link and, for an organisation space, signs in with the company's identity provider (§10.3). It makes or reuses its device keys and a sync mailbox for the space.
4. **The reply,** signed by the joining device's Ed25519 key and sealed with HPKE to the invitation key, carries: the device's two public keys, the person's name, the device's sync mailbox descriptor with a grant for the steward and for the inviting device, and for an organisation space the sign-in proof (§10.3). It is padded to 4 KiB, as relay pairing pads (dn-sync §10.4).
5. **The inviting device fetches the reply** and checks the signature and, if present, the sign-in proof. Then it checks **who** replied:
   - **With company sign-in:** the signed-in identity must equal the one the owner invited. A mismatch is refused, and the owner sees who tried.
   - **Without company sign-in:** both devices show a **check phrase** (a hash of the invitation key and the joiner's keys, in the form of ADR-0014 §2's phrase), and the owner confirms it with the invitee, by call or in person. **If the owner skips that check, whoever got the link first could join.** The screen says so in those words, and skipping it is a separate, deliberate action.
6. The inviting device asks the steward to add the member (§3). The steward writes `AddMember` and `AddDevice` (with the space key wrapped to the new device) and delivers a **welcome** to the new device's mailbox: the space chain, and the sync mailbox descriptor and a grant for every current member device. The joiner believes the welcome only if the chain's `Create` names the steward key from the link, or a `Handover` chain leads from it.
7. **The invitation mailbox** accepts one message and closes, as ADR-0016 §4.4 says.

**A member's other devices** join without a new invitation. An existing device of the member asks the steward to add the new device, with a request signed by the existing device and carrying the new device's keys, which the two devices exchange inside the member's own device group (they're already paired). The steward adds it under the same member and role.

#### 4.3 The first copy
dn-sync §9.4 sends snapshots only over the paired channel, because a snapshot is large and is the whole data set. Between people there often is no direct channel. So for a space:
- A new member device gets its first copy **directly** from any member device it can reach, sealed with the space key under the snapshot label (dn-sync §9.4), signed by the sending device.
- **If none is reachable,** a member device that is online sends the snapshot **through the new device's mailbox**, chunked to 1 MiB, within the restricted mailbox's caps (ADR-0016 §5: 256 MiB). Blobs follow under dn-sync §10.3's 64 MiB limit per blob. A space larger than the mailbox can hold in one go is sent in rounds as the new device fetches, and a blob over the limit waits for a direct connection ("Waiting to sync directly").
- **Who may send it:** any current member device, but a snapshot from a non-owner is accepted only for the records it can prove: each record carries the signed change that last wrote each field. (dn-sync §9.4 lets the Node's signature vouch for the whole snapshot. In a space an owner's device may vouch the same way, as the steward does; any other member must prove each record.) How large that makes a snapshot is open (Open question 5).

### 5. Ordering and merging

#### 5.1 What carries over from dn-sync unchanged
- **Change numbers and vectors** (dn-sync §4.1): each member device numbers its own changes in the space, and every change carries its vector. A change is applied only after everything it depends on.
- **The hybrid logical clock** (dn-sync §4.2) and its 10-minute limit for clocks that are wrong (dn-sync §4.3).
- **Scan, then apply** (dn-sync §3.6), per space.
- **Duplicates and replays** (dn-sync §9.3): a change is identified by (author, seq); two different changes under one number are equivocation, and the device is flagged. **In a space the steward, not a Node, decides which copy stands.**
- **Compaction** (dn-sync §9.2) once every current member device has applied an envelope. A device unseen for 90 days stops holding the log back.
- **Routes** (dn-sync §10): direct when two member devices reach each other, otherwise through each other's sync mailboxes on the Relay, padded to the same buckets.

**Fan-out.** A change goes to the mailbox of every member device its author isn't connected to. A space of 10 people with two devices each means up to 19 deliveries per change. That is fine for the first release's sizes. A larger space would want a mailbox that several devices read, which the Relay doesn't offer today (Open question 6).

#### 5.2 Conflicts
dn-sync §6's rules apply, with these additions for content that several **people** edit:

| What | Rule |
|---|---|
| Scalar fields | Last write wins (dn-sync §6.1) |
| Text fields (project name, instructions, space settings that are text) | **Keep both** (dn-sync §6.2): the higher clock shows, the other is kept, and the field shows "Changed by ‹member› and ‹member› at the same time. Keep this, keep the other, or edit." |
| Project file content | **Keep both.** In a device group a file's content hash is a scalar. In a space, two concurrent replacements of one file keep both: the later is the file, the other is kept as "‹file› (‹member›'s version)" next to it, and the project shows both |
| Artifact versions | **Keep both** as a fork (dn-sync §6.4): "Edited by two people", both versions kept, a person picks which one carries on |
| Definitions | Every edit is a new version (§5.3). Two concurrent edits of one definition are a fork, kept both, as for artifacts |
| Comments | Append; shown in (clock, id) order |
| Purge | A tombstone wins (dn-sync §5), but in a space only an owner may purge (§7) |

**Sync never merges text in the first release.** "Keep both" is right for short fields and for whole files and versions, where concurrent edits are rare and both versions matter. It becomes tiresome for **long text that several people edit at once**, such as an artifact's source or a long project instruction, where character-level merging is what people expect. That is where a CRDT would be needed. Candidates, as options only: **Automerge** and **Yrs** (the Rust port of Yjs). A CRDT document would travel as the content of an append or blob record inside the same sealed, signed envelopes, so it changes the merge, not the security model. Whether and when is open (Open question 7), and the library needs the owner's approval.

#### 5.3 Shared definitions
The data definitions design already keeps earlier versions of each definition, so team history needs no new format. For a shared space the owner's rule is:
- **No approval gate.** An editor's change takes effect at once.
- **Every change is a new version,** with who made it and when (`set_by` becomes the member id).
- **Every member is told** of each change, in the space's activity list.
- **Before changing an existing definition,** the editor is warned that it is shared, who set it, and what uses it (the metrics and chats that refer to it), so the team can align.

The rules on who may *write* a definition still apply inside each device: the assistant can only suggest, and only the person saves (data definitions design, "Who can change a definition"). Sharing adds a second check, the role (§7).

### 6. Removing a member, and what they keep

**In the first release, removal re-keys the space going forward. It does not take back what the removed member already has.**

When an owner removes a member, or an organisation admin's directive removes them (§10.2):
1. **At once, on the device that asked:** it stops delivering to the removed member's devices and holds their new changes, without refusing them yet (dn-sync §8.2's rule for the device that asked).
2. **The steward writes `RemoveMember`,** naming each of the member's devices and the last change it accepts from each, then **`Rotate`** with a new space key wrapped to the remaining devices only.
3. **Every remaining member device rotates its sync mailbox** and issues new grants to the remaining devices, as dn-sync §10.2 and ADR-0016 Amendment C5 do. The removed devices' grants die with the old mailboxes.
4. Remaining devices seal new changes with the new epoch from the moment they apply `Rotate`. Changes from the removed devices after their last accepted `seq` are refused through every route.

**What the removed member keeps,** said plainly in the confirmation and in this ADR:
- **Everything their devices already hold:** the full space as it stood when they last synced, with its history, files, artifacts, definitions and comments, and every space key up to the epoch before the rotation.
- **They can still open any old envelope** they captured before the rotation.
- **They can't read changes sealed after the rotation,** can't fetch from the new mailboxes, and their later changes are refused by every honest member.
- **Their local copy isn't wiped.** An unchanged Almend client that receives the removal offers to delete the space from that device. That is a courtesy of an honest client, not a guarantee: a modified client, an offline device or a backup keeps everything.

**A window to know about.** A member who hasn't yet applied `Rotate` may seal a change under the old epoch. The removed member could read it only if it reached them, and their mailbox grants are already gone. The same window exists in dn-sync §8.3.

**A role change** (for example editor to viewer) is a `SetRole` entry and doesn't re-key: the member keeps reading, so a new key would protect nothing. It fixes the last change judged under the old role (§8).

**Precise revocation is future work** (§12): per-member keys and per-item keys, so a member can be given only part of a space, and so that removing someone from one project folder doesn't re-key everything. Not in the first release.

### 7. Roles and what each may do

| Action | Owner | Editor | Commenter | Viewer |
|---|---|---|---|---|
| Read everything in the space | yes | yes | yes | yes |
| Write its own sync vector (needed for compaction) | yes | yes | yes | yes |
| Add comments; remove its own | yes | yes | yes | – |
| Add and edit files, artifacts and definitions; move them to trash | yes | yes | – | – |
| Remove anyone's comment | yes | – | – | – |
| Purge (delete for good) | yes | – | – | – |
| Change space settings | yes | – | – | – |
| Ask the steward to add, remove or change a member's role | yes | – | – | – |
| Be or become the steward | yes | – | – | – |

- **Why only owners purge.** A tombstone wins everywhere and can't be undone (dn-sync §5). Editors move things to trash, which is a scalar that any editor can restore. That keeps a careless or hostile editor from destroying the space for everyone.
- **Inviting** is an owner's action. Whether editors may invite is open (Open question 8).
- **An organisation admin** isn't a role inside a space. An admin manages membership through directives (§10.2) and reads a space only if also a member of it.
- **A space has at least one owner.** The last owner can't leave or be demoted until another owner exists.

### 8. Enforcing permissions when the Relay is blind

**Every member device enforces the roles itself, on every change it receives.** The Relay can't, because it can't read anything, and there is no server.

**How a change is judged.**
1. It is opened and its signature checked against the author device's key, as the space chain stood at the change's epoch (dn-sync §7.2).
2. **The author's role for that change** is the role the chain gives the author's member for the change's `seq`: `AddDevice` starts it, and each `SetRole` or removal fixes the last `seq` judged under the old role. Nothing about the role is trusted from the change itself.
3. **Each operation is checked against the role** (§7): its collection, its kind (put, append, purge), and for comments, whose comment it removes. A change with **any** operation the role doesn't allow is refused whole, and the device list counts refusals per member.
4. Only then does it enter the inbox and merge (§5).

**A change judged under a role that changes later.** If a device applied a member's change and a later `SetRole` or removal fixes that member's last accepted `seq` below it, the change is undone, from the steward's snapshot, as dn-sync §9.3 undoes an equivocating copy. The member is shown "‹member›'s changes after ‹time› were not accepted, because their role changed."

**What a malicious member can do:**
- **Read and copy** everything in the space, and keep it after removal (§6).
- **Leak it** anywhere, including content they could only read.
- **Do anything its role allows, badly:** an editor can overwrite files, rewrite definitions and replace artifacts. Every change is signed and kept in the history, artifacts and definitions keep earlier versions, and trash is restorable. How long previous file versions are kept is open (Open question 9).
- **Change its own copy** freely with a modified client. Those changes stay with them.
- **Fill other members' mailboxes** up to the Relay's caps (ADR-0016 §5), which delays sync until the owners fetch. Removal ends it.
- **Withhold** changes it has from others. It can't stop others from exchanging them directly or through their own mailboxes.
- **Sign two histories** under one number. That is detected and flagged (§5.1).

**What it can't do, as long as the other members run honest clients:**
- Make them accept a change its role doesn't allow.
- Forge another member's change, since it holds no other device's key.
- Change roles or membership, since only the steward signs the chain.
- Read what is sealed after its removal.

**What a malicious or compromised steward can do,** since it signs the chain: add a device of its choosing (which then receives the space key), remove members, change roles, and take the space over. Every entry it signs is in the chain every member holds, so it can't do so in secret, and members see each change in the space's activity list. A fork in the chain stops sync, as in dn-sync §8.2. This is the same trust a person gives their own Node today, extended to the owner whose device is the steward. For an organisation space, whether membership entries also need the admin's countersignature is open (Open question 4).

### 9. What the Relay can still see

Nothing new in kind beyond ADR-0016 §3 and Amendment C6, but more of it, because a space links several people:

| It sees | Why | What limits it |
|---|---|---|
| **Mailbox ids** of every member device in the space | They are the addresses | Ids name no person; each device has a separate mailbox per space |
| **The grantee's identity key on each delivery** | It checks the grant (ADR-0016 Amendment C1) | It can link one device's deliveries across all the mailboxes of a space, and so **infer which devices are in a space together, and roughly how many**. It doesn't learn names |
| **Fan-out:** one change delivered to N mailboxes within moments | Store-and-forward | Nothing; this is inherent. It suggests the size of the space |
| **Sizes** | It stores them | Padded to buckets (dn-sync §10.2) |
| **Timing** | It's a mailbox | Nothing; it shows when people work |
| **Network addresses** at the moment of a request | TCP and TLS | Held in memory for rate limits, as a daily salted hash (ADR-0016 §6) |
| **Invitation mailboxes** being created, used once and closed | §4.2 | They hold one sealed reply each |

**It doesn't see:** names, emails, roles, the space's name, its content, the chain, keys or the sign-in identity. Those are sealed or never sent to it.

**Almend-hosted or organisation-hosted Relay.** With an organisation-hosted Relay, the metadata above is seen by the organisation's operator, not by Almend. With the Almend-hosted Relay, Almend's operator sees it, as a processor (ADR-0016 §9). Members of one space can be on different Relays: each member device's mailbox descriptor names its own Relay, and senders deliver there (ADR-0016 Amendment C1). Whether an organisation can require every member device to use its Relay for its spaces, while the person's own devices use another, needs ADR-0016 §7's "one Relay at a time" to change (Open question 2).

The space's sharing screen says, in plain words, what the Relay operator can see.

### 10. Organisations, admin and sign-in

#### 10.1 The organisation record
An organisation is set up by its first admin in the app. The admin's device makes an **organisation admin key** (Ed25519), kept in the secret store of each admin's devices, and an **organisation record**: a hash-chained list signed by the admin key, in the same shape as the space chain. It lists:
- the admins' public keys;
- the members, by member id, name, the identity they signed in with (§10.3), and their device identity keys;
- the sign-in policy: whether company sign-in is required, and which identity provider (issuer and client id for OIDC; entity id and signing certificate for SAML);
- the organisation's Relay, if it has one.

The record travels to member devices sealed, through their mailboxes, like any space change. **The Relay never holds it in the clear.** Which device keeps and orders it, if the admin has several, is open (Open question 4).

#### 10.2 What an admin does
An admin manages membership with **signed directives**, sent to stewards (§3):
- **Add a person to the organisation,** with their sign-in identity, so owners can invite them.
- **Add a person to a space** with a role, or change their role. The steward checks the directive against the organisation record named in the space's `Create`, then writes the entry. The admin doesn't need to be a member of the space or hold its key: the steward wraps the key.
- **Remove a person from the organisation.** Every steward of every space they are in removes them and re-keys (§6). Every member device that receives the directive stops delivering to that person's devices at once, without waiting for its steward.
- **Revoke a device** (lost laptop) across all spaces.

**The admin panel** shows members, invitations, spaces by name (the admin's device learns names from the stewards' reports, sealed to the admin key), and the audit log (§10.4). It lives in the app. There is no admin website and no server that stores the directory.

#### 10.3 Company sign-in: OIDC, SAML and SCIM, with the Relay blind
**The principle:** the identity provider says who a person is. The person's device keys stay on the person's devices. Clients check the identity provider's signature themselves. The Relay is never part of sign-in.

**OIDC.** The member's app signs in as a **native public client** with authorisation code and PKCE, using a loopback redirect (RFC 8252). The app sets the OIDC `nonce` to a hash of a fixed label, the joining device's identity key and the invitation (or directive) id. The identity provider returns an **ID token** signed with its key. That token is the **sign-in proof** in the invitation reply (§4.2).
- The inviting device and the steward check: the token's signature against the identity provider's published keys (fetched from the issuer over HTTPS); issuer and audience as the organisation record says; the `nonce` against the joining device's key and the invitation; the subject or email against the invited identity; and that the token was issued within the invitation's lifetime.
- **Binding the token to the device key** means a token stolen in transit can't be used by another device: its `nonce` names one key, and the reply must be signed by that key.
- No Almend server is involved, and the Relay sees only a sealed reply.

**SAML.** SAML has no native-app profile like RFC 8252: the identity provider posts the assertion to a registered service-provider endpoint. So SAML needs a small **sign-in bridge** that the organisation registers with its identity provider. It receives the signed assertion and hands it to the app, which checks the assertion's signature and binds it to the device key, as for OIDC. **Where the bridge runs is open** (Open question 10). If it runs on organisation infrastructure (for example next to an organisation-hosted Relay, or on a Node the organisation controls), Almend sees nothing. If Almend hosted one, Almend's operator would see each assertion's identity claims in the clear. This ADR doesn't decide that.

**SCIM.** SCIM is the identity provider calling a service's API to create, update and remove users, and querying it for their current state. That needs an **always-on HTTPS endpoint that holds the directory and answers queries**, which a store-and-forward Relay can't be. So:
- A **SCIM receiver** runs on a machine the organisation controls: a Node held by an admin, reachable at a public address. It holds the directory (names, emails, groups) the identity provider sends it, which is what the identity provider already knows.
- It turns provisioning into **directives** signed with an admin key held on that Node: add to the organisation, remove from the organisation, revoke. Stewards and member devices act on them as on any directive (§10.2).
- **Deprovisioning is the important case:** the identity provider disables a person, the SCIM receiver signs a removal, every steward re-keys. Until a steward is online, its spaces still treat the person as a member, apart from devices that already stopped delivering to them (§10.2).
- An Almend-hosted SCIM receiver would hold the directory in the clear. Whether to offer one is open (Open question 10).

**Without company sign-in,** a space works with invitations and check phrases (§4.2). An organisation can require sign-in for its spaces; then every invitation reply must carry a valid proof.

**Libraries.** OIDC, JWT, SAML and XML-signature libraries are options only. None is chosen here, and each needs the owner's approval. XML signature verification is a known source of vulnerabilities, so the SAML library choice gets its own security review.

#### 10.4 Audit and retention
- **The audit log is the history every member already holds:** the signed space chain (who was added, removed, re-keyed, by whom, when) and the signed changes (who changed what). The admin panel shows the organisation record and the stewards' reports. Nothing is stored centrally.
- **Retention** (for example "purge comments after a year") is a space setting that honest clients apply. It can't reach copies on removed members' devices or in backups. The setting says so.

### 11. Phases

1. **One shared project between people, no organisation.**
   - Opt a project in; steward on the owner's Node or desktop; space chain, space key, invitations through the invitation mailbox with the check phrase.
   - Owner, editor, commenter and viewer, enforced by clients (§8); comments.
   - Projects, files, artifacts (after the dn-sync §6.4 migration) and definitions with versions and change notices.
   - Keep-both conflicts; first copy direct or through the Relay (§4.3).
   - Removal with re-key and mailbox rotation; "what they keep" stated (§6).
   - Almend-hosted or organisation-hosted Relay, as each member's app is set.
2. **Organisations.** Organisation record and admin key, directives, admin panel, OIDC sign-in bound to device keys, organisation-wide removal and device revocation.
3. **SAML and SCIM,** once Open question 10 is answered.
4. **Shared Roles,** after the Role loader and the Roles evaluation (ADR-0033 §10).
5. **Later:** per-member keys and precise revocation (§12); character-level merging for long text if keep-both proves tiresome (§5.2); a multi-reader space mailbox for large spaces.

Slack and Microsoft Teams connectors (§13) proceed separately.

### 12. Future work, not in the first release
- **Per-member keys and precise revocation:** a key per member or per part of a space, so a member can be given only part of it, viewers can be limited, and removing someone doesn't re-key everything.
- **Shared Roles** (ADR-0033). A shared Role still never grants more than each member's own approvals (ADR-0033 §3.4, §3.5): a Role from a space narrows; it never pre-approves.
- **A shared task board and findings log** (ADR-0033 §9), after the Roles evaluation.
- **Access rules in the ontology** (which member may see which measure). Not designed, and with full copies they could only be advisory, so they wait for per-member keys.

### 13. Connectors (mostly out of scope)
Slack first, then Microsoft Teams, through **official APIs only** (Slack's API, Microsoft Graph). A connector posts a result, notice or approval request into a channel the team already uses, and reads context a member chooses to share. It runs on the member's own device with that member's approvals, like any tool (ADR-0013 §9, ADR-0018). Content sent to Slack or Teams leaves the space's end-to-end encryption, and the connector's setup says so. The connectors get their own design.

### 14. Threat model

This extends dn-sync §11 and ADR-0016's threat model for spaces.

| Threat | What protects against it | What doesn't |
|---|---|---|
| The Relay operator reads space content | Sealed with the space key; author and content are inside the seal | — |
| The Relay operator learns who works together | Ids name no one | Grantee keys, fan-out and timing let it infer device groupings and space size (§9) |
| The Relay drops or delays envelopes | Members sync directly and through each other's mailboxes; gaps in `seq` are noticed | Sync is delayed until another route works |
| Someone intercepts an invitation link and replies first | Company sign-in bound to the device key, or the check phrase | An owner who skips the check phrase in a space without sign-in |
| A member edits beyond their role | Every honest client checks the role per change (§8) | Their own copy, which they control |
| A member leaks the space | — | Nothing technical; full copies are the first release's model |
| A removed member reads new changes | `Rotate`, mailbox rotation, refused changes (§6) | What they already had, and old envelopes they captured |
| A removed member keeps sending | Last accepted `seq`; mailbox grants die | Mailbox filling until rotation completes |
| An editor destroys content | Only owners purge; trash, versions and history (§7, §8) | Overwrites of project files beyond kept versions (Open question 9) |
| The steward's device is compromised | Every chain entry is signed and visible; a fork stops sync | It can add a device and so read the space (§8) |
| An organisation admin key is stolen | Directives are visible in the organisation record | It can add or remove people in the organisation's spaces |
| A forged ID token or SAML assertion | Signature checked against the identity provider's keys, issuer, audience, nonce bound to the device key | A compromised identity provider |
| A member's device is stolen | Admin revokes the device; re-key | The thief has the copy the device held |
| An organisation-hosted SCIM receiver is compromised | Its directives are signed and visible | It can remove or add people, as the admin key on it allows |

A full threat model for spaces is its own document, `docs/security/shared-spaces.md`, before phase 1 is built.

## Options considered

### Where team data lives

| Option | Server reads content? | Offline | Admin and search | Notes |
|---|---|---|---|---|
| **Blind Relay, full copies on members, clients enforce roles (chosen)** | No | Full | In the app only | Fits ADR-0016 and dn-sync; metadata visible (§9) |
| Central team server storing every operation, encryption optional | Optional | Full with a queue | Server-side search, agents and admin | The earlier internal direction; a server holding team data, which the owner ruled out |
| Peer-to-peer with no Relay | No | Only when peers meet | None | No delivery while members are offline |

### Who orders membership

| Option | Notes |
|---|---|
| **One steward per space, movable (chosen)** | A single signer can't fork without a misused key; reuses `dn_sync::membership` |
| Any owner signs, chain merges concurrent entries | Concurrent removal and re-key need a merge rule; a mistake lets a removed member back in |
| The organisation admin signs every space's chain | The admin would need every space key, or a space couldn't exist without an organisation |

### Keys

| Option | Notes |
|---|---|
| **One space key per epoch, wrapped per device (chosen for the first release)** | Simple; removal re-keys everything; viewers hold everything |
| Per-member or per-item keys | Precise revocation and partial access; much more key management. Future work (§12) |
| Group key agreement protocols (for example MLS, RFC 9420) | Efficient re-keying for large groups with forward secrecy; a new dependency and design. An option for the per-member work, not chosen |

### Merging long text

| Option | Notes |
|---|---|
| **Keep both, no automatic merge (chosen for the first release)** | Already in dn-sync; nothing lost; tiresome for long text edited at once |
| A CRDT (Automerge or Yrs), options only | Character-level merge; a new dependency; fits inside the same envelopes |

### SCIM

| Option | Notes |
|---|---|
| **A receiver on a machine the organisation controls (chosen as the direction; where exactly is open)** | The directory stays with the organisation; needs an always-on public address |
| A receiver on the Almend-hosted Relay infrastructure | Easier to set up; Almend would hold the directory in the clear (Open question 10) |
| No SCIM; admins remove people by hand | Simplest; slow deprovisioning, which is what SCIM exists to fix |

## Trade-offs
- **Full copies make removal weak.** A removed member keeps everything up to removal. This is the honest cost of local-first sharing without per-member keys, and it is stated wherever removal is.
- **Permissions depend on honest clients.** A modified client can't push forbidden changes to others, but it can do anything locally. A server-enforced model would need a server that reads or orders content, which the owner ruled out.
- **The steward is a single point for membership.** Content keeps syncing without it; membership waits. A lost steward needs a takeover rule (Open question 3).
- **No server-side search or agents on shared data.** Each member's device indexes and searches its own copy, with its own models.
- **Metadata stays visible to the Relay operator,** more of it than for one person's devices (§9). An organisation that wants none of it with Almend hosts its own Relay.
- **SAML and SCIM don't fit a blind design cleanly.** Both need an endpoint that sees identity data. They sit with the organisation, or Almend sees directory data; that choice is the owner's.
- **Fan-out grows with members times devices.** Fine for small teams; large spaces need a Relay change.

## Consequences
- **`dn-sync`** gains space groups: a space chain with the entries of §3, role checks per change (§8), keep-both for file content in spaces (§5.2), first copy through the Relay (§4.3), and undo when a role change fixes a last accepted `seq`. The device group is unchanged.
- **ADR-0016** is used as it stands for invitations (§4.4), mailboxes, grants and calls. The call wrapper (Amendment B) gains inner message kinds for steward requests and directives. Whether an organisation's Relay can be set per space is a possible amendment to §7 (Open question 2).
- **`dn-data`** syncs definitions with versions and member ids; **`dn-artifacts`** needs the version-id migration of dn-sync §6.4 before artifacts are shared.
- **The app** gains: sharing a project, the invitation flow with check phrase, roles, the space's members and activity, conflict and fork views, "what the Relay can see", the removal confirmation with "what they keep", and later the admin panel and company sign-in. Designed in the Design System first.
- **Dependencies:** none chosen. HPKE, Ed25519 and AES-GCM are already in use. CRDT, OIDC/JWT and SAML libraries need the owner's approval, with licences, when building starts.
- **Documentation:** `docs/security/shared-spaces.md`; the privacy policy's Relay section gains shared spaces, for the owner's approval.
- **ADR-0007**'s note that a team product syncs selected tables is met here: spaces sync chosen collections through `dn-sync`, with the stable ids and clocks ADR-0007 asked for.

## Open questions
1. **Steward placement and availability.** Is "the creating owner's Node, else their desktop" right? Should an organisation space be able to put its steward on a Node the organisation runs, so membership changes don't wait on one person's laptop?
2. **Relay per organisation.** Should an organisation be able to require its own Relay for its spaces while members' personal devices use another? That changes ADR-0016 §7's "one Relay at a time".
3. **Lost steward.** Who may take over a space whose steward device is gone: any owner after a wait (as ADR-0025 §4.2 does for the Node), a second owner's countersignature, or the organisation admin?
4. **Organisation admin and the chain.** Must membership entries in an organisation space carry the admin's countersignature, or is the admin's role only to send directives? Which device keeps and orders the organisation record when there are several admins?
5. **First copy size.** A snapshot from a non-owner carries each field's signed change (§4.3). Is that acceptable, or should only owners' devices send first copies, vouching like a Node?
6. **Fan-out.** At what size does per-device delivery need a Relay mailbox that several devices read, and is that a change the Relay should take?
7. **CRDT.** Is keep-both enough for long text in the first release? If not, which fields first, and which library, for the owner's approval?
8. **Invitations by editors.** Owners only, or editors too?
9. **File history.** How many earlier versions of a project file a space keeps, given that an editor can overwrite.
10. **SAML bridge and SCIM receiver.** Organisation-hosted only, or also Almend-hosted, given that an Almend-hosted one sees identity data in the clear?
11. **Guests.** May an organisation space include people outside the organisation record, and with which roles?
12. **Phones.** Does a phone join spaces as a member device in the first release, or later?
13. **Wipe on removal.** Should an honest client delete a space when it applies its own removal, or only offer to?

## Action items (to be filed as issues)
1. Space chain, steward and space key in `dn-sync` (entries of §3), with tests: a removed member's changes refused through every route; a forked chain stops sync; old-epoch envelopes in flight.
2. Role checks per change, and undo when a role change fixes a last accepted `seq` (§8), with tests for every row of §7.
3. Invitations through the invitation mailbox, with the check phrase and the welcome (§4.2).
4. First copy, direct and through the Relay (§4.3).
5. Keep-both for project file content in spaces; definitions and comments as synced collections (§2, §5).
6. Removal: re-key, mailbox rotation, and the "what they keep" confirmation (§6).
7. Screens for sharing, invitations, members, activity and conflicts, to the Design System first.
8. Threat model document for shared spaces (§14).
9. Organisation record, directives and admin panel (phase 2).
10. OIDC sign-in bound to the device key (phase 2), after the owner approves a library.
11. SAML bridge and SCIM receiver (phase 3), after Open question 10.
12. Per-member keys and precise revocation (future work, §12).
13. Shared Roles, after the Role loader and the Roles evaluation (§12).
