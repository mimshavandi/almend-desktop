# dn-sync: how devices and the Node keep one data set

**Status:** Draft for review · **Date:** 2026-11-26 · **Implements:** [ADR-0014](../adr/0014-almend-node.md) §2, §3, §6 and §8 (action 1), with [ADR-0016](../adr/0016-almend-relay.md) §4.3 · **Crate:** `dn-sync`

This note specifies sync before any sync code is written. It covers:
- what a record is;
- the clock;
- deletes and tombstones;
- conflicts;
- the group key and its rotation;
- how Relay mailboxes carry changes when devices aren't online together.

Pairing, the paired transport, the Node runtime and the server secret stores each get their own PR (ADR-0014 actions 2 to 5). This note only states what sync needs from them.

## 1. Goals and limits

**Goals**
- Every runtime (the desktop app, the Node, later a phone) keeps a **full local copy** and works offline. Sync never makes a local action wait for the network.
- **Every runtime ends with the same state** once it has seen the same changes, whatever order they arrived in.
- **Nothing is lost silently.** Concurrent text edits keep both versions (§6). Changes that can't be applied yet are listed with the reason (§9).
- **Nothing between the devices can read or change a record:** not the network, not a Relay, not a backup of the sync log (§7).
- **A removed device can't send or read anything new** (§8).

**Limits** (stated, not solved here)
- The Node and every paired device hold the data decrypted (ADR-0014 "Be honest"). Sync protects data between devices, not on them.
- A **paired device that is compromised** can do anything the user can do: delete chats, change settings, approve calls. Sync limits what it can do in secret: every change is signed by the device that made it, so the change history names it, and a device that sends two different changes under one number is caught (§9.3). Removing the device ends it (§8).
- **Metadata on the Relay** (mailbox ids, sizes, timing) is as ADR-0016 §3 states.

## 2. Terms

| Term | Meaning |
|---|---|
| **Device** | One runtime with its own key pairs: a desktop app install, a Node, a phone. |
| **Device group** | The devices paired with one Node. A group has exactly one Node (§8.1). |
| **Record** | One synced item, for example a chat, a message, a project, a setting. It has a collection, an id and fields. |
| **Change** | One local transaction's edits to records, made by one device. |
| **Envelope** | A change, signed by its author and sealed with the group key. It is the only form a change takes outside the device that applies it. |
| **Log** | The envelopes a device keeps to pass on to other devices. |
| **Vector** | For each author, the highest change number a device has applied with no gaps. |
| **Epoch** | A numbered group key. It changes when a device is removed. |

## 3. Records

### 3.1 Identity
- A record is identified by **(collection, id)**. Ids are UUIDv7, as every synced table already uses (`dn_core::Id`). Settings use their key as the id.
- Collection names are fixed strings in code, for example `chat`, `message`, `project`, `project_file`, `artifact`, `artifact_version`, `chat_skill`, `addon_memory`, `setting`, `approval`. A new collection is a code change with its own tests.

### 3.2 Which data syncs (ADR-0014 §3)

| Collection | Source today | Kind (§3.3) | Notes |
|---|---|---|---|
| `chat` | `store_conversations` | fields | Title is text; model, project and the trash time are scalars |
| `message` | `store_messages` | append | Synced once it leaves `streaming`; never while it is still streaming. Carries `parent_id` from minor 10 (§6.3) |
| `project` | `store_projects` | fields | Name and instructions are text |
| `project_file` | `store_project_files` + the file | fields + blob | The content goes as a blob addressed by SHA-256 (§10.3). `source_path` is per device and doesn't sync |
| `artifact`, `artifact_version` | `artifact_*` | fields, append | Needs a version id; see §6.4 |
| `chat_skill` | `app_conversation_skills` | fields | |
| `addon_memory` | add-on memory (ADR-0013 §5) | fields | Item text is text |
| `setting` | `app_settings` | fields | Only keys declared group-wide (§3.4) |
| `approval` | held-approvals queue (ADR-0013) | state machine | §6.5 |

**Never synced:** downloaded models, the knowledge index (each runtime rebuilds it), secrets (unless the user asks per key, in a later change), logs, the tool side-effect ledger, knowledge sources (they are folder paths on one machine), and approvals to launch local tool servers (they name a command line on one machine).

### 3.3 Three kinds of record
- **Fields:** the record is a set of named fields, and each field is merged on its own (§6). Most records are this kind.
- **Append:** the record is written once and never changed, for example a finished message or an artifact version. Two devices can't edit the same one, so there is nothing to merge. A delete is still possible (§5).
- **State machine:** the record moves through fixed states, and only one device decides the outcome (§6.5).

### 3.4 Settings
Each setting key declares its scope in code: **group** (syncs) or **device** (stays local, for example window size or the loaded local model). There is no default: a test fails if a key has no declared scope, so a new setting can't start syncing, or stop syncing, by accident.

### 3.5 Who owns the tables
Each crate keeps its own tables (CLAUDE.md). `dn-sync` never reads or writes another crate's tables. Each owning crate provides an **adapter** for its collections, through a trait in `dn-sync`:
- `changed_since(rev)`: the records written since a local revision number, with their field values;
- `deleted_since(rev)`: the records deleted or purged since then;
- `apply(record)`, `trash(id)`, `purge(id)`: write a merged result.

The owning crate adds a `rev` column to each synced table, bumped by its own trigger from its own counter, in its own migration. The app and the Node register the adapters when they open the store.

### 3.6 How a local edit becomes a change
`dn-sync` doesn't need every write to call it. It finds local edits by asking the adapters what changed since the last scan, then comparing each field with the value it last recorded (a SHA-256 per field, in `sync_fields`). The fields that differ become one change.

**One rule makes this exact: scan, then apply.** Before `dn-sync` applies any incoming change, it first scans for local edits and turns them into a change, in the same write transaction. A local edit is therefore always recorded as made **before** the incoming change it never saw, so it can never silently overwrite that change (§6.2). Writes made through `apply` update the recorded hashes, so they are never sent back as local edits.

## 4. The clock

### 4.1 Change numbers and vectors
- Every device numbers its own changes **1, 2, 3, …** with no gaps (`seq`).
- Every change carries its author's **vector** at the time it was made (`deps`): for each device, the highest change from it that the author had applied.
- A device **applies a change only after everything in its `deps`** (causal order). A change that arrives early waits in the inbox (§9.1).

This is what tells "later" from "at the same time": change B comes after change A if B's `deps` include A. If neither includes the other, they were made at the same time (concurrent). Wall clocks play no part in that decision.

### 4.2 Hybrid logical clock
Each change also carries a **hybrid logical clock** (HLC) time, used:
- to break ties between concurrent writes to the same scalar field (§6.1);
- to order items from different devices for display, for example two messages written at the same time on two devices.

Its format is 64 bits: 48 bits of Unix milliseconds and a 16-bit counter. Ties are broken by the author's device id, so every device makes the same choice.
- **Sending:** `hlc = max(last_hlc + 1, now_ms << 16)`.
- **Receiving:** `last_hlc = max(last_hlc, incoming.hlc)`.

### 4.3 Clocks that are wrong
A device whose clock is far ahead would win every tie and push everyone's clock forward with it. So:
- An incoming change whose HLC time is **more than 10 minutes ahead** of the receiver's clock is **not applied**. It is kept in the inbox, and Settings › Node says "*Work phone*: its clock is 2 hours ahead. Fix its date and time to sync it."
- When the receiver's own clock catches up, the held change applies, and the changes after it follow. The receiver never moves its own clock to match.
- A clock that's behind does no harm. That device just loses ties.

## 5. Deletes and tombstones
There are two kinds of delete, as in the app today:
- **Move to trash** sets the record's trash time. That's an ordinary scalar field: it syncs, and restoring is a later write (§6.1).
- **Delete for good (purge)** writes a **tombstone**: the collection, the id, the time and the author. Every runtime then deletes the record's content and the data that depends on it (a chat's messages, artifacts and blobs no other record uses), as the app's purge does today.

**Rules:**
- **A tombstone wins.** A write to a purged record that arrives later, or was made at the same time, is dropped. Children that arrive for a purged parent are dropped too, for example a message for a deleted chat. When that drops an edit a device made at the same time, that device shows a notice saying what was dropped and where the delete came from, for example "*Weekly plan* was deleted on *Node* while this device was changing it." That notice is the one place sync reports a write it dropped, and it never drops one without it.
- **Tombstones are kept for good.** They hold no content (an id, a time and an author, about 50 bytes), and keeping them stops a device that comes back after months from bringing a purged record back.
- **Where the content goes:** it leaves every device's local state when the tombstone is applied. It leaves the sync logs once every device has acknowledged the changes that carried it (§9.2). On a Relay it is deleted when it's picked up, or at the end of its TTL (ADR-0016 §6). The "Delete for good" confirmation says this in one line.

## 6. Conflicts
A conflict needs two writes to the same field that were **concurrent** (§4.1). A write that comes after another simply replaces it.

### 6.1 Scalar fields: last write wins
For booleans, numbers, ids, model references, trash times and setting values, the write with the higher HLC wins (ties broken by device id). That's ADR-0014's "a field's last write wins". The losing value isn't kept: these are values the user picks from a list, so picking again is the fix.

### 6.2 Text fields: both versions are kept
Fields marked as text are chat titles, project names and instructions, add-on memory text, and text setting values:
- The higher HLC is shown as the current value. **The other value is kept** in `sync_conflicts`, with its author and time.
- The UI marks the field: "Changed on two devices. Keep this, keep the other, or edit." It shows both, labelled by device.
- Choosing is a normal write whose `deps` include both versions, so it ends the conflict on every device.
- More than two concurrent versions are all kept.
- **Sync never merges text** automatically. A character-level merge (a CRDT) is a possible later change for long text; it isn't needed for the fields here.

### 6.3 Messages
Messages are append records, so two devices that add to one chat at the same time both keep their messages.

**From protocol minor 10** (ADR-0007 Amendment A), a message names its parent, the message before it on its path, and the record carries `parent_id`. Messages with the same parent are versions of one turn.
- **Versions are on for a sync group only once every device in it is at minor 10** (§6.3.1, decided by the owner on 2026-12-19). Until then, every device shows a chat in `(created_at, id)` order as today (`created_at` is the author's time, carried in the record), and Edit replaces a message and what came after it, as today.
- **Two devices that add to one chat at the same time** each name the same parent. Once versions are on, their messages are two versions of that turn, not one interleaved list. Each device shows the newest by `(created_at, id)` until the person picks the other with the arrows, and the arrows say "Continued on two devices" (approved by the owner, 2026-12-19). Nothing is merged or dropped.
- **Which version a device shows** (`store_message_choice`) is local and never syncs.
- **A parent always arrives first.** A record's deps name every change its author had seen, the parent included, so a device applies the parent before the child.
- **The notice.** Once versions are on, the arrows replace the "two devices" notice. Until then the notice stays as it is.
- **A device in no sync group** has versions on from the start.

#### 6.3.1 Switching versions on
A device below minor 10 orders messages by `(created_at, id)`. It would show a new version inline after the old one's answer and give both to its model. So versions stay off until every device in the group is at minor 10, and once they're on, no device below 10 may sync again. Nothing is held back or kept on one device only.

**The group floor**
A device knows the Node's minor from the handshake, but not the other devices'. So from minor 10:
- The Node keeps `sync_member_minor (device TEXT PRIMARY KEY, minor INTEGER NOT NULL, seen_at INTEGER NOT NULL)`, the minor each member reported in its last handshake.
  - Pairing writes a new member's row at once.
  - Removing a member deletes its row.
- `SyncState` gains `minors: BTreeMap<String, u16>` and `versions_on: bool` (both `#[serde(default)]`).
- The floor is the lowest minor over the group's current members. The Node is always a member, so its own minor always counts.
  - A member the Node hasn't seen since it updated counts as below 10.
  - A Node below 10 sends neither field, so versions stay off.

**The switch-on, recorded at the Node**
- The Node switches versions on by itself when every current `sync_member_minor` row is 10 or above. It records the time in `sync_versions_on` (one row) and from then on sends `versions_on: true` in `SyncState`.
- **When the Node checks:** at every handshake, at pairing and at removal. Each check runs under the same lock or transaction as pairing and handshake admission, so no device below 10 can be admitted in between. Removing the last member below 10 runs the check in the same transaction as the removal. The insert is `INSERT OR IGNORE`, so doing it again changes nothing.
- A device turns versions on when it first sees `versions_on: true`, and remembers that locally. Until then it treats Edit as today, even if it's at minor 10. A device that's offline at the switch-on catches up at its next sync. A device that sees the flag while an Edit is open finishes that Edit as today, and uses versions from the next Edit.
- **A device reads before it sends.** At every sync it reads `versions_on` and `minors` from the Node's `SyncState` before it sends any change.
- **A device that already holds versions doesn't join a group where they're off** (owner, 2026-12-19). A device holds versions when it has a message with siblings, or a `store_message_choice` row. It refuses to pair with, or create, a group whose `versions_on` is false and whose floor is below 10. It names the device that is out of date: "Update *Work laptop*, or remove it, first." This is shown before anything is sent, so no version ever reaches a device below 10.
- **A device that never updates** keeps versions off for the whole group. The Edit menu says why and names the device: "Versions turn on once *Work laptop* is updated." It offers **Remove** there; that is the existing Remove device, with its confirmation. Removing it deletes its row, and versions switch on at the next check if every remaining member is at 10.

**After the switch-on, the group stays at 10 or later**
- The Node refuses sync and pairing for a device below minor 10, with "Update this device", as it does for a major mismatch. This covers a device that joins late, one that comes back after a long time, a restored backup and a downgrade.
- **Every exchange is checked,** not only the handshake. A session that is open at the switch-on stops at its next exchange if the peer is below 10.
- **Delivery that skips the Node.** Direct and Relay-mailbox delivery don't go through the Node's handshake. So, once versions are on, the sender checks each recipient's last known minor (`minors` from `SyncState`) before it delivers a message envelope, and holds it for a member below 10.
  - What remains: a member that downgraded and hasn't done a handshake since still looks up to date. It can receive a message envelope by direct or Relay delivery until its next handshake, which the Node refuses.
- **A restored Node.** A device that has seen `versions_on` sends `versions_on: true` in its hello.
  - The Node ORs that into `sync_versions_on` before it admits anyone else or accepts records.
  - After a restore, `sync_member_minor` starts empty, so every member counts as below 10 until the Node sees it again.
- **A false flag** only locks out devices below 10. Any member can already do that by removing them.

**When versions switch on**
- **Where a fork can exist at the switch-on.** Before the switch-on no Edit adds a version. A row with no `parent_id` takes its predecessor by `(created_at, id)` as its parent (below), so it continues the line and never starts a fork on its own. A fork exists only where a row with a stored parent and another row share that parent: two devices added to the same chat at the same time, and at least one of them was at minor 10. If both were below 10, both rows are threaded and no fork forms.
- **Such a fork becomes two versions.** Each device shows the newer one by `(created_at, id)`, and the arrows say "Continued on two devices". Before, both were shown inline with the notice.
- **A fast clock can win.** "Newest by `(created_at, id)`" uses the author's time, so a device whose clock runs ahead has its branch shown first. §4.3 refuses a change more than 10 minutes in the future, which bounds this. It's accepted: the other branch is one arrow away, and nothing is lost.
- **Every other chat reads the same before and after.** A chat where no two devices added at the same time has no fork, so the switch-on changes nothing in it.

**Rows from older devices**
A message from a peer below minor 10, like any message written before this change, has no `parent_id`.
- **Its parent is derived at read time and never stored** (ADR-0007 Amendment A, point 2): its predecessor by `(created_at, id)` among all the chat's rows, hidden versions included. That's today's order.
- **It's a pure function of the row set,** so devices with the same rows agree, whatever order the rows arrived in. Nothing about it is stored per device or synced.
- A row that arrives late can shift the threading of later rows with no `parent_id`. That's accepted; rows with a stored parent never move.
- After the switch-on, no peer below 10 can sync. An old row that still arrives late (relayed from an earlier change) is threaded by the same rule, and never starts a fork on its own.
  - Its predecessor can be a row on a hidden branch, so it attaches there and stays out of view until that branch is chosen. That's rare and affects only what's shown.
- **A stored parent that doesn't sort before its child is ignored** and derived instead, and the path walk keeps a visited set, so clock skew can't make a cycle (ADR-0007 Amendment A, points 1 and 2). The check uses only `created_at` and `id`, both carried in the record.
- **A message dated far ahead.**
  - **On apply, a deterministic clamp.** When apply first writes a message, it stores `created_at = min(created_at, hlc_ms + 10 minutes)`, where `hlc_ms` is the physical part of the HLC of the change that carried it. Both values come from the record, so every device stores the same time. Nothing is held for `created_at`, and that author's later changes aren't blocked. (§4.3 still holds a change whose HLC itself is ahead.)
  - **The author's own copy keeps its original `created_at`,** so for such a record the author and the others can order it differently. That's accepted: it happens only for a record that broke the writer's cap, and the reader rule keeps every device's tree free of cycles.
  - **Before sealing:** a device re-dates its own message if its `created_at` is past the writer's bound: the local HLC time + 10 minutes + 1 ms (ADR-0007 Amendment A, point 1). The same bound is used for both, so a reply to a parent from a clock up to 10 minutes ahead is never re-dated below that parent. This covers a message written while the device's clock was wrong.
    - Re-dating goes parent first, each message getting `min(max(now, new parent time + 1), bound)`, so a parent still sorts before its children.
    - A put-back (`add_message_after`'s `m`) is never re-dated: its time is defined by `after`.
  - **Test:** a far-future `created_at` with a sane HLC applies at once, clamped, and doesn't block that author's later changes.
- **An older device can't erase a stored parent.** Apply sets `parent_id` only when it first writes a message. A later record for it, such as a redaction or an update from a minor-9 device that carries no `parent_id`, leaves the stored value as it is. The one exception is the `add_message_after` fix-up. Test: a redaction from a minor-9 device on a message written at minor 10 keeps its `parent_id`.
- **Test:** two devices receive the same rows in different orders, a late old row among them, and end with the same shown path and the same sibling counts.
- **A delete from an older peer** never promotes a hidden version (ADR-0007 Amendment A, point 4).

**The one change to `parent_id`**
- `add_message_after` (content put back after a marker, #484, its only use today) moves the children of `after` under the new message (ADR-0007 Amendment A, point 1). A child whose parent was derived gets a stored one.
- Messages are append records, and `parent_id` is part of the record. That move is the only exception to append-immutability: it's logged as a fixed-up field (`parent_id`) on each moved child, and peers apply it.
- Any other change to `parent_id` in a record is refused.

**Protocol**
- `PROTOCOL_MINOR` goes from 9 to 10 in `transport.rs`, with `VERSIONS_MINOR = 10` and a line in the minor list.
- `MessageRow` gains `parent_id` (`#[serde(default)]`). `''` means the chat's first message; absent or null means "derive it" (a minor-9 record, or a message written before this change).
  - `''` and NULL must never be confused. No code on the path may trim, coalesce or drop an empty string: storage, record sealing, snapshot, Relay delivery.
  - A test sends a root message (`''`) and a NULL row through a record, a snapshot and a Relay delivery, and checks both arrive unchanged.
- **An older device tolerates the new field.** A minor-10 device sends `parent_id` before the switch-on too, and a minor-9 device ignores it:
  - `change.rs` denies unknown fields only on the op itself (`collection`, `id`, `value` or `fields`), not inside the record;
  - `MessageRow` doesn't deny unknown fields.
  - A test decodes a minor-10 message record (with `parent_id`, and with the `add_message_after` fix-up) as a minor-9 device would.

**Later: artifact sync.** Artifacts follow the versions: an artifact made by a hidden answer syncs like any other (§6.4). Nothing extra is needed, since nothing is held.

**Alternatives considered**
- **Hold back an edit until every device is at 10.** Versions would be on at once on the device that makes an edit. The edit and everything after it would stay on that device until every member is at minor 10, then be sent.
  - The sync side: a `sync_held_back` list skipped when records are sealed; a `VersionsReleased` request that the Node checks against every member's minor, with retries; held redactions and deletes; and the same lock-out after release.
  - *For it:* versions at once, where the person edits.
  - *Against it:* a much more complex sync path, and held edits are lost if their device is lost before release.
- **Keep versions only on the device that made them, never synced.** Other devices see an edit as today, as a replacement, so there's no protocol change. A version can't be seen on any other device, and is lost with its device.
- **The decision (owner, 2026-12-19):** versions switch on once every device is at 10. It's simpler, nothing is kept on one device only, and no device ever shows versions inline. The cost: nobody gets versions until the last device updates or is removed.

Before minor 10, and until versions are on, messages are shown in order of `(created_at, id)`, as the store orders them today. All devices then show the same order, even if it interleaves two conversations, and the chat shows a one-line notice where that happens: "Messages from two devices at the same time."

#### 6.3.1 The message tree and versions (protocol minor 10)
With message versions on, Edit keeps the old message and its answers, and the chat switches between versions with arrows (ADR-0007 Amendment A). Sync carries that as a tree of messages.

**The tree**
- Each message names the message it follows in `parent_id`. `''` marks a chat's first message. NULL means "not stored": the parent is worked out when the chat is read, as the message before it in (time, id) order. Rows written before versions keep NULL.
- A stored parent is used only if it sorts before the message; otherwise the parent is worked out as for NULL. So a bad or clamped time can't make a loop.
- Two or more messages that follow the same one are its **versions**. The newest is shown, unless this device chose another one. That choice stays on this device and is never synced.
- Hidden versions never reach a model, the search index, memory or an export. Sync, retention, purge, expiry and redaction see every message.
- A message keeps at most 20 versions. Edit refuses more, but sync doesn't count versions that arrive from other devices.

**Checks when a message arrives.** A message can't follow itself, and a parent already held here must be in the same chat. A new message that fails is skipped and counted, never an error that stops the inbox. A move (below) that names another chat than the one the message is held in is skipped the same way, and its write isn't recorded.

**Putting content back** (`add_message_after`, #484). Content put back after the marker that replaced it takes the marker's id + 1 and the marker's time, so nothing can sort between them. Messages whose stored parent was the marker now follow the put-back. That change to their `parent_id` is the only change ever made to an appended record. It syncs as a field write named `parent_id`, and the later write by (HLC, author) wins, on devices and on the Node alike. If two devices put content back after the same marker, both copies get the same id, and every device keeps the first one it gets.

**Message times stay close to the clock**
- A new message is dated at most `max(now, clock floor) + 10 minutes + 1 ms`. The clock floor is the latest HLC this device has applied. Every applied change raises it, and so does a snapshot install (each write counted no later than the snapshot's own HLC).
- When a change is applied, its messages' times are clamped to the change's HLC + 10 minutes.
- Before each scan, this device's own unsent messages dated past the bound are dated again, parent first, still within the bound. A put-back takes the new time of the message it follows.
- The Node writes no messages of its own, so the bound doesn't apply there.

**When versions turn on.** A device below minor 10 orders a chat by time only. It would show a new version right after the old one's answer and give both to its model. So versions start off in a group, and turn on only once every member is at minor 10.
- **The Node:**
  - It records the minor each member reports at every sync start, in one transaction with the switch.
  - It counts every chain member and every device on its list that isn't removed, so a device that has paired but isn't in the chain yet counts too. A member it hasn't seen counts as below 10.
  - Pairing through a Relay records the new device at 0. A Relay request can't carry a minor, because older Nodes refuse unknown fields in it.
  - It checks at every sync start, at pairing and at removal. Once every member is at 10 it switches versions on, and from then on it refuses any device below 10 ("update Almend on this device").
- **Devices:**
  - A device reads `SyncState.versions_on` before it sends anything. If it's on, the device turns versions on and remembers it. If it's off, the device turns versions off, but only if it holds no versions.
  - A device that already holds versions sends nothing and names the member to update or remove ("Update *Work laptop*, or remove it, first."). A Node below minor 10 sends no minors, so it is the member named.
  - With no Node paired, versions are on.
- **A restored Node:** a device that has seen versions on sends `SyncStart.versions_on`. The Node accepts that claim only from a device at minor 10, and never while a member is recorded below 10. A Node restored from a backup has no minors recorded yet, so the claim is accepted, and a device below 10 is refused at its next sync.

**What devices keep for the chat**
- Every member's minor from the Node's `SyncState.minors`, so a chat with versions off can say which device to update.
- **Forks made on two devices at the same time:** when two devices continue the same message without knowing of each other's message, each device notes the fork as it applies the other's message. That is the case when the other device's change doesn't include the message already held here (by its `deps`), or when that message is this device's own and not sent yet. A version made after seeing the other one, such as an edit, isn't a fork.
- The chat marks such versions "Continued on two devices" and names the devices. The marker is only a hint, since a member chooses its own `deps`.
- Leaving the group clears both.

### 6.4 Artifact versions
Today a version is numbered `n` inside its artifact, so two devices that each add a version would both create the same `n`. Before artifacts sync, `dn-artifacts` needs a migration:
- each version gets its own UUIDv7 id and names its parent version by id;
- `n` becomes a display number, worked out from (HLC, id).

Two versions with the same parent are then a **fork**. The artifact panel shows "Edited on two devices", both versions are kept, and the user picks which one carries on. That migration belongs to the crate's owner and is listed in §12.

### 6.5 Approvals
A held approval (ADR-0013, ADR-0014 §6) is a state machine: `held` → `answered` → `ran` or `failed`, or `held` → `dismissed`, or `held` → `expired`.
- **Any device can write an answer.** The answer is signed by the device that gave it (ADR-0014 action 7) and names the call and a SHA-256 of its exact arguments.
- **Only the runtime that runs the job writes the outcome.** That's the Node when one is paired (ADR-0013 §3: one scheduler at a time). It checks the answer's signature against the group's current members, checks that the arguments' hash matches, and uses the first valid answer it receives.
- **A second answer is never applied.** If the phone approves and the desktop denies at the same time, the outcome names the answer that was used and the device that gave it, and the other device shows "Already answered on *Work phone*: approved."
- **An answer applies once,** to that call. A replayed answer names a call that's no longer `held`, so it does nothing.
- **Expiry is a refusal** (ADR-0014 §6). The Node writes `expired, not run`.

## 7. Envelopes and encryption

### 7.1 What a change looks like
```text
Change {
  v: 1,                    // format version
  group: GroupId,          // 16 random bytes
  epoch: u32,              // group key it is sealed with
  author: DeviceId,
  seq: u64,
  deps: { DeviceId: u64 },
  hlc: u64,
  ops: [ Put { collection, id, fields: { name: value } }
       | Append { collection, id, value }
       | Purge { collection, id } ]
}
```
- It's serialised as JSON (serde_json, already a dependency).
- **The signature covers the exact bytes,** which are never re-serialised. So no canonical encoding is needed.
- Field values are JSON. Blobs travel separately (§10.3).

### 7.2 Sign, then seal
1. The author signs the change bytes with its **Ed25519** device key.
2. It seals `signature ‖ change` with the group key of the change's epoch:
   - a random 32-byte salt;
   - `HKDF-SHA256(group_key, salt, "dn-sync v1 envelope")` gives a 32-byte key and a 12-byte nonce, used once;
   - **AES-256-GCM**, with `"dn-sync v1" ‖ group ‖ epoch` as associated data.
3. The envelope is `v ‖ group ‖ epoch ‖ salt ‖ ciphertext`. **Outside the seal, only the group and the epoch show.** The author, change number and contents don't.

**The receiver** opens the seal, then checks the signature against the author's key **as the group's membership stood at that epoch** (§8), then checks `group`, `epoch` and `seq`. Any failure refuses the envelope, and the device list counts refusals per sender.

**Why both, over a TLS link that's already private:**
- The same sealed bytes go to a peer, to a Relay mailbox or into the log, so one format covers every route.
- Any device can pass on another device's envelope without being able to forge it.

### 7.3 Crypto and dependencies
- **`aws-lc-rs` is already built into the app** for rustls. It provides Ed25519, X25519, AES-256-GCM, HKDF-SHA256, SHA-256 and a system random number generator. Using it directly adds no new code to the build, but it becomes a **direct dependency**. That needs the lead's approval and a `docs/dependencies.md` row, in the first PR that uses it.
- **Key wrapping to one device** (§8.3) uses **HPKE** (RFC 9180, base mode: X25519, HKDF-SHA256, AES-256-GCM), the suite ADR-0016 already names. `aws-lc-rs` has no HPKE API, and sync won't hand-roll one. The candidate is the `hpke` crate, to be approved with the Relay client, which needs it anyway.
- No other crypto. No new crypto designs: everything above is a standard building block.

## 8. The group, its key and rotation

### 8.1 One Node per group
A group always has exactly one Node. **The Node orders membership changes.** A desktop app with no Node paired syncs nothing, which matches ADR-0014: the app works fully without a Node. A group without a Node (for example a desktop and a phone only) would need a different way to order removals. It's left out of this note (§13).

### 8.2 Membership
The membership is a **hash-chained list of signed events**. Each event names the hash of the one before it, and the Node signs every event:

| Event | Holds |
|---|---|
| `Create` | the group id, the Node's public keys, epoch 0 |
| `Add` | the device's Ed25519 and X25519 public keys, its name and kind, and which device approved the pairing |
| `Remove` | the device, who asked for the removal, and the **last change from it that is accepted** (its `seq` in the Node's vector at that moment) |
| `Rotate` | the new epoch, and the new group key wrapped to each remaining device (§8.3) |
| `Rename` | a device's display name |
| `Handover` | the old Node gives the role to a desktop that agreed: the new Node's keys, the holder, both signatures, the group's keys wrapped to the new Node (ADR-0025 §3). The next entry is the new Node's `Rotate` |
| `Takeover` | a desktop takes the role when the old Node is gone, or recovers it from a phone: exactly two removals (the old Node and its holder), a rotation, the signed claim, approval, stops or recovery messages (ADR-0025 §3, §4.2, §4.7). Signed by the new Node |
| `SetRecovery` | replaces or revokes the recovery code's public key, with the old code's signature or the confirmed 72-hour wait (ADR-0025 §3) |

- **Every entry carries the Node's term** (chain version 2; `Create` is term 0). A `Handover` or `Takeover` raises it by one and names the new Node, which signs every later entry. A device checks an entry against the Node of its term, never a lower one, and a Node identity serves one term only. `Create` also names the `holder` (the computer that holds the role, or `null`) and the `recovery_key` (the public key of the recovery code, or `null`). Version 1 entries are read as term 0.
- **A `Takeover` is accepted only on the head it names** (`based_on` is the entry before it). Entries are never discarded to resolve a fork, so a stale claim can't bring back a removed device. Whether a takeover has waited long enough is each device's own first-seen check, made before it appends the entry (`dn_sync::node_kinds`).
- **Every device keeps the whole chain** and checks each event's signature and its link to the event before. A fork in the chain, meaning two events naming the same previous event, can only come from a compromised Node key. The device stops syncing and says so.
- **A removal can be asked for from any paired device** (ADR-0014 §2). The request is signed and goes to the Node, directly or through the Node's mailbox. Once the Node has written `Remove`, **every device refuses that device's changes after its last accepted `seq`, and the Node refuses its connections.** The device that asked **holds** the removed device's new changes in its inbox at once, without waiting for the Node. Once `Remove` arrives, it applies those up to the last accepted `seq` and drops the rest. It never refuses on its own, because another device might accept the same changes, and the two devices would then differ for good.
- Changes from the removed device up to its last accepted `seq` stay, so nothing already synced is undone.

### 8.3 The group key
- **It's created by the Node** at `Create`: 32 random bytes. It's kept in each device's secret store (`dn-secrets`), never in SQLite and never in logs.
- **A new device gets the current key** in the pairing exchange, wrapped to its X25519 key with HPKE, once the check phrase is confirmed (ADR-0014 §2).
- **Rotation happens on every removal,** and when the user asks ("Rotate keys" in Settings › Node):
  1. The Node makes a new key for epoch `e + 1`.
  2. It wraps that key to each remaining device and writes `Rotate`.
  3. Devices seal new changes with `e + 1` as soon as they've applied `Rotate`, and never seal with `e` again.
  4. Envelopes sealed with `e` are still accepted from authors who are still members (they may have been in flight), but never from the removed device beyond its last accepted `seq`.
- **Old keys** are kept until the log holds no envelope sealed with them (§9.2), then deleted from the secret store.
- **The cost is a short window:** a change sealed with `e` by a device that hadn't seen `Rotate` yet could be read by the removed device, but only if that device can still fetch it. It can't, because the Node refuses it and the mailboxes are rotated (§10.2). The threat model (§11) lists this.

### 8.4 If the secret store can't be read
Without the group key, sync can't run. The device shows the same keychain message as Settings › Models (#200) and stops syncing. It never falls back to a key kept anywhere else.

## 9. Applying, acknowledging and compacting

### 9.1 The inbox
An incoming envelope is checked (§7.2) and stored in `sync_inbox` before it's acknowledged to a Relay or a peer, so a crash loses nothing. It's applied once its `deps` are met (§4.1). The device list shows what's waiting, for example "Waiting for 3 changes from *Node*." A change that waits because of a wrong clock (§4.3) or a removal (§8.2) says why.

### 9.2 Acknowledging and compacting the log
- Each device publishes its **vector** as a small scalar record (`sync_vector`, one per device), so every device knows what the others have applied.
- An envelope can leave the log once **every current member** has applied it. The log then keeps only `(author, seq, SHA-256 of the signed change)`, so later duplicates are still recognised, however they were sealed.
- **A device that hasn't been seen for 90 days** stops holding the log back. The device list says "*Old laptop* hasn't synced for 90 days. It will need a full copy when it's back." When it comes back:
  1. it gets a **snapshot** (§9.4);
  2. it sends its own changes that nobody has yet;
  3. those merge by the usual rules.

### 9.3 Replays and duplicates
- A change is identified by **(author, seq)**. If it was already applied, a second copy is ignored. That makes every route safe to repeat, and an old envelope sent again does nothing.
- The signed bytes include the group, the epoch and the change number, so an envelope can't be replayed into another group or under another number.
- **Two different signed changes with the same (author, seq)** mean the author's key was used to sign two histories (equivocation). Changes are compared by the SHA-256 of their signed bytes, never by the envelope: a member that re-seals another device's change can't make it look like a conflict. A device that already applied one copy keeps it. The other copy is refused everywhere, and the conflicting pair is passed on to the other devices as evidence. Which copy wins is decided by the Node: it names the copy in its vector, and devices that applied the other one undo it from the snapshot (§9.4). That device is marked "sent conflicting changes" in the device list, its later changes are held, and the user is offered **Remove device**.

### 9.4 Snapshots
- A new device, or one past the 90-day line, starts from a **snapshot**: the current state of every synced record, the tombstones, the membership chain and the sender's vector.
- It's sent only over the paired channel (ADR-0014 §2), never through a Relay, because it's large and it's the whole data set.
- **How it's built and installed (#294):**
  - The Node applies every change it keeps, so it holds the records too, sealed at rest (§9.5). Every snapshot is of its applied state, with the write behind each field, the open text conflicts, the tombstones, its vector and its clock.
  - It is sealed with the group key under its own label, so it can never be opened as an envelope.
  - A device first records and pushes all its own changes, and the Node applies them, so the snapshot covers everything the device has. Installing it is then a replace, in one transaction.
  - If the snapshot doesn't cover the device (a local edit since the push, or a change the Node hasn't applied yet), it is refused before anything is written, and the next round tries again.
- **Where the log starts:** each round says what the device has applied. The Node drops envelopes that every current member has applied, and so has the Node, then tells the device where its log now starts. A device missing a change below that point gets the snapshot.
- A snapshot is signed by the device that sends it, usually the Node. Records in it are accepted on that device's signature. That's the one place a device vouches for others' data. It's limited to devices that are already members, at pairing or on their return.

### 9.5 The Node's records at rest
The Node applies changes so it can send snapshots (§9.4), and it keeps what it applies **sealed** (`dn_sync::at_rest`), never in dn-store's readable tables:
- **Records:** one row per record in `sync_node_records`. The fields are JSON, sealed with AES-256-GCM under the **records key**, with a random nonce. The associated data is `"dn-sync v1 at rest" ‖ key number ‖ "record" ‖ collection ‖ id ‖ the record's writes in `sync_fields` (field, author, change number, HLC)`. A row moved to another record doesn't open, and neither does an older copy of a row or a purged one put back, unless the bookkeeping is rolled back with it, which amounts to rolling back the whole database.
- **Conflicts:** the version not shown (§6.2) is sealed the same way, bound to its record, field, author, change number and HLC.
- **Field hashes** in `sync_fields` are HMAC-SHA256 under a key derived from the records key, so a hash can't confirm a guess. The Node never scans local edits, so it never compares them; devices keep plain hashes.
- **The records key** is 32 random bytes in the Node's secret store (`device/records.<n>`). It's separate from the group keys, which a removed device still knows. A missing key is an error at start; a new one is never made in its place.
- **Readable metadata:** ids, collections, a message's chat (`parent`, to purge children), sealed sizes, and the bookkeeping in the other `sync_*` tables.
- **Rotation** (`dn node rotate-records-key`): key `n + 1` seals new writes at once; older rows are re-sealed in batches, one transaction each; when none is left, every older key is deleted from the store (so a run that stopped before deleting is completed by the next) and the database is vacuumed and its WAL truncated.
- Devices keep their data in dn-store's tables as before; protecting a device's disk is the operating system's job.

## 10. Routes: direct, and Relay mailboxes

### 10.1 Direct
When two devices are connected over the paired channel:
1. They exchange their vectors.
2. Each sends the envelopes the other is missing, from its log, including other authors' envelopes.
3. If the other side is behind what has been compacted, it gets a snapshot instead (§9.4).

While they stay connected, new changes go straight away. The desktop app keeps its connection to the Node open while it runs (ADR-0014 §4).

**Requests that aren't sync (protocol minor 2).** The same channel carries a Node's add-on list (`AddonsRequest` → `Addons`) and a desktop's signed consent for one add-on (`AddonConsent` → `AddonConsentApplied` or `AddonConsentRefused`, ADR-0014 §6a). They're requests with an answer, not synced records: nothing about them goes into the sync log. A device sends them only to a Node at minor 2 or later; to an older one it sends nothing and says to update it. From minor 2, a peer that gets a message it can't read answers `Refused` with its own protocol version and keeps the channel open.

### 10.2 Relay mailboxes (ADR-0016 §4.3)
- **Each device has one restricted sync mailbox** on the Relay the user chose, or none. Its id and the Relay's address are part of the device's `Add` event, so every member knows where to deliver.
- **Each device grants delivery** to every other member's signing key (ADR-0016 §1). Grants are short-lived (30 days) and renewed as devices sync.
- **When to deliver:** after a change, a device delivers its envelope to the mailbox of **every member it isn't connected to directly**. A group has a handful of devices, so the cost is small. Duplicates are expected and ignored (§9.3).
- **Fetching:** a device fetches its mailbox when it starts, when it reconnects to the network, and over a long-poll while it runs. It acknowledges each message once it's in the inbox (§9.1), and the Relay deletes it then.
- **On removal,** every remaining device **rotates its mailbox:** it closes the old one, makes a new one and issues new grants to the remaining members. The removed device's grants die with the old mailbox, so it can't fill the new ones. The new mailbox ids go to members in a signed record. The same record carries the sender's call-mailbox descriptor and a fresh grant for each member (ADR-0016 Amendment C2.3).
- **Size:**
  - Envelopes are padded to the buckets 1, 4, 16, 64 and 256 KiB, and 1 MiB (ADR-0016 §3).
  - A change bigger than 1 MiB, after padding, is split into chunks (§10.3).
  - The mailbox's caps (ADR-0016 §5) are shown to the owner, and a full mailbox is reported, never ignored.
- **TTL:** a device that was offline longer than the mailbox's TTL misses messages. It notices the gap in `seq` (§9.1) and catches up directly from the Node. **The Relay is never the only copy** (ADR-0016 §4.3).
- **Without a Relay,** devices sync only when they reach each other directly, and Settings › Node says so (ADR-0014 §4).

### 10.3 Blobs
- Project files and other large content travel as **blobs**, addressed by SHA-256 and sealed like envelopes, in chunks of at most 1 MiB.
- A record names its blob by hash, and the receiver checks the hash before it uses the blob.
- Through a Relay, blobs go up to **64 MiB**. Bigger ones wait for a direct connection, and the file shows "Waiting to sync directly."
- A blob no record uses any more is deleted, like the app's purge.

### 10.4 Pairing through the Relay (ADR-0014 §4a, #304)
For a Node that shares no network with the device, such as one on a rented server. Code: `dn-sync/src/relay_pair.rs`.

- **The link** is version 2. Besides the Node's keys, the code and the expiry, it carries:
  - the Relay's `https` URL (`r`);
  - an **open, one-message pairing mailbox** (`m`), owned by a fresh key for this offer;
  - the direct address (`a`) only if there is one.

  An older app says "update this app".
- **The request:**
  - The device makes its own one-message **reply mailbox**, with a fresh key.
  - It sends its keys, name, kind, the reply mailbox and the proof.
  - The request is **signed** with its Ed25519 key, in place of TLS's proof that it holds the key.
  - It's padded to 4 KiB, then **sealed** with HPKE to the Node's X25519 key from the link, with the pairing mailbox in `info` and as associated data.
- **The proof** is the direct route's HMAC. The TLS channel binding is replaced by a hash of a Relay-only label, the Node's keys and the pairing mailbox. So a proof made for one route or mailbox never checks on another.
- **The Node:**
  - It opens the request and checks the signature, the device list (refusing already-paired and removed keys) and the proof.
  - It shows the check numbers.
  - The first message closes the mailbox and the offer, whether it checks or not.
- **The answer:**
  - The Node signs it, pads and seals it to the device, names the hash of the request, and delivers it to the reply mailbox.
  - On yes, the device is added first.
  - The device believes "accepted" only under the Node's key from the link.
- **The Relay** is behind the `PairingRelay` trait. The HTTP client comes with the Relay client (#315).

## 11. Threat model notes
This extends ADR-0014 action 10. A full Node threat model is its own document, `docs/security/node.md`.

| Threat | What protects against it | Test |
|---|---|---|
| Someone on the network, or a proxy, reads or changes sync traffic | Paired TLS with pinned keys (ADR-0014 §2), plus sealed and signed envelopes | Tampered envelope refused; envelope from a non-member refused |
| The Relay operator reads changes | Sealed with the group key; the author and contents are inside the seal | Envelope bytes hold no plaintext (checked in tests on known plaintext) |
| An old envelope is sent again (replay) | (author, seq) dedupe; the group and the number are signed | Replay is a no-op; replay into another group refused |
| A removed (stolen) device keeps sending | `Remove` names its last accepted `seq`; the Node refuses its connections; mailboxes rotate | Its later changes refused, through any route |
| A removed device reads new changes | Group key rotated; it can't fetch from the new mailboxes or the Node | New epoch can't be opened with the old key |
| A member signs two histories | Equivocation detected; the Node's copy wins everywhere (§9.3) | Second copy refused, devices converge on the Node's, and the device is flagged |
| The device that asked for a removal and the others disagree | The asking device holds, never refuses, until `Remove` arrives (§8.2) | Removal asked offline: every device ends with the same changes |
| A device's clock is far off | The 10-minute limit; the change is held, and the device is named (§4.3). A message's own `created_at` is capped by its writer, re-dated before sealing if it's still ahead, and clamped on apply to the change's HLC + 10 minutes (§6.3.1) | Change from the future held, then applied once the clock allows. A clock set far ahead and then corrected leaves the device's HLC ahead, so its later changes stay held on the others under §4.3, with the notice naming the device. The way out today is to remove the device and pair it again. A reset rule for §4.3 is a follow-up (#1202) |
| A purge leaves content behind | Tombstones win; the log is compacted once all have applied; Relay TTL | Content gone from state and logs after acknowledgements |
| Sync drops an edit without saying so | Text conflicts keep both versions; dropped writes to purged records show a notice | Concurrent text edit keeps both; notice on a dropped edit |
| Forged or replayed approval answer | Signed answer, checked against members; arguments hash; applies once (§6.5) | Forged answer refused; second answer not applied |
| Someone copies the Node's database or a backup of it | Records and conflict text sealed under the records key, kept in the secret store; keyed field hashes (§9.5) | No known plaintext in the database file or its WAL; a moved, older or purged row doesn't open; a missing key stops the start |
| The Node's key is stolen | Out of scope, like root on the Node (ADR-0014 §7). A fork in the membership chain is detected | Forked chain stops sync |

## 12. Changes needed in other crates (each by its owner, with tests)
- **`dn-core`:** a device identity type and a signed approval answer. ADR-0014 is the reference (its "Consequences" section names both).
- **`dn-store`, `dn-artifacts`, the app's settings and skills tables:**
  - a `rev` column and trigger on each synced table;
  - an adapter (§3.5);
  - for `dn-artifacts`, version ids and parents (§6.4).
- **`dn-secrets`:** ids for the group key per epoch; the server stores come from ADR-0014 action 5.
- **The app:**
  - Settings › Node, with the device list, its waiting and refused counts, and the clock and conflict messages;
  - the conflict UI for text fields and forked artifacts.

  These are designed in the design system first, for the owner's review.

## 13. Open questions for review
1. **A group with no Node** (a desktop and a phone only). This note requires a Node, because it orders removals. Is that fine for now?
2. **The 90-day line** for a device that's been away (§9.2), and the **10-minute clock limit** (§4.3). Are these the right numbers?
3. **The 64 MiB limit** for blobs through a Relay (§10.3), against the 256 MiB restricted mailbox cap.
4. **Message order across devices** (§6.3): decided. Until versions are on, messages are shown by `(created_at, id)` with a notice; after, concurrent adds are two versions (owner, 2026-12-19).

## 14. Implementation order for `dn-sync`
Each step is its own PR with tests, after pairing and the paired transport land:
1. **HLC, vectors, change format, sign and seal, the inbox.**
   - Tests: convergence of three replicas over many random orderings (seeded, no new test dependency);
   - replay; tampering; a change from the future.
2. **Membership chain, removal and rotation.**
   - Tests: a revoked device's changes are refused through every route;
   - a forked chain; old-epoch envelopes in flight.
3. **Adapters, scan-then-apply, conflicts and tombstones** for chats, messages and projects, then artifacts once §6.4 lands.
4. **Direct route and snapshots.**
5. **Relay route:** mailboxes, grants, padding, chunking, rotation on removal, catch-up after TTL.
6. **Blobs.**
7. **Approvals** (with ADR-0014 action 7).
