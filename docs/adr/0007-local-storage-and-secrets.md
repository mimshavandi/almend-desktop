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
1. **Each message names the message before it on its path.** `store_messages` gets a `parent_id` column, NULL for a chat's first message.
   - A migration fills it for existing chats: each message's parent is the one before it by `(created_at, id)`. Existing chats stay linear, and nothing is deleted.
   - New messages get the end of the shown path (point 3) as their parent.
2. **Versions are siblings.** Messages with the same parent are versions of one turn, ordered by `(created_at, id)`. "2 of 3" is a message's place among them.
   - Today only **Edit** adds a sibling. It's refused while an answer is streaming, and for a message that isn't on the shown path. At most 20 versions per turn, with a clear error.
   - **Regenerate** is unchanged: it still deletes the old answer. Keeping regenerated answers as versions is a later question for the owner, and needs no further schema change.
3. **The shown path.** A chat shows one path from its first message: at each fork, the version chosen on this device, or else the newest.
   - The choice lives in a new table `store_message_choice (conversation_id, parent_key, chosen_id)`, where `parent_key` is the fork's parent id or `''` for the first message. Rows go with the chat (`ON DELETE CASCADE`).
   - **The choice stays on each device and doesn't sync.** It's a view choice: each device shows the newest version until the person picks another there.
   - Switching versions writes only the choice row. No message changes, so nothing is re-logged for sync.
4. **The model sees only the shown path.** `list_messages`, and so the model's context, a chat's origins (ADR-0022), its running summary, export and the UI, return the shown path only. Hidden versions never reach a model.
   - A running summary whose first verbatim message leaves the shown path is dropped, as `truncate_from` already does (#510).
   - Code that must see every row, such as sync, retention, purge and removals, uses a separate `list_all_messages`.
5. **Deletes reach every version.** Purge, retention, expiry and redaction (ADR-0022, ADR-0027) apply to all rows of a chat, hidden versions included.

**Consequences.**
- Every caller of `list_messages` gets the shown path without a change. The few that need every row are named in the PR that builds this.
- Sync carries `parent_id` and needs protocol minor 10, with a hold-back for older peers (ADR-0014 §3, Amendment of 2026-12-19; `docs/design/dn-sync.md` §6.3).
- Artifacts stay chat-wide and append-only. An artifact made by a hidden answer stays in the pane's list, but its card shows only with its answer.
