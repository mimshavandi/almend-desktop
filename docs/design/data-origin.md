# Data origin and retention: design

**Status:** Accepted with ADR-0022 (owner, 2026-11-29) · **Date:** 2026-11-29 · **Implements:** [ADR-0022](../adr/0022-data-origin-and-retention.md) · **Issue:** #484

This note fixes the contract every storing crate builds against, then says what changes in each crate and which tests prove it. §2 is what W-tools and W-artifacts agree on before working in parallel.

## 1. Terms

- **Origin:** one connected service on this account: `mcp:<server_id>` or `plugin:<id>` (`plugin:outlook`).
- **Generation:** a number that grows each time an origin is revoked and connected again. Content from an earlier generation is never kept after a revocation, even if the server comes back with the same id.
- **Rule:** what an origin's content may do (`max_age`, `purge_on_revoke`, `cloud_consent`). It comes from the catalogue entry's `data_rules`.
- **Origin set:** what a stored row carries: origin → (generation, `first_at`, in Unix milliseconds).
- **Marker:** the text that replaces redacted content.

## 2. The contract

### 2.1 dn-core (`dn_core::origin`)

```rust
/// `mcp:<server_id>` or `plugin:<id>`, checked on construction and on deserialisation:
/// `^(mcp|plugin):[A-Za-z0-9_.-]{1,64}$`. No quote or backslash can reach SQL or JSON paths.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct OriginId(String);
impl OriginId { pub fn new(s: &str) -> Result<OriginId, CoreError>; pub fn as_str(&self) -> &str; }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub generation: u32,
    /// The oldest content from this origin in the row, in sync-clock milliseconds (never
    /// below any time this runtime has seen; see §2.6).
    pub first_at_ms: i64,
}

/// Stored as JSON (`{"mcp:gmail":{"generation":1,"first_at_ms":…}}`); empty means none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origins(BTreeMap<OriginId, Stamp>);

impl Origins {
    pub fn is_empty(&self) -> bool;
    pub fn add(&mut self, id: OriginId, stamp: Stamp); // keeps the older first_at and the lower generation
    pub fn union(&self, other: &Origins) -> Origins;   // per origin, the older first_at
    pub fn to_json(&self) -> Option<String>;           // None when empty (stored as NULL)
    pub fn from_json(s: Option<&str>) -> Result<Origins, CoreError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub max_age_days: Option<u32>,
    pub purge_on_revoke: bool,
    pub cloud_consent: bool,
}

/// `data_rules` names in the catalogue.
pub fn rule_named(name: &str) -> Option<Rule>; // "provider_mail" → 30 days, true, true

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locality { OnDevice, LocalNetwork, Cloud }

/// What a store is asked to do: expire one origin's content older than a time, or purge
/// one origin's content (all generations up to and including the one revoked).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removal {
    Expire { origin: OriginId, before_ms: i64 },
    Revoke { origin: OriginId, up_to_generation: u32 },
}

pub const MARKER_EXPIRED: &str = "Removed: this came from a connected service and is kept for 30 days.";
pub const MARKER_REVOKED: &str = "Removed: the service this came from was disconnected.";
```

The JSON form is the stored form: every crate stores `Origins::to_json()` in one nullable `origins TEXT` column.

### 2.2 Each storing crate

Each storing crate exports two functions next to `migrations()`:

```rust
/// Removes content matching `removal` from this crate's tables. Returns how many rows
/// changed. Idempotent; runs inside the caller's transaction.
pub fn remove_by_origin(conn: &rusqlite::Connection, removal: &Removal) -> rusqlite::Result<usize>;

/// Origins present in this crate's rows, with their oldest first_at, for the sweep's
/// next-due time. Uses the partial index on `origins IS NOT NULL`.
pub fn origins_present(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>>;
```

- A row matches `Expire` when its set has `origin` with `first_at_ms <= before_ms` (the runner passes `now - max_age`).
- A row matches `Revoke` when its set has `origin` with `generation <= up_to_generation`.
- Matching on one origin is enough. Mixed rows go too (ADR-0022 §2).
- **Matching** uses `json_each`, with the id bound as a parameter. No JSON path is built from an id:

  ```sql
  … WHERE origins IS NOT NULL AND EXISTS (
      SELECT 1 FROM json_each(origins)
      WHERE key = ?1 AND json_extract(value, '$.first_at_ms') <= ?2)
  ```
- Each crate adds `CREATE INDEX <prefix>_origins ON <table>(id) WHERE origins IS NOT NULL` so the sweep never scans untagged rows.

**Callers.** dn-store owns the runner. It calls each crate's `remove_by_origin` in one transaction in this order: memory, knowledge, artifacts, jobs, ledger, messages. The order runs from copies to source, so nothing is left with a dangling reference.

### 2.3 Every text column, and what removal does to it

A column not listed here must not hold content from a tool result. A new text column in a storing table is added to this list in the same PR. The no-leftovers test (§4) catches anything missed.

| Table | Column | On removal |
|---|---|---|
| `store_messages` | `content`, `tool_calls` (arguments), `error` | redacted to the marker / `[]` / NULL |
| `store_conversations` | `title` | kept if the person set it. Otherwise, a title generated in a tagged run takes the run's origins and goes back to "Untitled chat" |
| `tool_ledger_runs` | `arguments_json`, `output_json`, `error` | NULL. `idempotency_key` is kept, so it must never be derived from argument text (checked) |
| `tool_activity` | `arguments`, `fingerprint` | NULL. The row stays and says a call happened (tool, time, who, result). `reason` is a fixed line, never a server's words |
| `memory_items` | `subject`, `text` | row deleted |
| `memory_versions` | `subject`, `text` | rows deleted with the item |
| `memory_sources` | `title` | rows deleted with the item |
| `memory_tombstones`, `memory_forgotten` | ids only | written; must hold no text |
| `memory_used` | ids only | rows deleted with the item, so none names a removed item |
| `memory_items.superseded_by` | id | set to NULL where it named a removed item; the older item stays superseded (nothing comes back on its own; the person can restore it) |
| memory and knowledge FTS (and their shadow tables) | indexed text | rows deleted. `secure_delete` covers the shadow tables |
| `artifact_artifacts` | `title` | a title generated in a tagged run is replaced with the artifact type's name |
| `artifact_artifacts` | `alias` | must stay NULL (unused); the no-leftovers test covers it |
| `artifact_versions` | `content` | redacted to the marker (`redacted_at` set) |
| `knowledge_chunks` | `text`, `embedding` | rows deleted; the chat source is re-indexed from the redacted messages |
| `knowledge_files` | `display_path` (a chat's title for `chat:<id>` sources) | rewritten on re-index, after the title is reset |
| `knowledge_sources` | `citations` (JSON; each names a `display_path`) | entries naming a removed chunk are dropped; others' `display_path` rewritten on re-index |
| `held_approvals` | `arguments`, `summary` | row deleted |
| `jobs_runs`, `jobs_questions` | `error`, question text | NULL / row deleted when the run's origins match |
| sync tables (§2.5) | every change's payload | rows dropped; snapshot rebuilt |

### 2.4 What W-artifacts builds (dn-memory, dn-artifacts, knowledge)

- **Edits keep origins.** A new version or an edit of a tagged row takes the union of the previous version's origins with whatever the edit adds: an edited memory, a person-authored artifact version made from a tagged model version. Only the person deleting the item clears it. (A memory the person edited survives its chat's purge by memory's own rule; it doesn't survive its origin's.)
- **Held Undo copies.** The app holds deleted or dismissed memories, artifact chat files and removed tool servers in memory for a short Undo. A removal during that window drops held copies whose origins match, and an Undo restores nothing that carries an origin removed or expired meanwhile (it checks the generations table and `before_ms`).
- **dn-memory:**
  - `memory_items.origins`. `extract` stamps each item with the union of its excerpts' origins (`Excerpt` gains `origins`). Tagged excerpts count as third-party, so their items are claims (`third_party = 1`, trust 0) and go through the pending queue like any third-party claim.
  - `memory_fts` isn't tied to `memory_items` by a trigger, so `remove_by_origin` deletes its rows explicitly.
  - `remove_by_origin` deletes matching items, their sources and their versions. It writes a `memory_forgotten` row per (kind, ref) so Undo can't bring them back, and a tombstone with no text.
  - Tagged excerpts count as `Who::ThirdParty`, so they only reach a local model.
- **dn-artifacts:**
  - `artifact_versions.origins` and `redacted_at`.
  - The append-only trigger allows one update: setting `content` to a marker and `redacted_at` once.
  - A version made by a run that read tagged content takes the run's origins (the app passes them in `new_version`).
  - An artifact whose every version is redacted keeps its title and history.
- **Knowledge:**
  - `knowledge_chunks.origins`. Chat chunks span several messages (`chat:<id>` sources), so a chunk takes the union of the origins of every message it spans.
  - `remove_by_origin` deletes matching chunks and their FTS rows, then marks the chat source for re-indexing from the (now redacted) messages.
- **Reading back:** every function that returns stored rows to a tool or to the context returns origins **per hit** (`dn_knowledge::Hit.origins`, `chats::Found.origins`, memory retrieval and profile, artifact reads), so the caller adds only the origins of what it actually puts in context (ADR-0022 §2).

### 2.5 What W-tools builds

- **dn-core:** §2.1.
- **dn-store:**
  - `store_messages.origins` and `redacted_at`. `NewMessage` gains `origins`.
  - `remove_by_origin` redacts the content and clears `tool_calls` arguments of matching messages; ids and roles stay.
  - The runner (§2.2), the sweep schedule and the origin generations table `origin_generations(origin, generation, revoked_at)`.
- **dn-tools ledger:**
  - `tool_ledger_runs.origins`, set from the capability's origin when the call is recorded.
  - Removal sets `arguments_json` and `output_json` to NULL and keeps the key, status and times, so idempotency still holds.
- **dn-jobs:** `held_approvals.origins`. Removal deletes the held approval (its state becomes `expired`, with no arguments).
- **Runtime:**
  - The executor reports each result's origins (`ToolOutcome.origins: Origins`). For a connected service, that's its own origin. For a built-in tool, it's the union of the rows it read (§2.4).
  - Compaction summaries take the union of what they summarise.
  - The app's run writer carries the run's origin set forward (ADR-0022 §2).
  - The assembler gets a `Locality` and the consent set, and refuses as §4 of the ADR says.
- **Connect:**
  - `data_rules` in catalogue entries (validated against `rule_named`).
  - Rules saved with the server, like tool rules.
  - The consent answer per origin in settings.
  - Revocation on disconnect, removal (after Undo), sign-out and a refused refresh.
  - The built-in Outlook connector uses `provider_mail`.

### 2.6 Sync (owner to confirm)

- Every collection that syncs a tagged row syncs its `origins` field. Each change also carries the union of its origins in its **unencrypted metadata**, so removal can find it without opening it.
- **Removal also clears sync's copies** on devices and on the Node:
  - log entries (`sync_envelopes`), `sync_outbox` and `sync_inbox` rows, and `sync_conflicts` values whose origins match are dropped;
  - the sealed `sync_snapshot` and the Node's `sync_node_records` are rebuilt without them.
  The signed log loses those entries. Their sequence numbers stay recorded as gaps the peers accept, because the gap is justified by a revocation or expiry the peer applies too.
- A new collection, `origin_revocations` (origin, generation, at), is written when an origin is revoked. Receiving one runs `Revoke` locally. After that, any incoming change whose origins carry that origin with a generation at or below it is refused and recorded in `sync_notices`.
- **Generations** are kept in a synced `origin_generations` collection. Reconnecting takes the highest known generation plus one. If two devices pick the same number, nothing breaks, because revocation matches `<= N`.
- Redaction of an append-only message syncs as a `redacted` field that is set once. Redacted wins over content whatever the clock order, including an edit that arrives later with a higher clock.
- **Expiry isn't synced:** every runtime computes it from `first_at`. The Node runs the same sweep.
- **Clock:** `first_at` is taken from the hybrid logical clock (`max(wall, highest seen)`). The sweep's "now" is the highest time this runtime has seen, persisted, so setting the clock back never delays expiry.

### 2.7 On disk

- dn-store opens every connection with `PRAGMA secure_delete = ON`. That covers the FTS5 shadow tables in the same file.
- After a sweep that removed anything, it runs `PRAGMA wal_checkpoint(TRUNCATE)`.
- Databases use `auto_vacuum = INCREMENTAL`, and the sweep runs `incremental_vacuum`.
- The privacy text names what the app can't reach: OS backups (Time Machine, iCloud Drive, File History) and the cloud provider's own retention.

## 3. Flows

**A run reads mail.**
1. The executor returns the Gmail result with origin `mcp:gmail` (generation 1).
2. The app stores the tool message with `{mcp:gmail: (1, now)}`.
3. The answer message, written later in the same run, gets the same set.
4. The memory extractor later takes the answer as an excerpt. The excerpt is third-party, so it goes to the local model only, and the memory item gets the set.

**Thirty days later.**
1. The sweep runs `Expire {mcp:gmail, now − 30 days}`.
2. The memory item is deleted.
3. The index chunks are deleted.
4. Both messages are redacted to the marker.
5. The ledger entry loses its arguments and output.

**The person disconnects Gmail.**
1. Connect writes an `origin_revocations` row for generation 1 and runs `Revoke {mcp:gmail, 1}` everywhere at once.
2. Sync carries the revocation to the other devices and the Node.
3. If Gmail is reconnected, its content gets generation 2.

**The person switches the chat to a cloud model.**
1. The next request would hold the redacted-or-not Gmail messages.
2. If there's no consent for `mcp:gmail`, the assembler refuses with "This chat has Gmail content. Allow it to go to your cloud model in Gmail's settings, or use a local model."

## 4. Tests

| Rule | Test | Crate |
|---|---|---|
| Tag at the source | a ruled server's result is stored with its origin; an unruled one with none | dn-store, app |
| Inherit in a run | messages after a tagged result inherit; the person's messages and earlier messages don't | app |
| Inherit across stores | memory, artifact version, chunk, held approval and ledger entry carry the union, oldest `first_at` | each crate |
| Expire | nothing removed at 30 days − 1 min; removed at 30 days; a mixed row goes at the earlier time | each crate, runner |
| Revoke | purges every generation up to the revoked one, in every store, including mixed rows; other origins stay | each crate, runner |
| Reconnect | content of generation 2 survives the revocation of generation 1 | dn-store |
| Sync | a received revocation purges; an offline device purges on next sync; redaction wins over content | dn-sync |
| Read-back | a past-chat search, memory retrieval or compaction over tagged rows makes the run inherit their origins | dn-memory, dn-runtime, app |
| No leftovers | after removal, the content (a sentinel string) is in no table, FTS shadow table, tombstone, memory version, sync log, inbox, outbox, conflict or snapshot, on a device and on the Node | workspace test (scans every table of all databases) |
| Clock | a device whose clock is set back still expires on time; `first_at` never goes below the highest time seen | dn-store, dn-sync |
| Late change | after a revocation, a change of the revoked generation from an offline device is refused | dn-sync |
| Redaction race | an edit with a higher clock arriving after a redaction doesn't bring content back | dn-sync |
| On disk | after removal and checkpoint, the sentinel isn't in the database file or its WAL | dn-store |
| Consent | cloud model without consent: the tool call is refused, and the assembler refuses; with consent or a local model, both go ahead | dn-runtime, app |
| No logs | a run at `debug` logs no tool-result text (the sentinel) | app |
| Unruled | servers without a rule: no column set, nothing swept | each crate |
| Undo | removing a server, then Undo within the window, keeps its content; during the window its tools aren't called and nothing goes to a cloud model; after the window, the purge runs. A refused refresh revokes at once | app |

The "No leftovers" test is the main guard, and it's one test for the whole workspace, not one per crate:
1. It writes a unique sentinel through a tagged tool result.
2. It lets the sentinel spread through memory, an artifact, the index, the ledger, a held approval, past-chat search and a compaction summary.
3. It syncs the data to a second device and a Node.
4. It removes the origin.
5. It searches every table of every database, including FTS shadow tables and the raw database and WAL files, for the sentinel.
