# ADR-0025: The Node is a role: every desktop can be the Node, and the role can move

**Status:** Accepted (owner, 2026-12-11). Nothing here is built yet; the screens and wording are approved as written. · **Date:** 2026-12-11 (accepted 2026-12-11) · **Deciders:** project owner, lead · **Amends:** [ADR-0014](0014-almend-node.md) (§1, §2, §4a, §6a, §9, §9a: the Node as a separately installed thing, removal and the Node's own key, remote access, the shared signed envelope, install paths, licence) · **Extends:** [ADR-0016](0016-almend-relay.md), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md) · **Issue:** #800 (Relay region)

> **Note (2026-12-20):** the page this ADR calls Settings › Node is now **Settings › Devices** (approved by the project owner on 2026-12-19). It has four cards: This computer, Your Node, Paired devices and Pair a new device. In §10 Screen 1 the device list no longer has rows for this computer and the Node, and **Unpair this device** is on the Node's card. The text below stays as it was decided.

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
- **The Node is a paid feature** (§9, decided by the owner). Without a paid licence (or a trial) the desktop app has no Node and works as it does today. "The first install becomes the Node" means that **when a paid licence or a trial is activated, the first desktop becomes the Node**. That is also when the recovery code is made and shown. The part of the role that listens on a network, owns Relay mailboxes or runs jobs stays **off until the first device is paired or the first background job is turned on** ([A1](#questions-for-the-owner)).
- The Node's identity (its key pair) is created for the role and is **not** the desktop's own device key. A computer that holds the role therefore has two identities: its device identity, and the Node identity it is acting under.

## Decision

### 1. One role, held by one computer

- **Every desktop install includes the Node runtime** (`dn`, built into the app, same crates as ADR-0014 §1). The app starts it as a part of itself, not as a service.
- **The first desktop in a group holds the role once a paid licence (or a trial) is activated.** Settings › Node reads "This computer is your Node". Before that it shows "Node is a paid feature" (§10).
- **The standalone `dn node run`** (Docker, systemd, launchd, Windows service; ADR-0014 §9) holds the same role. A group's Node can be a headless server or a desktop. Both speak the same protocol. Nothing below depends on which.
- **There is exactly one Node per group at any time.** The chain says which (§3). A second Node that thinks it holds the role is a split brain (§6) and is stopped, not tolerated.
- **Default: the Node runs only while the app is open.** The app installs no daemon behind the user's back (ADR-0014 §9, ADR-0013). See §5 for the switch that changes this.
- **Existing standalone Nodes** keep working as they are. Their owner can later move the role to a desktop (§4) or leave it where it is.

### 2. Laptops

- A laptop can hold the role, but only works while it is awake and the app is open. Settings › Node says so on a laptop, and says what stops working when the lid closes (approvals wait, jobs don't run, a phone can't reach it).
- The app marks each device with a **form**: `laptop`, `desktop` or `server`, from the operating system's power information (a battery means laptop). The form is **self-reported, not trusted**. It changes wording only; it never grants or removes a permission.
- **When a desktop PC or Mac mini is paired and the current Node is a laptop,** the app on every paired desktop suggests once: "Make this your Node?". That opens Move the Node (§4) with that computer chosen. Declining is remembered per device, and the suggestion doesn't return unless the form of the Node or the candidate changes.

### 3. The role in the membership chain

ADR-0014 §2 and `dn-sync`'s membership chain (design note §8) have the Node sign each entry and chain them by hash. This ADR adds a **term**, two entries (`Handover`, `Takeover`), a third small one (`SetRecovery`) and a field on `Create`:

- **`term`** is a whole number carried by every chain entry and by `Create` (value 0). It names which Node held the role. It only goes up. Devices pin the Node key of the highest valid term.
- **`recovery_key`** is a public key written in `Create` (§4.7): the public half of the recovery code's key. Replacing or revoking it is a signed chain entry, `SetRecovery { recovery_key, proof }` (§4.7), and **the first code, at `Create`, is exempt** from what follows.
  - **`SetRecovery` must carry a proof when the chain has a code, in addition to the Node key's signature:** either the current code's signature (`proof: code`, made with the code's key over a statement of group, term, the entry before it and the new key), or the record of a change that waited **72 hours** with a notice and **Cancel** on every device and was then confirmed by a member's device key (`proof: waited`, with `proposed_at`, `confirmed_by`, `confirmed_at` and the signature; the Node writes the entry only after the confirmation, and devices check the 72 hours between the two times). The confirming member can't be the holder, so the computer that holds the Node key can't confirm a change of the code. A proof for a chain with no code is refused.
  - **Devices ignore any `SetRecovery` signed after a recovery has started** (§4.7), so a thief with the stolen Node key can't revoke the code while a recovery is under way.
  - Where a `Takeover` of reason `recovery` consumes the code, the chain has no code afterwards and no separate entry is needed; the new Node then writes its own `SetRecovery` for the new code (§4.7), which needs no proof because there is no current code.
- **`holder`** is the device id of the computer that holds the role, written in `Create` and in every `Handover`, so the chain always says it and nobody has to be told. It is `null` for a standalone `dn` Node that has no desktop device key.
- **`Handover`** (§4.1): signed by the old Node's key. Fields: `term` (+1), `new_node` (the new Node's two public keys), `old_holder` and `holder` (the target's device id), `based_on` (hash of the last entry), `last_seq` (the last change from the old Node identity that is accepted), `accepted_by_new` (a statement signed by the new Node's key over group, `term`, `based_on`, `new_node`, `old_holder`, `holder` and `last_seq`), `target_statement` (a statement signed by the **target's device key** over group, `term`, `based_on`, `new_node`) and `history_keys` (the current and every earlier group key wrapped to the new Node, as `Add` does). Devices check both signatures, that the target is a current desktop member, and that `old_holder` is the chain's own `holder`. The entry **retires the old Node identity**: its changes after `last_seq` and its signatures stop counting, and **the next entry must be the new Node's `Rotate`**, which leaves it out (a device refuses anything else first). A Node identity serves one term only and can't come back. **The holder can't be removed** while it holds the role (a `Remove` of it is refused); the role moves first. If the old Node is headless and should stay in the group, it is first paired as a device with a new key; otherwise the handover removes it and rotates the group key.
- **`Takeover`** (§4.2): signed by the new Node's key. Fields: `term` (+1), `new_node`, `holder` (the claimant's device id), `old_holder` (**read from the chain, never chosen by the claimant**), `based_on`, `claim` (the signed claim), `approval` (the signed approval, or `null`), `overrides` (the hashes of every stop it knows of, each listed by the approval), `removes` (exactly two `Remove`s: the old Node identity and `old_holder`, when it isn't `null`), `rotate` (a `Rotate` wrapped to the remaining members and the new Node only), `history_keys`, and for the reason `recovery` only: `adds` (**exactly one**, the new desktop's `Add`; **always empty for any other reason**), the signed `recover` message with its `recover_finish` (or, when the code was used, a `recovery_signature` made with the code's key over the recover message's bytes and signature, which **consumes the code**: the chain has none afterwards, until the new Node writes a `SetRecovery`). **A `Takeover` with any other `Remove`, or a `Rotate` that wraps to either removed identity, is refused.** A claim, approval and stop all repeat `old_holder` and the screen shows it, so the user sees which computer is being removed.
- **After either entry, the chain is signed by the new Node's key.** Entries the old Node signed after `based_on` are **void** on a device that has accepted the move.
- **Fork rule.** Two entries naming one previous entry still mean a misused key, and the device stops, as today, unless §4.2.4 resolves it. **A `Takeover` is accepted only if its `based_on` is the device's own head.** A device that holds Node entries after `based_on` refuses the claim (`superseded`) and sends those entries to the claimant, which must claim again on the newer head. An approver must hold `based_on` as its head too. **`Remove`, `Rotate` and `Handover` entries are never discarded by any fork rule**, so a claim from a stale device can't bring back a removed one. Two `Takeover`s naming the same `based_on` delay each other (§4.2.2).
- **A device's answer to a higher term it can't verify** is to stop and show "This Node changed in a way this device can't check. Pair again or ask the owner of the group." It never falls back to the lower term.

The Node's id (`node` in every signed message, ADR-0014 §6a) is derived from the Node keys, so it changes with the role. That is the reason all consents bound to the old Node stop counting (§4.5). Nothing needs to be invented for it.

### 4. Move the Node

Settings › Node on **any paired desktop** has **Move the Node**. A phone doesn't show it and the Node refuses a move message signed by a phone (the signer kind is checked like every other kind, ADR-0014 §6a). The target must be a paired desktop, or the standalone `dn` of a headless server added as a device.

#### 4.1 Handover: the old Node is reachable

1. **Choose.** On desktop D the user picks the target T and chooses **Move the Node**. D signs `dn-node-move v1` (§7) and sends it to the old Node (through the paired channel or the call mailbox, ADR-0016 Amendment B). `target_node` comes from T's statement, never from D.
2. **Confirm in two places.**
   - **On T,** the app asks "Become the Node?". When the user confirms, T creates the new Node keys and signs `target_statement` with its device key (§3). The **check phrase is computed after that** and covers the old Node's key, T's device key and the new Node key. Both screens show it. Nothing happens on T without this step, and the old Node refuses a move whose `target_node` isn't covered by T's statement.
   - **On the old Node,** if it is a desktop app, it asks "Move the Node to ‹T›?" with the same phrase. **If it is headless (no one to ask), the move needs the same approval as a takeover (§4.2.2):** a second desktop's approval, or 72 hours, with a notice and **Stop this move** on every device. The 10-minute wait is gone. If D and T are the same computer ("Make this your Node"), the old Node's confirmation or that approval is **always** required, so a single compromised desktop can't take the role without anyone noticing.
3. **Drain.** The old Node stops starting jobs. Each approval it holds is **answered or cancelled**: answered by a person while the screen shows "Waiting for ‹n› approvals before moving", or cancelled and shown as such when the user chooses **Move now**. Approvals aren't secret from the new Node (they already sync to every device, ADR-0014 §6), so none is "passed on"; a held approval that was answered before the handover is simply in the synced record.
4. **Hand over.** The old Node signs `Handover` (§3). It stays a member only as an ordinary desktop with its own device key (a headless old Node is handled as in §3). It **retires its Node identity**: it stops serving as Node, deletes its Node private key after T has acknowledged the chain entry, and never serves again under that identity. The entry itself excludes that identity from later rotations, so the other devices don't depend on the deletion. **Nothing secret was sent before this step.**
5. **Move what only the Node holds, after the commit.** After T has acknowledged the committed `Handover`, the screen lists by name what only the old Node holds, and the user can leave any out (confirming on a device other than the one that asked for the move):
   - **connector sign-ins;**
   - **the keys of the mailboxes the Node owns for others:** form-response mailboxes (ADR-0015, ADR-0016 §4.1), webhook mailboxes with their webhook secrets (ADR-0016 §4.5), and invitation mailboxes (ADR-0016 §4.4). Handing them over keeps every form link and webhook URL working. A mailbox left out is closed, and the screen says which links stop working;
   - **job state.**
   Each is sealed to T's Node key (HPKE) and sent over the paired channel, never through the Relay in a form it could read. **Then the old Node deletes every one of them it held, moved or left out,** closes the mailboxes it handed over, and the screen says "Sign-ins on ‹old› were deleted". Whatever isn't moved shows on T as "Sign in again".
6. **Everyone follows.** The entry travels like any chain entry (direct or the sync record, ADR-0016 Amendment C2.3). Each device checks it (§3), pins T's Node key and starts using T. A device that was offline follows when it next fetches; until then it can only reach the old Node, which now refuses it with `replaced`.
7. **The Relay.** T keeps the group's Relay (§8) and creates its own call mailbox. Devices learn them through the call-mailbox descriptor (ADR-0016 Amendment C). The old Node's call mailbox is closed 15 minutes after the handover, like a rotation.

If any step fails before 4, nothing has changed and nothing secret was sent: the old Node is still the Node, and the screen says where it stopped. After 4 the move is done; a device that missed it catches up as in 6. If sending in step 5 fails after the handover, the screen tells the user to sign in again on the new Node, to re-issue form links and webhook URLs, and to revoke the old sign-ins at each service.

#### 4.2 Takeover: the old Node is gone

For a lost, stolen, broken or wiped Node, another desktop **claims** the role. The screen says first what is lost (§4.4).

1. **Claim.** On desktop C the user chooses **Take over as Node** and one of two reasons, then reads the warning and types the device's name to confirm. C creates the new Node keys and signs `dn-node-takeover v1` (§7), naming `based_on` (the last chain entry C holds), `old_holder` (from the chain) and `reason`:
   - **`unreachable`** ("I can't reach my Node right now"): liveness counts (below). A Node that is only asleep, off or slow protects itself.
   - **`lost`** ("My Node is lost or stolen"): liveness is ignored. **A `lost` claim always needs a qualifying approval (below) and never takes effect without one**, so a live, honest Node can't be taken by a single claimant.
2. **Pending.** Every other device shows "‹C› wants to become your Node. It would replace ‹old_holder›." with **Stop this**, and applies these rules, which depend only on signed data (4.2.4):
   - **Qualifying approver.** An approver is, in the usual case, a desktop that has been a member for at least **7 days** before the claim's `signed_at`, was **not** added by a pairing started or confirmed on the claimant, and differs from the claimant. The approver shows the new Node key's check phrase and `old_holder`, and asks for the device's name to be typed. It signs `dn-node-takeover-approve v1`, which lists in `overrides` **every stop it has seen**. **In a group with no other qualifying desktop** (one desktop plus a phone, or a headless Node with `holder: null` and no device key of its own), **a phone member that meets the same age and not-added-by-the-claimant tests is the qualifying approver for a `lost` claim**, by its typed confirmation of `old_holder`'s name (or the Node's name) with the app unlocked. Its approval starts the **72-hour wait** (not 24), because a phone is a weaker second factor than a second desktop.
   - **With a qualifying approval,** the takeover is effective after a **minimum wait of 24 hours**, counted from the later of the claim's and the approval's `signed_at`.
   - **Without one,** an **`unreachable`** claim (never a `lost` one) is effective after **72 hours** from its `signed_at`, if the old Node wasn't seen. Phones can show and stop any claim; they approve only as in the bullet above.
   - **Which stops hold a claim.** A stop holds a claim until a qualifying approval lists that stop's hash in `overrides`. **Order by `signed_at` never decides anything**: a stop dated ahead can't beat an approval that lists it, and a later unlisted stop holds the claim until it is listed. A stop **signed by the old Node's key also holds a `lost` claim** until a qualifying approval lists its hash in `overrides`; it can delay a claim but can't end it, and a stolen Node can't hold one for ever, because one qualifying approval overrides it. A stop never holds a `recovery` (§4.7) that used the code.
   - **Liveness ("seen") is defined:** an authenticated contact from the old Node's key at the current term, through the paired channel or its signed sync record, **after** the claim's `signed_at`. An `unreachable` claim is refused while the old Node was seen within its wait; a `lost` claim ignores it.
   - **Single-desktop groups.** The phone's typed approval is the qualifying approval (above), and the wait is 72 hours. A member's stop holds until an approval lists it. The claimant can **restart** the 72 hours **once**.
   - **During a pending claim,** devices refuse a `Handover` or any other old-Node entry signed after the claim was first seen, unless a qualifying desktop confirms it. So a thief with the old Node's key can't hand the role away mid-claim.
   - **Clocks.** Each device first checks a claim against its **own clock at first sight**: a `signed_at` more than 5 minutes ahead, or older than 7 days, is refused. The waits run from the signed times, and a device never follows a `Takeover` before the wait has also elapsed on its own clock since it first saw the claim, so a claim backdated by its signer gains nothing. A claim that isn't effective within 7 days expires. Each device keeps the claim, approvals and stops for the claim's life plus 7 days.
3. **Effective.** C writes `Takeover` (§3), carrying the approval and every stop hash. A device follows it only if its signed data says the claim is effective and every stop it holds is in `overrides`. The old Node **and `old_holder`** are removed, and the **group key is rotated** to the remaining members only: the old Node may be in someone else's hands, so it must not read what is synced from now on. Its call-mailbox grants are deleted and the new Node's mailboxes are created (ADR-0016 Amendment C3, C5). **Other mailboxes the old Node owned** (form-response, webhook and invitation mailboxes) are lost with it: the new Node creates new ones, and the screen tells the user to **rotate webhook URLs at each source and re-issue form links**. Webhook secrets the old Node held are treated as exposed if it was stolen.
4. **Resolving a disagreement.** Devices judge a claim from signed data, but some may hold stops others never saw. `dn-node-resolve v1` (§7) is how the group settles it with a signature: a qualifying desktop (not the claimant) signs `outcome: follow` or `reject` for one `claim_hash`, listing the stops it considered. Devices apply the highest resolution in its `replaces` chain; two resolutions that don't chain show one message (below) and wait for a desktop to sign a new one that replaces both, after a fresh typed confirmation. A device that disagrees with a resolution follows it, and stops showing the message. Single message for every disagreement (§4.2, §6, §10): **"Two computers disagree about your Node."**, with **Choose which one**.
4. **Everyone follows**, as in 4.1 step 6.

#### 4.3 Which computer can claim

Any paired **desktop** can. A phone can't. A desktop that was removed can't (it isn't a member). A claim is checked against the member list inside the same transaction that applies it, as every signed message is (ADR-0014 §6a). **The exception is a recovery (4.7):** its claimant is a new desktop that isn't a member yet. A phone member signs for it, and the `Takeover` of reason `recovery` also carries an `Add` for that desktop (so its `removes` list is still exactly the old Node identity and `old_holder`, plus this one `Add`).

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
| **Handover, old Node online** | It retires its Node key after the new Node acknowledges (4.1.4). It refuses every request from then on with `replaced` and tells the user "This computer is no longer your Node" |
| **Takeover, old Node lost or stolen** | It is removed as a member, the group key is rotated, its call-mailbox grants are deleted and its mailboxes are rotated (the same steps as removing any device, ADR-0014 §2). Devices only pin the new Node key, so they never connect to it. It can't read anything synced after the rotation |
| **The old Node comes back online later** | On its next contact it receives the chain, sees a higher term and its own removal, and stops serving: it shows "Your Node moved to ‹C›. This computer is no longer part of the group" and offers **Delete all** (ADR-0014 §8). Entries it signed after `based_on` are void on every device that accepted the takeover |
| **An attacker holds the old Node's key** | It can sign entries at the old term. No device accepts a lower term than the one it has pinned, and no device that accepted the takeover accepts an old-term entry after `based_on`. The attacker can't read data synced after the rotation. What it already holds (the data and sign-ins on that machine) it keeps, and that is the reason the screen says to revoke those sign-ins at each service |
| **Two Node runtimes on one computer** | See §5: only one runs at a time |
| **A device that missed the move** | It can still talk to the old Node until it syncs. When it reaches any member, or fetches the sync record (ADR-0016 Amendment C2.3), it learns the chain and refuses the old Node. The window is the 7 days a sync record lives. A device offline longer asks to pair again |

A thief with the old Node's key and a **device that never syncs again** is the one residual case: that device keeps trusting the old Node. It is the same residual case as a removed device that is offline (ADR-0014 §2). The takeover screen says so and offers **Delete all** on any device that is in reach.

#### 4.7 Recovery from the phone, when the only desktop is lost (decided by the owner)

The main user has one desktop that is the Node, plus a phone. If the desktop is lost, no desktop is left to claim the role (a phone is never the Node, ADR-0019), and a new desktop can't join without the Node's signature. **The phone starts a recovery and a new desktop becomes the Node.** The phone only authorizes; it does not hold the role. There are two ways to finish: wait 72 hours, or use a recovery code and skip the wait.

**What recovery never does.** **A Node that is off, for any length of time, with no recovery started, is never affected.** A month away with the power cut changes nothing. Nothing in this ADR removes, expires or demotes a Node because it has been quiet. Only a signed recovery (or a takeover, §4.2) started by a person can, and it never completes by itself.

**The steps**
1. **Together.** With the phone and the new desktop in the same place, the phone scans the new desktop's pairing code (ADR-0014 §2.1). The new desktop creates its new Node keys.
2. **Confirm.** The person types a confirmation (the lost Node's name, which comes from the chain, so it's the computer that would be removed) and unlocks the app on the phone. The phone signs `dn-node-recover v1` (§7).
3. **Wait, or the code.**
   - **Without the code,** a **72-hour wait** starts, counted from the recover message's `signed_at` and, on each device, from its own first sight of it (4.2.2 clocks). The phone shows "Recovering your Node" with **Cancel** for the whole wait. Every other device shows it too.
   - **With the recovery code,** the person types it, the phone adds a signature made with the code's key, and the recovery is **effective at once**, with the same typed confirmation and no wait.
4. **The old Node reappears.** If the old Node makes an **authenticated contact at the current term** during the wait (an authenticated paired-channel contact from its Node key, or its signed sync record, after the recover message's `signed_at`), the recovery **ends by itself**, and the phone says so. A stolen Node that stays online therefore stops a recovery **without the code**. That is the reason the code exists.
5. **Finish.** After 72 hours, **the recovery does not complete by itself.** The person taps **Finish recovery** on the phone, which signs `dn-node-recover-finish v1`. The wait must have elapsed on every device's own clock too. (With the code there is nothing to finish.)
6. **Result.** The new Node writes `Takeover` (reason `recovery`, §3): the old Node identity and `old_holder` are removed, the **group key is rotated** to the remaining members and the new desktop, the new desktop is added as a member, and the old Node's mailboxes are **closed or handed over** as in 4.2.3 (form links re-issued, webhook URLs rotated). **Connector sign-ins and add-on grants are re-confirmed on the new Node** (4.4, 4.5). The phone's copy of the data and the group's history keys go to the new Node, wrapped to its keys, so nothing synced is lost.

**The recovery code**
- **Made when the first Node is set up**, and shown once, with a screen that asks the person to print it or save it in a password manager and to type part of it back to prove it was saved. It is **128 random bits** written as **26 base32 data characters plus 1 check character, 27 in all**, in groups. There is no copy button on the screen (a shared clipboard would put it on the phone); it can be printed or typed into a password manager.
- **Only its public key is recorded:** the code is the seed of an Ed25519 key (HKDF, label `dn-recovery v1`), and `recovery_key` in `Create` is the public half. **The code is never stored** on any device after it is shown, never sent to the Relay or to Almend, and never synced. A copy of the chain reveals only the public key.
- **Verification is offline.** Every device checks the signature made with the code's key against the chain's current `recovery_key`.
- **It is never enough alone.** The recover message must also be signed by a member (the phone), unlocked and confirmed with the typed text. Someone with **both the unlocked phone and the code can recover at once**, and the save-the-code screen says so plainly. **Recovery with the code is immediate and can't be cancelled, by the owner's explicit choice;** that is the trade for recovering without waiting. Someone with only the code, or only the phone, can't skip the wait.
- **Using the code consumes it.** The `Takeover` carries a new `recovery_key` slot that is empty; the new Node asks the person to **make and save a new code** right away, and the new code's public key is written by a signed `SetRecovery` entry, which replaces the old one. Until the person does that, there is no code and the 72-hour path applies.
- **Settings › Node can make a new code at any time,** with a typed confirmation. The `SetRecovery` entry **revokes the old code**. It carries the **old code's signature** (the person types the old code), or else it waits 72 hours with a notice and Cancel and needs a member's device-key confirmation (§3). A person who lost the old code uses the 72-hour route. Nobody holding only the Node's key can revoke the code.
- **Wrong codes are rate-limited locally** (the app allows 5 tries, then waits, doubling up to 1 hour). With 128 random bits this doesn't protect against guessing, which is infeasible anyway. It stops mashing and shows a plain message.

**Threats this path adds.** A phone stolen **and unlocked** with the person's typed confirmation known can start a 72-hour recovery; the person sees "Recovering your Node" on every other device, can **Cancel** from any of them, and the old Node's own contact ends it. Someone with the phone and the code recovers at once; that is the stated trade for being able to recover immediately. The code is a bearer secret, and the screen says: keep it where a thief of the phone can't also find it.

### 5. "Keep running when Almend is closed"

Settings › Node has a switch, **off by default**.
- Turning it on shows a confirmation that says what is installed (the Node service for this computer, started at login or at boot), under which account it runs, and that it keeps running when the app is closed. The user confirms, then the operating system asks for permission: the **Mac asks for the administrator password** (a system service), Windows asks through UAC, Linux through polkit. Without a confirmed prompt nothing is installed.
- The service is the same one `dn node install` creates (ADR-0014 §9): a dedicated unprivileged user, one data folder, the same hardening per platform. The app never writes it silently. Turning the switch off removes it, with its own confirmation, and keeps the data.
- **The switch is per computer,** not per group. It is shown only on the computer that holds the role, and a computer that doesn't hold it shows nothing.
- **If the role moves,** the old computer's service is stopped and removed in the same handover (4.1.4) after its own confirmation, never silently. In a takeover it can't be: the old computer asks when it comes back (4.6).
- **Only one Node runtime runs on a computer.** When the service is on, the app runs **no** Node of its own and is a client of the local service (a local pairing, the same as any device). Turning the switch on is a **local handover of the Node state** (Node keys, connector sign-ins, consents, nonce table, mailbox keys) from the app's secret store into the service's `dn-secrets` store (ADR-0014 §7). The app deletes its copy only after the service has confirmed it holds the state and is serving, and the Node id and term don't change. Turning the switch off does the same in the other direction. If either step fails, the state stays where it was and the screen says so; the two never serve at once.
- "The app installs no daemon behind the user's back" stays true: the app installs one only after an explicit switch and the OS's own prompt.

### 6. Threat model

| Threat | Defence |
|---|---|
| **A rogue paired desktop claims the role.** It is a member, so it can sign a move | A `lost` claim always needs a qualifying approval (a second desktop, or in a one-desktop group the phone's typed confirmation), an `unreachable` claim is refused while the Node was seen, and a handover needs the old Node's own `Handover` signature plus T's own statement (§3), so a rogue desktop can't name a key of its own for an honest target. Against a lost Node it can still claim, so: a **qualifying second desktop's approval** (member for 7 days, not added by the claimant) with a 24-hour minimum wait, or a **72-hour wait**, with a notice and **Stop this** on every device. A stop signed by the old Node's key holds a `lost` claim only until an approval lists it. A handover from a headless Node needs the same approval, not a short wait (4.1.2). A claim is void if the claimant is removed first. Residual: a group whose only desktop is compromised loses the role after 72 hours if the user doesn't open any device. The notice is on the phone. Two rogue members who vouch for each other are outside this design |
| **A replayed move message.** An attacker records a signed move and sends it later | Every move message is a signed envelope: Node id, signer, `signed_at` within the 10-minute window, a nonce recorded in `sync_signed_nonces` (shared by every kind), and `replaces` (ADR-0014 §6a). A move is bound to `based_on`, `term` and the target's keys, so replaying it after the chain moved on is refused (`superseded` or `stale_term`). A replay of a **completed** move names a Node id that no longer holds the role (`wrong_node`). Approvals and stops name the claim by `claim_hash` and repeat its fields (§7), so one can't be reused on another claim. Takeover messages are checked on each device's own clock (4.2.2) |
| **A split brain: two Nodes** (the old one reappears, or two desktops claim at once) | The chain has one term at a time. Devices pin the highest valid term and never go back. A Node that sees a higher term stops serving. Two takeovers naming the same `based_on` **delay each other** (4.2.2). A device that holds a stop the `Takeover` doesn't list never follows it. If devices still disagree, a signed resolution settles it (4.2.4) and every device shows the same message, "Two computers disagree about your Node.". Entries the old Node signs after `based_on` are void only on devices that accepted a takeover whose `based_on` was their head (§3) |
| **A stolen old Node that stays online, or a thief who dates stops ahead** | A `lost` claim ignores liveness and stops signed by the old Node's key alone, and a stop never wins by its `signed_at` (4.2.2) |
| **A rogue claimant removes an honest desktop** | `old_holder` comes from the chain, not the claimant, and is repeated and shown in the claim, approval and stop (§3) |
| **A stolen old Node, still holding keys and sign-ins** | Takeover removes it as a member and rotates the group key (4.2.3). Devices never connect to it. What it already had on disk is not recoverable by us; the screen says to revoke connector sign-ins |
| **A man in the middle during handover** | The check phrase (4.1.2) is computed after T creates its keys and covers the old Node's key, T's device key and the new Node key. Secrets are sent only after the commit, sealed to T's Node key |
| **Downgrade:** an attacker offers a lower term or a chain that skips the move | Devices never accept a lower term. A chain that skips a term is refused as unverifiable (§3) |
| **A malicious Relay** drops or reorders the move message | It sees only sealed messages. A dropped message leaves the old state. A reordered one is refused by `replaces`, the window and `based_on`. The Relay is already outside the trust boundary (ADR-0016) |
| **A move used for denial of service:** spam of claims | Claims are signed by members only, each needs a nonce within the caps (ADR-0014 §6a, 128 live per signer). A stop delays a claim and never ends it (4.2.2), so a rogue member or a thief with the old key can't block recovery for ever |
| **A thief with the stolen Node revokes the recovery code** | `SetRecovery` needs the current code's signature; without it the change waits 72 hours with a notice and Cancel, needs a member's confirmation, and is ignored once a recovery has started (§3) |
| **The only desktop is lost** | §4.7: the phone starts a recovery. 72 hours with Cancel and a final Finish tap, or the recovery code at once. A quiet Node is never touched. A stolen Node that stays online stops a recovery without the code |
| **A thief with the unlocked phone** | Needs the typed confirmation, then a 72-hour wait with Cancel on every device. With the code too, recovery is immediate (stated on the save-the-code screen) |
| **A claimant that lies about its form** (says `server` to avoid warnings) | The form changes wording only (§2) |
| **Rollback of the Node's own state** after a restore from an old copy | The restored Node's chain has a lower term than its peers hold; it stops serving and tells the user (as the call-mailbox epoch rule does for mailboxes, ADR-0016 Amendment C1) |

### 7. Protocol messages

All use the signed envelope of ADR-0014 §6a: `<label> v1`, a newline and `canonical_json` with `node`, `signer`, `signed_at`, `nonce`, `replaces` and the kind's fields, Ed25519, one `BEGIN IMMEDIATE` apply, nonces in `sync_signed_nonces`. **Protocol minor 5** (minor 3 is reserved for `CallMailbox`, minor 4 is pause-all). ADR-0014's envelope assumes the Node checks every message. Some of these are checked by **every device**, so ADR-0014 §6a gains a column for that (below), and each kind fixes its own rules:

| Kind | Signer | Checked by | Clock rule | Nonce kept | `node` is | Size |
|---|---|---|---|---|---|---|
| `dn-node-move v1` | a desktop member | the old Node | 10-minute window, as every Node-checked kind | 20 minutes | the old Node's id | 2 KiB |
| `dn-node-move-stop v1` | any member (phones too) | the old Node and every device | first-seen: refused if more than 5 minutes ahead; the move itself is stopped while it is pending | the move's life + 7 days | the old Node's id | 1 KiB |
| `dn-node-takeover v1` | a desktop member | every device | first-seen at the device: refused if more than 5 minutes ahead or older than 7 days (4.2.2) | the claim's life + 7 days | the Node id pinned at the claim's `term - 1`; a device refuses it if that isn't the id it pins | 2 KiB |
| `dn-node-takeover-approve v1` | a qualifying desktop (4.2.2) | every device | as the claim | as the claim | as the claim | 4 KiB (up to 32 stop hashes) |
| `dn-node-takeover-stop v1` | any member (phones too), **or the old Node's key**, which is verified as the key pinned at the claim's `term - 1`, not by a member lookup | every device | as the claim | as the claim | as the claim | 1 KiB |
| `dn-node-resolve v1` | a qualifying desktop other than the claimant | every device | as the claim | as the claim | as the claim | 4 KiB |
| `dn-node-recover v1` | any member (the phone) | every device | first-seen, as the claim (4.2.2) | the recovery's life + 7 days | the Node id pinned at the recovery's `term - 1` | 4 KiB |
| `dn-node-recover-finish v1` | the member that signed the recover message | every device | as the recovery; not before the 72 hours on the device's own clock | as the recovery | as the recovery | 2 KiB |

Fields of each (all in addition to the envelope):

| Kind | Fields | `replaces` |
|---|---|---|
| move | `target` (device id), `target_node` (public keys), `target_statement` (T's device-key signature, §3), `based_on`, `term`, `old_holder` | `null` |
| move-stop | `move_hash` (SHA-256 of the move's signed bytes and signature) | the move's nonce |
| takeover | `based_on`, `term`, `new_node`, `claimant`, `old_holder`, `reason` (`unreachable`, `lost` or `recovery`) | `null` |
| takeover-approve | `claim_hash`, and a repeat of `claimant`, `old_holder`, `new_node`, `based_on`, `term` (devices check they match), and `overrides` (hashes of every stop seen) | the claim's nonce |
| takeover-stop | `claim_hash` and the same repeated fields | the claim's nonce |
| recover | `based_on`, `term`, `new_node`, `new_device` (the new desktop's keys, from the scanned code), `old_holder`. The code's signature, when the code is used, travels beside the message in the `Takeover` entry, over the message's bytes and signature | `null` |
| recover-finish | `recovery_hash`, `history_keys` (wrapped to `new_node`) | the recover message's nonce |
| resolve | `claim_hash`, `outcome` (`follow` or `reject`), `stops_considered` | the last resolution's nonce for this claim, or `null` |

`claim_hash` (and `recovery_hash`) is the SHA-256 of the message's signed bytes and signature; `dn-node-takeover-stop` also stops a recovery (it names the recovery's hash); a stop is named by its own hash in `overrides`. Answers on the paired channel: `NodeMoveApplied {term, new_node, at}`, `NodeMoveRefused {code}`, `NodeMovePending {until}`. Codes: `not_a_member`, `not_a_desktop`, `not_qualified`, `wrong_node`, `stale_term`, `superseded`, `clock`, `stale`, `replayed`, `too_many`, `unavailable` and `replaced` (what the old Node answers after a move). The Node's add-on list and the Settings › Node view gain `role` (`this`, `other`), `term`, `holder` and `pending_move` (who, when, until).

**The chain** gains `Handover`, `Takeover` and `SetRecovery` (§3) with their fields, and `holder` and `recovery_key` on `Create`. That is a contract change in `dn-sync`'s chain format, so it carries a chain version bump: **version 2** adds `term` to every entry. Devices on version 1 refuse a chain with these events and ask the user to update. Devices on version 2 still read version 1 entries, as term 0 with no holder and no recovery code; a version 1 entry can't follow a version 2 entry and can't be one of the new events. A chain made before this change keeps working, and its first `SetRecovery` needs no proof because it has no code. **The Node refuses to start a handover, and a claimant warns before a takeover, while any current member reports a protocol minor below 5**, because such a device would keep trusting the old Node.

**Amendment to ADR-0014 §6a:** the shared envelope there says "the Node checks every kind". With ADR-0025, a kind says in its definition who checks it (the Node, or every device), which clock rule it uses (the 10-minute window, or first-seen with a longer life) and how long its nonce is kept, and `node` is defined as the Node id the message concerns, checked against the id the checker pins. ADR-0014 §6a points here.

### 8. The Relay region (issue #800)

- A **new group** picks its Relay region from the first pairing: the region of the Node's computer when the first device is paired, offered to the user and changeable there.
- **A move keeps the group's Relay.** Mailboxes, grants and descriptors all live there, and a move that also changed the Relay would force every device to re-learn mailboxes in two places. The new Node creates new mailboxes **on the same Relay**.
- **Changing the Relay** is a separate setting (ADR-0016 §7), and it is not part of a move. If the user also wants a different region, they do it after the move.
- Settings › Node shows which Relay the group uses and where it is.

### 9. Licensing: decided by the owner

**The Node is not free; it is a paid feature.** ADR-0014 §9a's licence check stays exactly as it is: the signed, offline licence file or trial (ADR-0013 §6), checked by the official Node build, never phoning home, with a 14-day trial in every case and no extension. The trial is a signed licence that the licence service issues on request; the app can't sign one itself.

- **Without a paid licence (or a trial),** the desktop app has **no Node**. It works exactly as today: chat, models, tools on that computer, no background jobs while the app is closed, no held approvals. Settings › Node shows "Node is a paid feature" with **Get the paid plan** (§10). The Node runtime ships in the app but isn't started as a role.
- **When a paid licence or a trial is activated,** the **first desktop becomes the Node**, and that is when the **recovery code** is created and shown (§4.7). A group that already has a standalone Node keeps it.
- **If the paid licence lapses,** the Node stops its Node work: **no jobs, no new Relay calls** (sync with the paired devices that is already direct is left as ADR-0014 §9a says). It **keeps its role, keys and data**, so **renewing resumes it with no new pairing and no recovery**. **Nothing is deleted**, and all data stays readable and exportable on every device (ADR-0013: data is never locked behind a licence).
- **Move the Node and recovery need the paid licence too.** One exception, **for safety**: a lapsed user can still **remove a lost Node from their devices**. That is the recovery path of §4.7 (the 72-hour wait, or the code) without a new Node: it removes the old Node identity and `old_holder`, rotates the group key, and leaves the group with no Node. `Takeover` gains the reason `remove` for it: `new_node` is `null`, there is no `adds`, it is signed by the claimant's device key, and it follows the same approval and wait rules. After it, the devices keep syncing directly, and a Node can be created again when a paid licence is active, as a new term from that entry.
- **What this is not.** The Relay stays ungated in code (ADR-0016). The Node's source stays public under PolyForm Shield 1.0.0 (ADR-0017); a person may remove the check for their own non-competing use, as §9a already says.

ADR-0014 §9a is updated to say that the Node, now in every desktop, is a paid feature, and that the desktop app without it needs no licence.

### 10. Screens (approved wording)

Buttons are verb plus noun, sentence case, no full stops on labels.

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

The same screen, in the other cases:

```
(E) Without a paid licence: Node is a paid feature
┌──────────────────────────────────────────────────────────────┐
│ Node is a paid feature                                  │
│ A Node keeps your jobs and approvals running when Almend is  │
│ closed, and lets your phone reach your computer. Almend      │
│ works as before without it.                                  │
│ [ Get the paid plan ]            [ Start free trial ]            │
└──────────────────────────────────────────────────────────────┘

(F) The paid plan has ended
┌──────────────────────────────────────────────────────────────┐
│ Your Node is paused                                          │
│ The paid plan ended on 3 Dec. Jobs and remote access are off.    │
│ Nothing was deleted. Renew the paid plan and your Node starts    │
│ again.                                                       │
│ [ Renew the paid plan ]          [ Remove a lost Node ]          │
└──────────────────────────────────────────────────────────────┘
```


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
  "Two computers disagree about your Node."      [ Choose which one ]
  "Your Node is online. Use Move the Node instead of taking over."
```


#### Screen 3: Save your recovery code (shown once, when the first Node is set up)

```
Save your recovery code

If you lose this computer, this code lets you set up a new Node
at once, from your phone, without waiting 72 hours.

   K7Q2-M9XF-3TWD-84HR-ZP6C-N5Q

[ Print code ]

Keep it somewhere safe: type it into a password manager or keep a
printed page. There is no copy button, so the code doesn't land on
your phone through a shared clipboard. Almend doesn't keep a copy
and can't show it again.

⚠ Anyone who has this code and your unlocked phone can take over
  your Node straight away. Don't keep the code on your phone.

Type the first 4 characters to show you saved it:   [ ____ ]
[ I saved it ]                      [ Make this later ]
```

#### Screen 4: Recover your Node (on the phone)

```
Recover your Node

Your Node ‹Work laptop› isn't available. You can set up
‹New desktop› as your Node.

  What will change
   • ‹Work laptop› is removed from your devices.
   • Sign-ins and add-ons on the new Node need your OK again.
   • 2 approvals that were waiting there are lost.

  Type the name of the old Node to confirm:   [ Work laptop ]

  [ Use recovery code ]      Set up at once, with your code
  [ Wait 72 hours ]          Nothing changes until you finish

  Why wait? So no one who briefly gets hold of your unlocked
  phone can take over your Node. If this wasn't you, tap Cancel
  on any of your devices. If your old computer comes back online
  during the wait, the recovery stops by itself. Have your
  recovery code? Use it to finish now.

[ Cancel ]
```

#### Screen 5: Recovering your Node (banner on every device)

```
Recovering your Node
‹New desktop› will become your Node. 71 hours left.
If ‹Work laptop› comes back online, this stops by itself.
Why wait? [ Why? ]  opens: "So no one who briefly gets hold of your
unlocked phone can take over your Node. If this wasn't you, tap
Cancel on any of your devices. If your old computer comes back
online during the wait, the recovery stops by itself. Have your
recovery code? Use it to finish now."
[ Cancel recovery ]

(after 72 hours, on the phone that started it)
Recovering your Node
The wait is over. Nothing has changed yet.
[ Finish recovery ]            [ Cancel recovery ]
```

## Questions for the owner

- **A1.** When a paid licence or a trial is activated, the first desktop becomes the Node, but its network part (listening, Relay mailboxes, jobs) stays off until the first pairing or the first background job. Confirm.
- **A2.** Takeover waits: a second desktop's approval with a 24-hour minimum wait, or 72 hours without one; an approver must be a member for 7 days. Longer, shorter, or different?
- **A3.** Handover moves connector sign-ins after the handover is committed (listed, sealed to the new Node, any can be left out), then the old Node deletes its copies. Or never move them and always ask the user to sign in again?
- **Decided by the owner:** licensing (§9): the Node is a paid feature. It is no longer an open question.
- **Decided by the owner (gap 9):** the only-desktop recovery is §4.7: 72 hours, or the recovery code to skip the wait. It is no longer an open question.
- **A5.** The old Node's confirmation: a desktop old Node always asks. A headless old Node has no one to ask, so its handover needs the takeover approval (a second desktop, or 72 hours). Keep, or loosen it?

## Options considered

| Option | Why not |
|---|---|
| **Keep the Node a separate install** | The main user has one desktop. A server install first is the wrong first step, and it contradicts the owner's direction |
| **Let the Node key be the desktop's own device key** | Moving the role then means changing a device's identity, and a lost laptop would carry the group's root key. A separate Node identity keeps the role movable and the device key stable |
| **Move by copying the Node's private key to the new computer** | The old Node would still have a working copy; there is no way to say which one is real, and a stolen Node couldn't be cut off |
| **Takeover with no wait and no second approval** | A single compromised desktop could take the role at once, with no one noticing |
| **Phones as candidates** | A phone can't stay awake, hold a model or run jobs, and loses the Node's privacy rationale (ADR-0019) |
| **A shared recovery code that can reclaim the role** | A new secret to store and lose, and a second route for an attacker. The paired desktops are the recovery path, as for add-on consent |
| **Recovery by starting a new group from the phone's copy** | Rejected: the lost Node would stay a valid member of the old group, with its keys and sign-ins |
| **No recovery for a user with one computer and a phone** | Rejected: too harsh for the most common setup |
| **Carry consents over silently** | A consent is for one Node's identity and manifest (ADR-0014 §6a). The new Node is a different machine; re-confirming once costs little and keeps the rule that consent is a person's choice |

## Trade-offs

- **A takeover is slow on purpose** when only one desktop exists (72 hours), because speed is what an attacker wants.
- **A move re-asks for every add-on once.** That is a cost for people with many add-ons, and it keeps consent honest.
- **Two identities on one computer** (device and Node) make the model slightly harder to explain, and make the role movable.
- **The chain format changes.** Old devices must update before they can follow a move.

## Consequences

- **`dn-sync`** gains `term`, `Handover`, `Takeover`, the message kinds in §7, `SetRecovery` and their checks, a chain-version bump, and an update to the design note's §8.
- **`dn` / the app** gain the role in `Settings › Node`, Move the Node, the background-service switch and the "Make this your Node?" suggestion. The `dn` runtime is built into the app, started as part of it.
- **ADR-0014** is amended where it describes a separate install, device removal, the licence and the install paths (pointers added in its sections).
- **`dn-core`** is unchanged. If the form or role types need to be shared with the UI, that is a separate `dn-core` change with its own ADR reference.
- **Dependencies:** none.
- **Not decided here:** licensing (§9), and anything about a Node hosted by Almend.

## Action items (to be filed as issues after the owner's review)

1. `dn-sync`: `term`, `holder`, `Handover`, `Takeover`, chain version, design note §8.
2. Message kinds in §7, with the shared envelope, caps and tests for replay, window, nonce, membership and fork.
3. Takeover rules: second-desktop approval, the 72-hour wait, stop, and the old Node's refusal (`replaced`).
4. Handover: drain, passing on approvals, the target's statement, retiring the old Node identity, and sealing connector sign-ins to the new Node after the commit.
5. Re-confirmation of add-on consents on the new Node, and handing over or closing the form, webhook and invitation mailboxes.
5b. The recovery code, `recovery_key` in `Create`, `SetRecovery`, `dn-node-recover` and `-finish`, and the three screens (§10).
5a. One Node runtime per computer: the local state handover to and from the service (§5).
6. Settings › Node and Move the Node screens, with the owner-approved wording.
7. The background-service switch and the OS prompts per platform.
8. The "Make this your Node?" suggestion and the device `form`.
9. Relay region follows the Node and the first pairing (#800).
10. The licensing change to ADR-0014 §9a once the owner decides.
