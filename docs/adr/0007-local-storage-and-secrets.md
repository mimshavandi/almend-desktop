# ADR-0007: Local storage, knowledge index and secrets

**Status:** Proposed; Amendment A (message tree, edit versions): Proposed 2026-12-19 · **Date:** 2026-11-24 · **Deciders:** project owner

## Decision
- **SQLite** (via `sqlx` or `rusqlite`, decided in T-CORE-02) for conversations, messages, artifacts + versions, skills config, ledger. Migrations in `dn-store`. Optional at-rest encryption via SQLCipher with a key held in the OS keychain.
- **Files** (attachments, models) under the OS app-data dir; models in a shared cache dir with SHA-256 manifests.
- **Knowledge index** (`dn-knowledge`): SQLite FTS5 for keyword + an embedded vector index (sqlite-vec or LanceDB — spike T-KNO-01); local embedding model through `dn-inference`; hybrid rank (Demios used vector + BM25 + rerank). No Qdrant, no server.
- **Secrets** (BYOK keys, MCP OAuth tokens): OS keychain via `keyring`; never in SQLite, never in logs. Replaces Demios's Mongo + Fernet with weak fallback.

## Consequences
Single-user, zero-setup. The team product syncs selected tables (ADR-0008), so schema must carry stable UUIDs and `updated_at`/HLC timestamps from day one.

## Amendment A (Proposed, 2026-12-19): chat messages form a tree, so an edited message keeps its versions

**Context.** The owner approved editing a sent message with its versions kept: "1 of 2" arrows under the message, and the answer that followed each version kept with it. Today `store_messages` is a flat list ordered by `(created_at, id)`, and the only way to change the past is `truncate_from`, which deletes a message and everything after it (regenerate uses it). Keeping versions needs the store to hold more than one continuation of a chat.

**Decision.**
1. **Each message written from now on names the message before it on its path.** `store_messages` gets a `parent_id` column.
   - A message written at protocol minor 10 or later stores its parent: the end of the shown path (point 4), or `''` for a chat's first message.
   - **A child always sorts after its parent.** Every new message gets `created_at = max(now, parent.created_at + 1)`, so a slow clock can't put a message before the one it follows. If the parent is already ahead of this device's clock, the child still gets `parent + 1`. That's bounded: a message more than 10 minutes ahead is held on apply (`dn-sync.md` §6.3.1), so no device holds such a parent to inherit from.
   - **`parent_id` is set when a row is first written, and apply never changes it after that.** A later record for the same message keeps the stored `parent_id`, whatever it carries. That includes a redaction or an update from a device below minor 10, whose record has no `parent_id` at all. The one exception is the `add_message_after` fix-up below.
   - `add_message_after(after, m)` (content put back after a marker, #484) gives `m` the parent `after`. Children of `after` get `m` as their stored parent in the same transaction, so the put-back sits in the middle of the path as it does today and no fork appears.
   - **Where `m` sorts.** Every child of `after` must sort strictly after `m`, or the reader rule (point 2) would ignore its new parent. So `m` takes `after`'s own `created_at`, `A`, and an id strictly between `after`'s id and the smallest id among the children of `after` whose `created_at` is also `A` (if there are none, there's no upper bound).
     - Why this holds: `(A, after.id) < (A, m.id)` because `m.id > after.id`. A child at `A` sorts after `m` by the id bound. A child after `A` sorts after `m` because its time is later. A child at exactly `A + 1`, which the writer rule normally gives, is in that last group, so the tie that a time of `A + 1` would cause can't happen.
     - Choosing the id: a fresh UUIDv7 if it falls in the interval; otherwise `after.id` plus one in its random tail, with the version and variant bits kept. The interval is empty only if the upper bound is exactly that id. That's a 2^-62 chance, and the put-back then fails with a clear error and writes nothing (one transaction).
     - Test: a child at exactly `A + 1`, and one at `A`, both sort after `m`, and the put-back shows in place on every device.
   - This is the only change to `parent_id`, and #484 is its only use today. It syncs as a fixed-up field that peers apply (`dn-sync.md` §6.3.1); any other change to `parent_id` is refused.
2. **Older messages get their parent at read time, never stored.** A message with `parent_id` NULL is one written before this change, here or by a device below minor 10.
   - Its parent is derived each time the chat is read: its predecessor by `(created_at, id)` among all the chat's rows, hidden versions included. It's never written back.
   - That's a pure function of the rows, so two devices with the same rows agree, whatever order the rows arrived in. A row that arrives late can shift the derived parent of later NULL rows; it never changes a stored one.
   - **The order check uses only fields carried in the record** (`created_at` and `id`), never a local receive time, so every device decides it the same way.
   - **A stored parent that doesn't sort before its child is ignored.** If the stored parent's `(created_at, id)` isn't strictly before the child's (a skewed clock, or a record from a device that didn't follow the rule above), the reader treats `parent_id` as NULL and derives it. Every row's effective parent then sorts strictly before it, so no cycle can form.
   - The path walk also keeps a visited set as a backstop: it stops at a row it has seen and logs it.
   - So there is no backfill. The migration only adds the column (and `store_message_choice`). It changes no row, `updated_at` or sync log, and an upgrade re-sends nothing.
   - Existing chats read exactly as before: every row is NULL, so each follows its predecessor, which is today's order.
   - A test covers convergence: two devices get the same rows (old and new, a late old row among them) in different orders, and end with the same shown path and the same sibling counts.
   - A test covers skew: a minor-10 message written with a slow clock, plus a NULL row that arrives late, gives no cycle and the same path on every device.
   - **Index:** `store_messages (conversation_id, parent_id)`, for children and for `truncate_from`'s descendants.
3. **Versions are siblings.** Messages with the same effective parent (stored, or derived as in point 2) are versions of one turn, ordered by `(created_at, id)`. "2 of 3" is a message's place among them.
   - Today only **Edit** adds a sibling. It's refused while an answer is streaming, and for a message that isn't on the shown path.
   - **Versions are on only once every device in the sync group is at protocol minor 10** (owner, 2026-12-19). Until then Edit replaces the message and what came after it, as today, and the Edit menu names the device that is out of date. A device in no sync group has versions on from the start. Details are in `dn-sync.md` §6.3.1.
   - A device that already holds versions doesn't join a sync group where versions are off and a device is below minor 10: "Update *Work laptop*, or remove it, first" (owner, 2026-12-19).
   - At most 20 versions per turn: Edit is refused past that, with a clear error. The cap applies only when this device adds a version. Sync never refuses a record because its fork is over the cap (two devices can each add the 20th), and the arrows show the real count.
   - **Regenerate** still replaces the old answer. Keeping regenerated answers as versions is a later question for the owner, and needs no further schema change.
4. **The shown path.** A chat shows one path from its first message: at each fork, the version chosen on this device, or else the newest. Until versions are on, the shown path is every message in `(created_at, id)` order, as today.
   - The choice lives in a new table `store_message_choice (conversation_id, parent_key, chosen_id)`, where `parent_key` is the fork's parent id or `''` for the first message. Rows go with the chat (`ON DELETE CASCADE`).
   - **The choice stays on each device and doesn't sync.** It's a view choice: each device shows the newest version until the person picks another there.
   - Switching versions writes only the choice row. No message changes, so nothing is re-logged for sync.
   - **A delete never promotes a hidden version.** When a message on this device's shown path is deleted (here, or by a record from another device, an older one included), the fork it was on gets a choice row naming the deleted id, unless it has one already. The path then ends at that fork's parent, as it does today when the last messages are deleted. The arrows still offer the versions that remain, but none is shown until the person picks it.
5. **What reads what.**
   - **The shown path.** `list_messages` returns the shown path only. Its callers keep it: the model's context, a chat's origins (ADR-0022), its running summary, export, the UI (`AppState::list_messages`), chat search (`dn-memory` `transcript`, which feeds the index), the project knowledge read, the artifact and add-on reads of a chat, and the "search again" words around a removed message. Hidden versions never reach a model, the search index, memory or an export.
   - **Every row.** A new `list_all_messages` returns every row of a chat, hidden versions included. Sync, retention, purge, expiry and redaction (ADR-0022, ADR-0027) use it or query by id directly.
   - **By-id reads see every row.** `get_message` is built on `list_messages` today, so it would say NotFound for a hidden version. It becomes a direct query by id, so redaction, the sync `message()` read, retention and the report command find any row.
6. **Regenerate deletes only its own branch.** `truncate_from(conversation, from)` deletes by `(created_at, id) >= from` today. That would also delete other versions made later. It becomes: delete `from` and its descendants, by each row's effective parent (stored, or derived as in point 2), and nothing else. Regenerate never touches another version.
7. **Leaving the shown path drops the summary.** A running summary whose first verbatim message leaves the shown path is dropped. This happens on an Edit, on a version switch, and on a delete, as `truncate_from` already does (#510).
8. **The search index follows the path.** A version switch or an Edit re-indexes that chat on that device (`index_chat`), so search finds the shown path only.
9. **Deletes reach every version.** Purge, retention, expiry and redaction apply to every row of a chat, hidden versions included. A test covers a hidden version whose origin is revoked: it's redacted on this device and on a peer.

**Consequences.**
- Every caller of `list_messages` gets the shown path without a change. The ones that need every row move to `list_all_messages` or a query by id (point 5).
- Sync carries `parent_id` from protocol minor 10. Versions switch on for a sync group once every device in it is at minor 10, and after that no device below 10 may sync (ADR-0014 §3, Amendment of 2026-12-19; `docs/design/dn-sync.md` §6.3.1). Nobody gets versions until the last device updates or is removed.
- Considered and not chosen (`dn-sync.md` §6.3.1): holding an edit back on its device until every device is at 10, and keeping versions on their device only.
- Artifacts stay chat-wide and append-only. An artifact made by a hidden answer stays in the pane's list, but its card shows only with its answer.
- Shared spaces don't share chats (ADR-0035), so versions don't interact with them.
