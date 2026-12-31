# ADR-0027: Storage housekeeping and retention limits: what grows, what trims it, and what must never be trimmed

**Status:** Accepted by the project owner on 2026-12-14, with every default as written. Nothing here is built yet, and no code changes with this document. · **Date:** 2026-12-15 · **Deciders:** project owner, lead · **Relates to:** ADR-0014 (the Node), ADR-0016 (the Relay), ADR-0022 (data origin and retention), ADR-0026 (voice)

## Context

Almend keeps chats, tool results, search indexes, sync history and models on the person's own computer, and on the Node they run. Today almost all of it grows until the person deletes a chat or chooses **Delete all local data**. The code has a few timers that remove things (the origin-retention sweep, sync log compaction, the Relay's purge, some small caches), but no size limits for most tables, no way to see where the space went, no way to shrink the database file after deleting, and no log file. On a Node, which runs for months without anyone looking, that is the part most likely to fill a disk.

This ADR lists what grows (from `main`), proposes a keep rule for each, and sets the rules no trimming may break. It decides nothing about screens: the Storage section in §6 is described, and its design goes through the design system later.

### What was measured

On the maintainer's Mac, the only large store is the models folder (about 58 GB: ten models, plus one unfinished 14 GB download left as a `.part` file). The older folder from before the rename still holds one 1.9 GB model. The webview cache is 12 MB. No chat database or Node database exists on that machine, so there are no real sizes for the tables below; the growth notes come from reading the code, and the first build of §6 should record real sizes from long-lived installs before the defaults in §8 are fixed. Models aside, nothing on the machine was over 15 MB.

## 1. What grows today

"Trim today" is what exists on `main`. Items marked *to check* were not traced to the end.

### 1.1 Chat database (desktop; the Node uses the same crates)

| Store | Written by | Trim today | Growth |
|---|---|---|---|
| Chats, messages, tombstones | each message | Person deletes a chat (soft delete, purged at next start); the origin sweep redacts ruled rows to a marker | per message, unbounded |
| Chat change log (`store_sync_log`) | triggers on every insert, update and delete, plus once more when streaming ends | none found beyond wipe and snapshot install (*to check*) | per message write, unbounded |
| Summaries | chat summarising | with the chat (*to check*) | per summarised chat |
| Tool ledger (`tool_ledger_runs`) | each tool call | with the chat; the origin sweep | per tool call, unbounded |
| Activity list (`tool_activity`) | each tool call, reads included; with "Keep full text" on, its result too (up to 64 KB a row, 200 MB of result text in all) | 90 days; with the chat; "Delete activity"; the result text when "Keep full text" goes off; past the 200 MB the oldest results lose their text first | per tool call, bounded by the 90 days; result text bounded by the 200 MB |
| Full tool results (`tool_result_full`) | each large tool result, up to 2 MB a row | with the chat; the origin sweep | unbounded in total |
| Run records (`app_runs`) | each model run | with the chat | per run, unbounded |
| Projects and project files | person adds files | person deletes; limits of 100 files and 50 MiB a file | per project, capped per project |
| Chat files, profile, skills | person | with the chat | small |
| Search index (chunks, text index, embeddings) | indexing a file or chat | with the source; **Delete all** | per indexed file; the text is stored twice (chunks and the text index) plus vectors |
| Memory (items, versions, sources, uses, entities, links) | memory writes and extraction | person deletes, per chat, **Delete all** | per write; versions grow per edit; no cap |
| Artifacts and versions | each artifact edit | caps: 100 artifacts a chat, 200 versions each, 2 MiB a version; versions are append-only by design | bounded per chat, large in the worst case |
| Artifact storage | artifacts that save data | 5 MiB per artifact; with the artifact | capped |
| Held approvals | background jobs | per approval, per add-on; no age limit | slow |
| Background jobs and runs (`jobs_*`) | schedules | per add-on; usage rows older than 30 days are dropped; **the run history has no cap** | per scheduled run, unbounded |
| Add-on tables (consent, receipts, state) | add-ons | per add-on removal | small |

### 1.2 Sync

| Store | Trim today | Growth |
|---|---|---|
| Change envelopes (`sync_envelopes`, `sync_outbox`) | compaction drops what every current member has acknowledged; a member gone 90 days stops holding the log back | bounded, but one offline device holds it for up to 90 days |
| Inbox | removed when applied, and by snapshots | transient |
| Seen hashes (`sync_seen`) | **none**; compaction keeps each change's hash on purpose | one row per change ever seen, unbounded |
| Purged-record markers (`sync_purged`) | **none**, wipe only | one per purged record, unbounded |
| Notices (`sync_notices`) | **none** found | per notice |
| Snapshot | replaced by the newest; up to 512 MiB | grows with the data |
| Synced fields and conflicts | on purge; conflicts on snapshot install | per synced field |
| Node's encrypted records (`sync_node_records`) | on purge | per synced record |
| Call and signature replay tables | pruned as they fill | bounded |

### 1.3 Files

| Store | Trim today |
|---|---|
| Models folder | **Remove** on a model (with Undo); **Delete all**. A cancelled download leaves a `.part` file so it can resume; no sweep of old ones was found (*to check*). One such file is 14 GB on the maintainer's Mac. |
| Speech models (`speech/` in the models folder) | removable; recordings are never kept |
| Hugging Face cache (`~/.cache/huggingface`) | the app reads it and never trims it; it deletes a model's files only when the person chooses "Delete the file too" for that model and confirms (rule 10) |
| Sandbox run folders | removed when the run ends; a sweep exists for leftovers after a crash, but a call from the running app was not found (*to check*) |
| Chat and project file copies | with the chat or project; **Delete all** |
| Prompt cache | in memory only; nothing is written to disk (#611 is about memory) |
| Exports, temporary files, crash dumps | none are written by the app today |
| The Node's backups | none; the Node makes no copy of its database |
| Relay database | purged on a timer: messages on acknowledgement or expiry, idle mailboxes, closed mailboxes after 30 days; the "never reuse an id" markers stay on purpose |

### 1.4 The log

Logs go to standard error and are not kept. The desktop writes one line per finished model run (counts and timings, no content). ADR-0014 §8 says Node logs are "rotated and size-capped", and ADR-0016 §6 says Relay logs keep counts and errors for 14 days; no file logger exists yet for either. They work today only because a service manager may capture the output.

### 1.5 The phone app

One small database (`almend-phone.db`, complete file protection; a database the earlier build named `demios-phone.db` is renamed on first start) with pairing and Node link state; keys are in the Keychain. It holds no chats or models, and has no growth worth limiting.

### 1.6 The database file never shrinks

The store turns on `secure_delete` (deleted text is overwritten; set in `dn-store`) and the write-ahead log, and runs `VACUUM` only after **Delete all** and after a records-key rotation. `secure_delete` zeroes freed pages but does not return them to the system, so after deleting a large chat the file stays the same size. No `auto_vacuum` or `journal_size_limit` is set today; both are proposed in §6.

## 2. Rules that no trimming may break

These come first; every keep rule below gives way to them.

1. **ADR-0022 holds.** Content from Gmail, Calendar and Outlook (and anything derived from it) is kept at most 30 days, goes at once when access ends, and is removed on every device and the Node. Expiry removes content, not history: a chat message becomes a marker that keeps its place, its time and the checked origin id that lets the person search again; chats are never deleted whole for expiry. Trimming must never keep a copy that expiry would remove, and must never remove those markers.
2. **Sync history is trimmed only when no one still needs it.** A change is dropped only when every current device and the Node has it. The one exception is a member that has been gone past the stale limit: its hold on the history is released, the device is told the next time it connects, and it must re-sync from the snapshot (and loses unsent changes older than the horizon). Apart from that, the Node never trims a record a paired device hasn't received.
3. **A member holds the snapshot before the Node trims its markers.** The Node trims `sync_seen` and `sync_purged` markers only past the horizon in §7, and only for markers a snapshot that every current member has installed already carries (the snapshot holds the purge state). After the horizon, a returning device's older changes and tombstones are rejected, not re-applied.
4. **Deletions and redactions survive trimming.** Purge markers, tombstones and the origin-revocation records stay until every member has them and then a safety margin more. Trimming `sync_purged`, `sync_seen` or the Node's records must never let removed data return or be accepted again.
5. **Relay mailbox ids are never reused** (ADR-0016), so the Relay's "never recreate" markers stay.
6. **Artifact versions are history.** Versions are only removed with their artifact, or by a rule the person can see and undo (§4). A version a person restored from or pinned is never removed by age.
7. **A lapsed licence deletes nothing** (ADR-0014 §9a). No trimming rule may depend on licence state.
8. **Delete all means all.** Anything this ADR adds (the log file, cleared-space bookkeeping, a trim journal) is covered by **Delete all local data** and by the Node's delete-all.
9. **No content in logs, diagnostics or crash files** (ADR-0022 §5), and no secret anywhere but the keychain.
10. **The person's own files are theirs.** A models folder they chose, and the Hugging Face cache, are never trimmed by Almend. The one deletion in the cache is a single model's own files, on that model's bin: "Stop using in Almend" is the main choice and leaves the file; "Delete the file too" is a second choice with its own confirmation that names the folder, the size, and that other programs using the cache lose the model. It deletes only that model's files (a file another model in the cache uses stays), never follows a path out of the cache, and refuses with nothing deleted when anything about the files is unexpected.
11. **Nothing is trimmed silently.** Anything an automatic rule removes that the person might want is announced once (what and how much), and where it makes sense can be undone for a short time; the exception is data that only exists to be thrown away (stale partial files, leftover temporary folders).

## 3. Keep rules, by store

Who trims: **Sweep** is an automatic job at start and then every hour or day; **Person** is a button or a delete; **Never** means the store is not trimmed. Defaults are in §8.

| Store | Keep rule | Who trims | Must never be trimmed |
|---|---|---|---|
| Chats and messages | kept until the person deletes them | Person | anything inside an expiring origin's window (rule 1) |
| Chat change log | rows already carried by a snapshot every member holds | Sweep, with compaction | rows not yet acknowledged |
| Tool ledger | keep the newest N per chat and everything from the last D days; older rows keep their summary line but lose the stored arguments | Sweep | rows of a held or running approval; the record that a tool changed something and was approved |
| Activity list (`tool_activity`) | 90 days (owner decision), then the row goes; no per-chat cap; stored result text (only with "Keep full text" on, 64 KB a row) is capped at 200 MB in all, oldest text dropped first | Sweep at start and hourly; Person ("Delete activity"); with the chat | none (it is a read-only record; "Delete all" and a deleted chat remove it) |
| Full tool results | after D days, the stored result is replaced with its size and a "removed to save space" marker | Sweep | results in a chat the person pinned; results not yet shown |
| Run records | after D days, drop the large context field and keep the row (model, time, counts) | Sweep | the row itself while its chat exists |
| Summaries | follow the chat | Sweep with the chat | a summary the chat still needs |
| Search index | rebuilt from sources; drop the index of a source that no longer exists; a **Rebuild** button | Person, Sweep for orphans | the index of sources that exist |
| Memory versions and uses | keep the last N versions of an item; use records older than D days are dropped | Sweep | the current version; the "forgotten" markers |
| Artifact versions | keep every version until the artifact has more than the cap; beyond the cap the person is asked, never trimmed silently | Person | the first and last version, restored or pinned versions |
| Background job runs | keep the newest N runs per job and the last D days | Sweep | a run with an unanswered question or held approval |
| Held approvals | answered ones older than D days | Sweep | pending ones |
| Seen hashes, purge markers, notices | see §7 (Node and sync) | Sweep, with care | rules 3 and 4 |
| Tombstones and purge markers | kept until every member has them, plus a margin of 30 days | Sweep | a marker some member has not yet received |
| Activity list | the owner-approved 90 days (not built yet); sweeps never keep an entry longer or remove one sooner than that rule says | Sweep, once built | entries inside the 90 days |
| Keychain entries | a key is removed only when no store, sync member or paired Node still needs it (an orphan clean-up, #909, proposed) | Person, after a check | any key a store or member still uses |
| Sync snapshot | one, the newest | Sweep | the newest |
| Partial downloads | a `.part` file with no download in progress, older than D days | Sweep, announced | the file of a download in progress or paused by the person |
| Models | kept until removed | Person (**Remove**, **Delete all**) | rule 10 |
| Sandbox run folders | removed at the end of each run; leftovers swept at start | Sweep | a running folder |
| The log file | see §5 | Sweep | nothing sensitive is in it |
| Node backups | see §7 | Sweep | the newest good one |

## 4. A Storage section in Settings (description only)

A **Storage** page, under General, that answers "where did my space go?" without opening files:

- **A bar and a table** with the space used by: chats and messages; tool results and history; search index; memory; artifacts; project and chat files; models (with one row per model and its size); speech models; sync history; the log. It shows the data folder and the free space on that disk.
- **A clear button where one is safe**, each saying what it removes and what it keeps, and each with Undo for ten seconds when it can be undone: *Clear old tool results*, *Clear old run history*, *Delete unfinished downloads*, *Rebuild the search index*, *Clear the log*. It never offers a button that deletes chats; that stays on the chat itself.
- **Shrink the database file**, which runs the space reclaim in §6, says how much it expects to free, and warns it can take a while on a big database.
- **A low-disk warning.** When the free space on the data folder's disk falls under the larger of 5 GB or 5% of the disk, a message says so, names the three largest parts, and offers the matching buttons. Downloading a model that would leave less than that is refused with the reason (today it only checks that the model fits in memory). The warning appears once per launch and in the page, never as a pop-up over a chat.
- **The same numbers on a Node**, through `dn node status` and `dn storage` (a command that prints the table and runs the clear actions), because a Node has no screen.

The layout, wording and controls go through the design system before anything is built.

## 5. A rotating local log file

- **What goes in it:** the lines the app already writes (start-up, model run summaries with counts and timings, errors, sync and sandbox events). Never message text, file names or paths from the person's folders, tool arguments or results, keys, tokens, `Authorization` headers, URLs with a query string, hosts a person typed, or anything from an origin with a rule. Panic messages and backtraces are scrubbed (paths and values removed) before they are written. Audio buffers stay as ADR-0026 §4.2 says: in memory until turned into text, never written to disk, and the log holds durations and counts only. A test writes known canary text into every kind of content and fails if it appears in a log line.
- **Where:** the system's usual log folder (`~/Library/Logs/Almend` on macOS, the state folder on Linux, `%LOCALAPPDATA%` on Windows); on a Node, a `logs` folder in its data directory. It is outside the database, so **Delete all** removes it explicitly.
- **How much:** files of 5 MB, the newest 5 kept (about 25 MB), and nothing older than 14 days (the Relay's existing log promise).
- **Level:** warnings and errors plus the one-line run summaries; more only when the person turns on a *Verbose log* switch, which turns itself off after one launch.
- **Sharing for support:** a **Report a problem** step can attach the log, after showing it in full and asking. It is never sent on its own. The Storage page has **Show the log folder** and **Copy the last 200 lines**.

## 6. Reclaiming database space

- **New databases** set `auto_vacuum = INCREMENTAL`; existing ones need a one-time `VACUUM` to change mode, so that runs once on first start after the change, with a progress message, only when there is room for a temporary copy.
- **Incremental reclaim** (`PRAGMA incremental_vacuum`) runs in the hourly sweep, a few thousand pages at a time, so no sweep stalls the app, and right after any large delete (a chat, a project, **Clear ...**).
- **A full `VACUUM`** is offered by the **Shrink** button and is run by the Node at most once a month when the free pages are over 25% of the file and the Node has been idle for an hour. It needs free space equal to the database, so it checks first and says why it can't.
- **WAL:** set `journal_size_limit` (64 MB) and checkpoint after every sweep and on exit, so the log file does not stay large.
- **Secure delete stays on**, and a sweep that removes ruled content still checkpoints afterwards (ADR-0022 §3).

## 7. The Node

A Node runs for a long time and unattended, so it gets limits the desktop does not need:

- **A disk budget** in `node.json` (default 80% of the disk, never less than 5 GB free). When free space falls under the floor the Node stops accepting new sync changes and large uploads, keeps serving reads, and tells paired devices "this Node is almost full" in their sync status. It never deletes the person's data to make room.
- **Stale devices.** A device that has not synced for 90 days (today's rule) stops holding sync history back, and the person is shown which one and offered **Remove** (`dn node remove-device`); a device that was removed (not just stale) must pair again.
- **Sync bookkeeping.** `sync_seen` hashes, purge markers and notices are trimmed only past a horizon: older than the stale-device limit plus 30 days, and only after a snapshot every current member has installed. Past it, a change that old from a device that old is rejected and the device re-syncs from the snapshot, which carries the purge state, so nothing removed can come back (rules 3 and 4).
- **Snapshots:** keep one; build the next before dropping the old; refuse to grow past the 512 MiB limit without telling the person.
- **Backups.** The Node makes none today. Proposed: `dn node backup` writes a consistent copy (SQLite online backup, encrypted with the records key, never the keys) to a folder the person names; a schedule is optional and off by default; keep the newest 3. A backup is the person's file once written; delete-all removes only the ones the Node made in its own folder.
- **Logs:** the rotating file in §5, under the Node's data directory, with the 14-day, 25 MB limits; **delete-all** removes it.
- **A signed wipe** (ADR-0014 §8) still removes everything, the log and the backups it made included.

## 8. Recommended defaults

Each is a recommendation with its reason; all are settings, not constants.

| Setting | Default | Why |
|---|---|---|
| Tool results kept in full | 90 days | long enough to reread a recent chat's results; after that the size is the main cost, and the answer already holds what mattered |
| Tool ledger arguments | 180 days, newest 500 per chat always kept | the approval record stays; old arguments are rarely read |
| Run record context | 30 days | it is debug data; the row stays |
| Job run history | newest 200 per job and 90 days | enough to see a pattern; a job that runs every minute otherwise adds 525,000 rows a year |
| Memory versions per item | newest 20 | edits are small; this only stops a runaway |
| Answered held approvals | 90 days | pending ones are never touched |
| Unfinished download (`.part`) | announce at 14 days, delete at 30 | a paused download should survive a holiday |
| Log file | 5 MB x 5 files, 14 days | matches the Relay's promise; about 25 MB at most |
| Low-disk warning | under the larger of 5 GB or 5% | a model download needs headroom and the system needs room to work |
| Stale device | 90 days (today's value) | already in the code; keep it so nothing changes silently |
| Sync bookkeeping horizon | stale limit plus 30 days | gives a returning device a month to resync |
| Node disk floor | 5 GB free | keeps the operating system and the database's own temporary files working |
| Node backups kept | 3, when the person turns them on | enough to go back, small enough to find |
| Incremental reclaim | hourly, 2,000 pages a step | no long pause; the file shrinks gradually |
| Full `VACUUM` on a Node | monthly at most, over 25% free | rare, needs double space |

## 9. Questions for the owner

The project owner answered all ten as recommended on 2026-12-14. Each default in this document stands as written.

1. **Should Almend ever remove old tool results and run history by itself?** The proposal is yes, after 90 days for tool results and 30 days for run debug data, with a one-time notice and a switch to turn it off. The other choice is to keep everything and only offer buttons.
2. **A cap on how large Almend's own data may grow on a desktop.** The proposal has none for chats, only a warning when the disk is nearly full. Do you want a cap the person can set (for example "keep Almend under 20 GB, excluding models")?
3. **When a device has been offline for 90 days, can the Node stop waiting for it?** Today it does. The cost is that the device must resync from a snapshot and loses unsent changes older than that. Is 90 days right, or should it be longer on a Node you run at home?
4. **What should a full Node do?** The proposal is to stop taking new changes and tell paired devices, never to delete anything. Do you accept that, or should the person be able to choose "delete the oldest tool results to make room"?
5. **Should the Node make backups?** It makes none today. The proposal is a command plus an optional schedule, off by default, keeping three. Is that a feature you want in the first version, or later?
6. **The log file and support.** May a log file be kept on the person's computer at all (no message text, 14 days, 25 MB)? And is "the person looks at it and attaches it themselves" the only way it leaves the computer?
7. **Unfinished downloads.** Delete a stopped `.part` file after 30 days (with a notice at 14), or never delete one without asking?
8. **The old folder.** After the rename, a computer can hold two folders. Should the app offer to move or delete the old one (it can hold gigabytes) once the new one is working, and never do it by itself?
9. **Artifact versions.** Keep all versions up to the cap and then ask, as proposed, or trim old unpinned versions by age?
10. **Clear buttons.** Is it right that the Storage page never deletes chats, projects or memories, and only offers to clear derived or disposable data?

## Consequences

- A person can see where their space went and free it without touching files; a long-running Node no longer fills its disk by default.
- Several keep rules need real sizes from long-lived installs before the defaults are final; the first build should record table sizes (counts and bytes only, never content) so the numbers can be tuned.
- The rules in §2 make some trimming impossible on purpose: sync bookkeeping and purge markers cost space so that a removed message can never come back.
- Changing `auto_vacuum` takes one long `VACUUM` on existing databases.

## Alternatives considered

- **Keep everything, show nothing** (today). Simple, but the database file never shrinks and a Node fills its disk without warning.
- **Hard size caps on chats.** Predictable, but deleting a person's history to make room breaks the promise that their data is theirs.
- **An external log service.** Rejected: logs stay on the person's machine and leave only when they choose.
- **Rolling our own compaction instead of SQLite's incremental vacuum.** More code to get wrong, for the same result.
