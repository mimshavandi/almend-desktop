# ADR-0025: The Node is a role: every desktop can be the Node, and the role can move

**Status:** Proposed, for the owner's review. Nothing here is built. All wording in the screens below is draft wording for the owner's approval. · **Date:** 2026-12-11 · **Deciders:** project owner, lead · **Amends:** [ADR-0014](0014-demios-node.md) (§1, §2, §4a, §6a, §9, §9a) · **Extends:** [ADR-0016](0016-demios-relay.md), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md) · **Issue:** #800 (Relay region)

## Context

ADR-0014 treats the Node as something a person installs separately: the `dn` binary run as a service on a server, a Mac mini or a VPS. That is right for a headless machine, and a bad first step for most people. They have one desktop and a phone. They would have to find the `dn` install, pick a service manager and pair their own computer with itself.

The owner decided the following:

1. The Node is a **role** that a computer holds, not a separate product. The `dn` engine already ships in every desktop app. The standalone `dn` install stays for headless servers, and it holds the same role.
2. The role can **move** to another paired desktop.
3. A laptop can hold it, with an honest warning.
4. The app never installs a background service unless the user asks for it.

ADR-0014 has no way to move the role. Its Node key is the root of the device group: it signs the membership chain, it is the identity that add-on consents and every signed message name (`node`), and it is pinned by every device. Replacing it needs a design of its own, and a wrong design gives an attacker the group. This ADR is that design.

**Assumptions** (the owner is asked to confirm; each is marked where it matters):
- A "desktop" is a Mac, Windows PC or Linux computer running the Almend app. A phone is never a candidate for the role (ADR-0019).
- "The first install becomes the Node" means the role exists from the first start in a group of one. The part of the role that listens on a network, owns Relay mailboxes or runs jobs stays **off until the first device is paired or the first background job is turned on** ([A1](#questions-for-the-owner)).
- The Node's identity (its key pair) is created for the role and is **not** the desktop's own device key. A computer that holds the role therefore has two identities: its device identity, and the Node identity it is acting under.

## Decision

### 1. One role, held by one computer

- **Every desktop install includes the Node runtime** (`dn`, built into the app, same crates as ADR-0014 §1). The app starts it as a part of itself, not as a service.
- **The first desktop in a group holds the role.** Settings › Node reads "This computer is your Node".
- **The standalone `dn node run`** (Docker, systemd, launchd, Windows service; ADR-0014 §9) holds the same role. A group's Node can be a headless server or a desktop. Both speak the same protocol. Nothing below depends on which.
- **There is exactly one Node per group at any time.** The chain says which (§3). A second Node that thinks it holds the role is a split brain (§6) and is stopped, not tolerated.
- **Default: the Node runs only while the app is open.** The app installs no daemon behind the user's back (ADR-0014 §9, ADR-0013). See §5 for the switch that changes this.
- **Existing standalone Nodes** keep working as they are. Their owner can later move the role to a desktop (§4) or leave it where it is.

### 2. Laptops

- A laptop can hold the role, but only works while it is awake and the app is open. Settings › Node says so on a laptop, and says what stops working when the lid closes (approvals wait, jobs don't run, a phone can't reach it).
- The app marks each device with a **form**: `laptop`, `desktop` or `server`, from the operating system's power information (a battery means laptop). The form is **self-reported, not trusted**. It changes wording only; it never grants or removes a permission.
- **When a desktop PC or Mac mini is paired and the current Node is a laptop,** the app on every paired desktop suggests once: "Make this your Node?". That opens Move the Node (§4) with that computer chosen. Declining is remembered per device, and the suggestion doesn't return unless the form of the Node or the candidate changes.

### 3. The role in the membership chain

ADR-0014 §2 and `dn-sync`'s membership chain (design note §8) have the Node sign each entry and chain them by hash. This ADR adds a **term**, and two entries:

- **`term`** is a whole number carried by every chain entry and by `Create` (value 0). It names which Node held the role. It only goes up. Devices pin the Node key of the highest valid term.
- **`Handover`** (§4.1): signed by the old Node's key, naming the new Node's keys, `term + 1`, and the hash of the last entry (`based_on`). It is accepted only when the new Node's key also signed the same body (`accepted_by_new`), so the old Node can't hand the role to a key that didn't agree.
- **`Takeover`** (§4.2): signed by the new Node's key, naming the claiming desktop's device id and its `claim` (the signed message, below). It is accepted by a device only after its waiting rules (§4.2) are met.
- **After either entry, the chain is signed by the new Node's key.** Entries the old Node signed after `based_on` are **void** on a device that has accepted the move.
- **Fork rule (replaces "two entries naming the same previous entry stop the device").** Two entries naming one previous entry still mean a misused key. The exception is the pair "an old-Node entry and a `Takeover` naming it as `based_on`'s successor": the device keeps the `Takeover` once it is effective, and discards the old-Node entry. Two `Takeover`s naming the same `based_on` cancel each other (§6).
- **A device's answer to a higher term it can't verify** is to stop and show "This Node changed in a way this device can't check. Pair again or ask the owner of the group." It never falls back to the lower term.

The Node's id (`node` in every signed message, ADR-0014 §6a) is derived from the Node keys, so it changes with the role. That is the reason all consents bound to the old Node stop counting (§4.5). Nothing needs to be invented for it.

### 4. Move the Node

Settings › Node on **any paired desktop** has **Move the Node**. A phone doesn't show it and the Node refuses a move message signed by a phone (the signer kind is checked like every other kind, ADR-0014 §6a). The target must be a paired desktop, or the standalone `dn` of a headless server added as a device.

#### 4.1 Handover: the old Node is reachable

1. **Choose.** On desktop D the user picks the target T and chooses **Move the Node**. D signs `dn-node-move v1` (§7) and sends it to the old Node (through the paired channel or the call mailbox, ADR-0016 Amendment B).
2. **Confirm in two places.**
   - **On T,** the app shows the same short check phrase as pairing (ADR-0014 §2.3: a hash of the old Node's and T's public keys) and asks "Become the Node?". T creates the new Node keys when the user confirms. Nothing happens on T without this step.
   - **On the old Node,** if it is a desktop app, it asks "Move the Node to ‹T›?" with the same phrase. If it is headless (no one to ask), the move waits **10 minutes** as *pending*, and every other device shows a notice with **Stop this move**. Any member can stop it (§7). If D and T are the same computer ("Make this your Node"), the old Node's confirmation or the wait is **always** required, so a single compromised desktop can't take the role without anyone noticing.
3. **Drain.** The old Node stops starting jobs. Each approval it holds is **answered, passed on or cancelled**:
   - answered by a person while the screen shows "Waiting for ‹n› approvals before moving";
   - **passed on** sealed to T's Node key, if it doesn't depend on something only the old Node has (below);
   - **cancelled** and shown as such to the user, if it depends on a connector sign-in that isn't moved.
   Draining ends when none are left, or when the user chooses **Move now**, which cancels the rest.
4. **Move what only the Node holds.** Data is already on every device (ADR-0014 §1). What only the Node has is **connector sign-ins** and **job state**. The screen lists the connector sign-ins by name. The user can leave any out. Those left in are sealed to T's Node key (HPKE, as the group key is wrapped) and sent over the paired channel; they are never sent through the Relay in a form the Relay could read, and never to anything but T's Node key. Whatever isn't moved shows on T as "Sign in again".
5. **Hand over.** The old Node signs `Handover` (§3), with `accepted_by_new` from T. It rotates nothing: it stays a member, as an ordinary desktop (or, if it is a headless server, as a device the user may remove). It **retires its Node identity**: it stops serving as Node, deletes its Node private key after T has acknowledged the chain entry, and never serves again under that identity.
6. **Everyone follows.** The entry travels like any chain entry (direct or the sync record, ADR-0016 Amendment C2.3). Each device checks it (§3), pins T's Node key and starts using T. A device that was offline follows when it next fetches; until then it can only reach the old Node, which now refuses it with `replaced`.
7. **The Relay.** T keeps the group's Relay (§8) and creates its own mailboxes. Devices learn them through the call-mailbox descriptor (ADR-0016 Amendment C). The old Node's call mailbox is closed 15 minutes after the handover, like a rotation.

If any step fails before 5, nothing has changed: the old Node is still the Node, and the screen says where it stopped. After 5 the move is done; a device that missed it catches up as in 6.

#### 4.2 Takeover: the old Node is gone

For a lost, stolen, broken or wiped Node, another desktop **claims** the role. The screen says first what is lost (§4.4).

1. **Claim.** On desktop C the user chooses **Take over as Node**, reads the warning and types the device's name to confirm. C creates the new Node keys and signs `dn-node-takeover v1` (§7). It names `based_on`, the last chain entry C holds.
2. **Pending.** Every other device shows "‹C› wants to become your Node" with **Stop this**, and its approval rules:
   - **A second desktop approves** (signs `dn-node-takeover-approve v1`) → the takeover is effective at once. This is the normal case with two or more desktops.
   - **No second desktop** (a group of one desktop and a phone, or a Node that was its only desktop): the takeover is effective after **72 hours**, counted from `signed_at`. Phones show it, and can stop it, but can't approve it.
   - **The old Node answers** (it's alive after all): it signs a stop (§7) and the takeover ends. A takeover never overrides a reachable Node; that is the rule that separates "gone" from "slow".
   - **Any member's stop** cancels it, including a stop from C itself.
3. **Effective.** C writes `Takeover` (§3). The old Node is **removed from the group** as a member whose last accepted change is `based_on` (the existing `Remove` rule), and the **group key is rotated**: the old Node may be in someone else's hands, so it must not read what is synced from now on. Its call-mailbox grants are deleted and the new Node's mailboxes are created (ADR-0016 Amendment C3, C5).
4. **Everyone follows**, as in 4.1 step 6.

#### 4.3 Which computer can claim

Any paired **desktop** can. A phone can't. A desktop that was removed can't (it isn't a member). A claim is checked against the member list inside the same transaction that applies it, as every signed message is (ADR-0014 §6a).

#### 4.4 What a takeover loses, and what the screen says

The takeover screen lists, before the user can confirm, in plain words:
- **Connector sign-ins held only on the old Node** are lost. The user signs in again on the new Node. If the old Node was stolen, the user should also revoke those sign-ins at each service.
- **Approvals still waiting on the old Node** are lost. The screen says how many were waiting at the last time this device heard from it.
- **Jobs** stop and start again from their schedule on the new Node, once each add-on is allowed again (§4.5).
- **Chats, memory and settings are not lost**: every device holds a full copy (ADR-0014 §1), and the new Node starts from the claiming desktop's copy. What the old Node alone had written since the last time it synced is lost, and the screen says "up to ‹time›" using the last sync it knows.

#### 4.5 Add-on grants and consents

Every consent is signed for one Node id (ADR-0014 §6a, `node`). The new Node has a new id, so **a consent signed for the old Node is refused (`wrong_node`) and never carried over**, in a handover and in a takeover alike. No special code is needed for that rule; it is a property of the envelope. What this ADR adds is the user's side:
- After a move, each add-on on the new Node shows **Needs your OK again**, with what was allowed before ("Allowed from ‹Work laptop› on 2 Dec").
- One confirmation per add-on, from any paired desktop, through the existing consent flow. It shows the manifest as it stands now.
- Until then the add-on's jobs stay off. "Pause all background jobs" keeps its state across the move (it is stored as part of the move; ADR-0014 §6a).
- **Budget** and other Node settings are synced settings and don't need a new OK.

#### 4.6 What keeps the old Node from acting as the Node

| Situation | What stops it |
|---|---|
| **Handover, old Node online** | It retires its Node key after the new Node acknowledges (4.1.5). It refuses every request from then on with `replaced` and tells the user "This computer is no longer your Node" |
| **Takeover, old Node lost or stolen** | It is removed as a member, the group key is rotated, its call-mailbox grants are deleted and its mailboxes are rotated (the same steps as removing any device, ADR-0014 §2). Devices only pin the new Node key, so they never connect to it. It can't read anything synced after the rotation |
| **The old Node comes back online later** | On its next contact it receives the chain, sees a higher term and its own removal, and stops serving: it shows "Your Node moved to ‹C›. This computer is no longer part of the group" and offers **Delete all** (ADR-0014 §8). Entries it signed after `based_on` are void on every device that accepted the takeover |
| **An attacker holds the old Node's key** | It can sign entries at the old term. No device accepts a lower term than the one it has pinned, and no device that accepted the takeover accepts an old-term entry after `based_on`. The attacker can't read data synced after the rotation. What it already holds (the data and sign-ins on that machine) it keeps, and that is the reason the screen says to revoke those sign-ins at each service |
| **A device that missed the move** | It can still talk to the old Node until it syncs. When it reaches any member, or fetches the sync record (ADR-0016 Amendment C2.3), it learns the chain and refuses the old Node. The window is the 7 days a sync record lives. A device offline longer asks to pair again |

A thief with the old Node's key and a **device that never syncs again** is the one residual case: that device keeps trusting the old Node. It is the same residual case as a removed device that is offline (ADR-0014 §2). The takeover screen says so and offers **Delete all** on any device that is in reach.

### 5. "Keep running when Almend is closed"

Settings › Node has a switch, **off by default**.
- Turning it on shows a confirmation that says what is installed (the Node service for this computer, started at login or at boot), under which account it runs, and that it keeps running when the app is closed. The user confirms, then the operating system asks for permission: the **Mac asks for the administrator password** (a system service), Windows asks through UAC, Linux through polkit. Without a confirmed prompt nothing is installed.
- The service is the same one `dn node install` creates (ADR-0014 §9): a dedicated unprivileged user, one data folder, the same hardening per platform. The app never writes it silently. Turning the switch off removes it, with its own confirmation, and keeps the data.
- **The switch is per computer,** not per group. It is shown only on the computer that holds the role, and a computer that doesn't hold it shows nothing.
- **If the role moves,** the old computer's service is stopped and removed in the same handover (4.1.5) after its own confirmation, never silently. In a takeover it can't be: the old computer asks when it comes back (4.6).
- "The app installs no daemon behind the user's back" stays true: the app installs one only after an explicit switch and the OS's own prompt.

### 6. Threat model

| Threat | Defence |
|---|---|
| **A rogue paired desktop claims the role.** It is a member, so it can sign a move | A takeover never overrides a reachable Node, and a handover needs the old Node's own `Handover` signature, so a rogue desktop alone can't write either. Against a lost Node it still can claim, so: a **second desktop's approval** or a **72-hour wait**, with a notice and **Stop this** on every device; and the claim is void if the claimant is removed first. A handover to the same computer that asked also needs the old Node's confirmation or a 10-minute stoppable wait (4.1.2). Residual: a group with one desktop whose only desktop is compromised loses the role after 72 hours if the user doesn't open any device. The notice is on the phone |
| **A replayed move message.** An attacker records a signed move and sends it later | Every move message is a signed envelope: Node id, signer, `signed_at` within the 10-minute window, a nonce recorded in `sync_signed_nonces` (shared by every kind), and `replaces` (ADR-0014 §6a). A move is bound to `based_on`, `term` and the target's keys, so replaying it after the chain moved on is refused (`superseded` or `stale_term`). A replay of a **completed** move names a Node id that no longer holds the role (`wrong_node`). `Takeover` additionally carries `based_on`: it is void if the chain has entries after it from the live Node |
| **A split brain: two Nodes** (the old one reappears, or two desktops claim at once) | The chain has one term at a time. Devices pin the highest valid term and never go back. A Node that sees a higher term stops serving. Two takeovers naming the same `based_on` **cancel each other**: devices show "Two computers claimed the Node role at once. Choose one." and both claimants must re-issue after one stops. The old Node's later entries are void (4.6) |
| **A stolen old Node, still holding keys and sign-ins** | Takeover removes it as a member and rotates the group key (4.2.3). Devices never connect to it. What it already had on disk is not recoverable by us; the screen says to revoke connector sign-ins |
| **A man in the middle during handover** | The check phrase on T and the old Node (4.1.2) covers both Node keys. Connector sign-ins are sealed to T's Node key, which T creates only after its confirm |
| **Downgrade:** an attacker offers a lower term or a chain that skips the move | Devices never accept a lower term. A chain that skips a term is refused as unverifiable (§3) |
| **A malicious Relay** drops or reorders the move message | It sees only sealed messages. A dropped message leaves the old state. A reordered one is refused by `replaces`, the window and `based_on`. The Relay is already outside the trust boundary (ADR-0016) |
| **A move used for denial of service:** spam of claims | Claims are signed by members only, each needs a nonce within the caps (ADR-0014 §6a, 128 live per signer), and a rogue member can already be removed. A pending claim that is stopped costs one notice |
| **A claimant that lies about its form** (says `server` to avoid warnings) | The form changes wording only (§2) |
| **Rollback of the Node's own state** after a restore from an old copy | The restored Node's chain has a lower term than its peers hold; it stops serving and tells the user (as the call-mailbox epoch rule does for mailboxes, ADR-0016 Amendment C1) |

### 7. Protocol messages

All use the signed envelope of ADR-0014 §6a: `<label> v1`, a newline and `canonical_json` with `node`, `signer`, `signed_at`, `nonce`, `replaces` and the kind's fields, Ed25519, 10-minute window, one `BEGIN IMMEDIATE` apply, nonces in `sync_signed_nonces`. Every one is **desktop-signed** and capped at **2 KiB**. **Protocol minor 5** (minor 3 is reserved for `CallMailbox`, minor 4 is pause-all).

| Label | To | Own fields | `replaces` | Effect |
|---|---|---|---|---|
| `dn-node-move v1` | the old Node | `target` (device id), `target_node` (the new Node's public keys, set by T when T confirms), `based_on` (hash), `term` (current) | `null` | Starts a handover. The old Node checks the target is a current desktop member and `based_on` is its own head; then drains (4.1) |
| `dn-node-move-stop v1` | the Node and every device | `move` (the nonce being stopped) | the move's nonce | Cancels a pending move before `Handover`. Any member may sign it |
| `dn-node-takeover v1` | every device (through the sync record and direct) | `based_on`, `term`, `new_node` (public keys), `claimant` (device id) | `null` | A claim (4.2). Not applied until its approval or its 72 hours |
| `dn-node-takeover-approve v1` | every device | `takeover` (nonce) | the claim's nonce | A second desktop's approval. The signer must differ from the claimant |
| `dn-node-takeover-stop v1` | every device | `takeover` (nonce) | the claim's nonce | Cancels it. Any member, or the live old Node |

New answers on the paired channel: `NodeMoveApplied {term, new_node, at}`, `NodeMoveRefused {code}`, and `NodeMovePending {until}`. Codes: `not_a_member`, `not_a_desktop`, `wrong_node`, `stale_term`, `superseded`, `clock`, `stale`, `replayed`, `too_many`, `unavailable` and `replaced` (what the old Node answers to anything after a move). The Node's add-on list and `Settings › Node` view gain `role` (`this`, `other`), `term`, and `pending_move` (who, when, until).

The chain gains `Handover { term, new_node, based_on, accepted_by_new }` and `Takeover { term, new_node, claimant, claim, based_on }`, both described in §3. `dn-sync`'s design note and the membership code change with them. That is a contract change in `dn-sync`'s chain format, so it carries a chain version bump. Devices on the old version refuse a chain with these events and ask the user to update.

### 8. The Relay region (issue #800)

- A **new group** picks its Relay region from the first pairing: the region of the Node's computer when the first device is paired, offered to the user and changeable there.
- **A move keeps the group's Relay.** Mailboxes, grants and descriptors all live there, and a move that also changed the Relay would force every device to re-learn mailboxes in two places. The new Node creates new mailboxes **on the same Relay**.
- **Changing the Relay** is a separate setting (ADR-0016 §7), and it is not part of a move. If the user also wants a different region, they do it after the move.
- Settings › Node shows which Relay the group uses and where it is.

### 9. Licensing: the owner's choice

ADR-0014 §9a says the desktop app on one computer is free, and the Node, sync between devices, the phone app, licensed add-ons and the hosted Relay need a licence. With the Node built into every desktop, that sentence is no longer clear: a single-computer user now has a Node role from the first start.

This ADR **does not decide it.** It builds the role so that either option below works with no change to the protocol, and marks the decision as **the owner's**.

| | **(a) Node features need a licence, even on one computer** | **(b) A single-computer Node is free; more than one device needs a licence** | **(c) Something else** |
|---|---|---|---|
| What the licence gates | Background jobs, add-ons that run on the Node, the Relay | The second paired device (any phone, desktop or server), and the same features | Owner to say |
| Free user gets | The app with chat, models, tools on that one computer | The app, plus the Node role on that computer: jobs and add-ons while the app is open or the service runs | |
| Where the check lives | The Node features check the signed offline licence (ADR-0013 §6), as §9a describes | The pairing step checks the licence when a **second** device is added; sync, the phone app and the hosted Relay need it too | |
| Clear to the user | "Turn on background jobs" explains the licence before the switch | "Pair a device" explains the licence before the first pairing | |
| Risk | The role shows in every install but most of it is off without a licence, which may read as locked | Self-hosted single-computer users get the Node's value for free; the source is public, so the check can be removed for non-competing use either way (ADR-0017) | |
| Trial | The 14-day trial (30 days once a Node is set up) applies from the first switch | The same trial applies from the first pairing | |

Whichever option wins, ADR-0013 stays as it is: data is never locked behind a licence, and a licence that expires leaves everything readable and exportable. ADR-0014 §9a is rewritten when the owner chooses.

### 10. Screens (draft wording for the owner's approval)

**Every string below is draft wording for the owner's approval.** Buttons are verb plus noun, sentence case, no full stops on labels.

#### Screen 1: Settings › Node

```
Settings › Node

┌──────────────────────────────────────────────────────────────┐
│ This computer is your Node                                   │
│ Work laptop · Almend 1.4 · Relay: Frankfurt                  │
│                                                              │
│ ● Running while Almend is open                               │
│   Background jobs: on · Waiting approvals: 2                 │
│                                                              │
│ [ Move the Node ]                                            │
└──────────────────────────────────────────────────────────────┘

┌──────────────────────────────────────────────────────────────┐
│ Keep running when Almend is closed                  [ off ]  │
│ Installs a background service on this computer so your       │
│ Node keeps working with the app closed. You confirm first,   │
│ and your Mac asks for the administrator password.            │
└──────────────────────────────────────────────────────────────┘

Devices                                           [ Pair a device ]
  Work laptop     This computer · Node
  Phone           iPhone · last seen 2 min ago        [ Remove device ]
  Home desktop    Desktop · last seen yesterday       [ Remove device ]
```

The same screen, in the other three cases:

```
(A) Another computer is the Node
┌──────────────────────────────────────────────────────────────┐
│ ‹Home desktop› is your Node                                  │
│ Last seen 3 min ago · Relay: Frankfurt                       │
│ [ Move the Node here ]        [ Move the Node ]              │
└──────────────────────────────────────────────────────────────┘
(no "Keep running" switch here: it belongs to the Node's computer)

(B) This computer is a laptop that holds the role
┌──────────────────────────────────────────────────────────────┐
│ This computer is your Node                                   │
│ ⚠ A laptop only works while it's awake. When the lid is      │
│   closed, jobs stop, approvals wait and your phone can't     │
│   reach it. A desktop that stays on is a better Node.        │
│ [ Move the Node ]                                            │
└──────────────────────────────────────────────────────────────┘

(C) A desktop is paired and the Node is a laptop (shown once)
┌──────────────────────────────────────────────────────────────┐
│ Make this your Node?                                         │
│ This computer stays on, so your jobs and approvals keep      │
│ working. Your laptop becomes a normal device.                │
│ [ Make this your Node ]        [ Not now ]                   │
└──────────────────────────────────────────────────────────────┘

(D) A move is waiting
┌──────────────────────────────────────────────────────────────┐
│ ‹Work laptop› wants to become your Node                      │
│ It takes effect in 71 hours, or when another desktop         │
│ approves it. Not you?                                        │
│ [ Approve move ]   [ Stop this move ]                        │
└──────────────────────────────────────────────────────────────┘
```

#### Screen 2: Move the Node

```
Settings › Node › Move the Node

Choose the computer that will be your Node
  ( ) Home desktop        Desktop · last seen yesterday
  ( ) Office PC           Desktop · online
  ( ) Phone               ✕ A phone can't be your Node
  [ Continue ]

─── Handover (your current Node is online) ───────────────────
Moving to ‹Home desktop›
  1. On ‹Home desktop›, check that this phrase matches, and
     choose Become the Node:     "maple – river – tin"
  2. Waiting for 2 approvals to finish…   [ Move now ]
  3. Connector sign-ins to move (you can leave any out)
       [x] Calendar     [x] Email     [ ] Files
     Anything left out shows "Sign in again" on the new Node.
  4. Add-ons need your OK again on the new Node.
  [ Move the Node ]        [ Cancel ]

─── Takeover (your current Node is gone) ─────────────────────
Take over as Node on ‹Home desktop›
  Use this only if ‹Work laptop› is lost, stolen or broken.
  If you take over:
   • Sign-ins that only ‹Work laptop› held are lost. Sign in
     again here. If it was stolen, also revoke them at each service.
   • 2 approvals that were waiting there are lost.
   • Work from ‹Work laptop› after 11 Dec 14:02 is lost.
   • ‹Work laptop› is removed from your devices.
   • Add-ons need your OK again.
  Another desktop must approve this, or it takes effect in 72 hours.
  Type the name of this computer to confirm:  [ Home desktop ]
  [ Take over as Node ]        [ Cancel ]

─── After the move: add-ons need your OK again ───────────────
  Search add-on     Allowed from ‹Work laptop› on 2 Dec
                    Needs your OK again          [ Allow add-on ]
  Daily summary     Needs your OK again          [ Allow add-on ]

─── Errors ────────────────────────────────────────────────────
  "‹Home desktop› isn't online. Open Almend on it and try again."
  "This move was stopped from ‹Phone›."
  "Two computers asked to become your Node at once. Choose one."
  "Your Node is online. Use Move the Node instead of taking over."
```

## Questions for the owner

- **A1.** "The first install becomes the Node": confirm the role exists from the first start but its network part (listening, Relay mailboxes, jobs) stays off until the first pairing or the first background job.
- **A2.** Takeover waits: the second-desktop approval and the 72 hours. Longer, shorter, or required in every case?
- **A3.** Handover moves connector sign-ins (listed, sealed to the new Node, any can be left out). Or never move them and always ask the user to sign in again?
- **A4.** Licensing: (a), (b) or (c) (§9). This is the owner's decision, and ADR-0014 §9a stays as it is until then.
- **A5.** The old Node's confirmation: a desktop old Node always asks. A headless old Node waits 10 minutes with a notice. Keep, or make a headless Node always need a second device?

## Options considered

| Option | Why not |
|---|---|
| **Keep the Node a separate install** | The main user has one desktop. A server install first is the wrong first step, and it contradicts the owner's direction |
| **Let the Node key be the desktop's own device key** | Moving the role then means changing a device's identity, and a lost laptop would carry the group's root key. A separate Node identity keeps the role movable and the device key stable |
| **Move by copying the Node's private key to the new computer** | The old Node would still have a working copy; there is no way to say which one is real, and a stolen Node couldn't be cut off |
| **Takeover with no wait and no second approval** | A single compromised desktop could take the role at once, with no one noticing |
| **Phones as candidates** | A phone can't stay awake, hold a model or run jobs, and loses the Node's privacy rationale (ADR-0019) |
| **A shared recovery code that can reclaim the role** | A new secret to store and lose, and a second route for an attacker. The paired desktops are the recovery path, as for add-on consent |
| **Carry consents over silently** | A consent is for one Node's identity and manifest (ADR-0014 §6a). The new Node is a different machine; re-confirming once costs little and keeps the rule that consent is a person's choice |

## Trade-offs

- **A takeover is slow on purpose** when only one desktop exists (72 hours), because speed is what an attacker wants.
- **A move re-asks for every add-on once.** That is a cost for people with many add-ons, and it keeps consent honest.
- **Two identities on one computer** (device and Node) make the model slightly harder to explain, and make the role movable.
- **The chain format changes.** Old devices must update before they can follow a move.

## Consequences

- **`dn-sync`** gains `term`, `Handover`, `Takeover`, the five message kinds and their checks, a chain-version bump, and an update to the design note's §8.
- **`dn` / the app** gain the role in `Settings › Node`, Move the Node, the background-service switch and the "Make this your Node?" suggestion. The `dn` runtime is built into the app, started as part of it.
- **ADR-0014** is amended where it describes a separate install, device removal, the licence and the install paths (pointers added in its sections).
- **`dn-core`** is unchanged. If the form or role types need to be shared with the UI, that is a separate `dn-core` change with its own ADR reference.
- **Dependencies:** none.
- **Not decided here:** licensing (§9), and anything about a Node hosted by Demios.

## Action items (to be filed as issues after the owner's review)

1. `dn-sync`: `term`, `Handover`, `Takeover`, chain version, design note §8.
2. Message kinds in §7, with the shared envelope, caps and tests for replay, window, nonce, membership and fork.
3. Takeover rules: second-desktop approval, the 72-hour wait, stop, and the old Node's refusal (`replaced`).
4. Handover: drain, passing on approvals and sealing connector sign-ins to the new Node.
5. Re-confirmation of add-on consents on the new Node.
6. Settings › Node and Move the Node screens, with the owner-approved wording.
7. The background-service switch and the OS prompts per platform.
8. The "Make this your Node?" suggestion and the device `form`.
9. Relay region follows the Node and the first pairing (#800).
10. The licensing change to ADR-0014 §9a once the owner decides.
