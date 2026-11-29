# Data origin and retention: design

**Status:** Draft for review · **Date:** 2026-11-29 · **Implements:** [ADR-0022](../adr/0022-data-origin-and-retention.md) · **Issue:** #484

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
/// `mcp:<server_id>` or `plugin:<id>`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OriginId(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub generation: u32,
    /// The oldest content from this origin in the row.
    pub first_at_ms: i64,
}

/// Stored as JSON (`{"mcp:gmail":{"generation":1,"first_at_ms":…}}`); empty means none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origins(BTreeMap<OriginId, Stamp>);

impl Origins {
    pub fn is_empty(&self) -> bool;
    pub fn add(&mut self, id: OriginId, stamp: Stamp); // keeps the older first_at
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

- A row matches `Expire` when its set has `origin` with `first_at_ms < before_ms`.
- A row matches `Revoke` when its set has `origin` with `generation <= up_to_generation`.
- Matching on one origin is enough. Mixed rows go too (ADR-0022 §2).
- JSON matching uses SQLite's `json_extract(origins, '$."<id>".first_at_ms')`. Ids are bound as parameters and never formatted into SQL.
- Each crate adds `CREATE INDEX <prefix>_origins ON <table>(id) WHERE origins IS NOT NULL` so the sweep never scans untagged rows.

**Callers.** dn-store owns the runner. It calls each crate's `remove_by_origin` in one transaction in this order: memory, knowledge, artifacts, jobs, ledger, messages. The order runs from copies to source, so nothing is left with a dangling reference.

### 2.3 What W-artifacts builds (dn-memory, dn-artifacts, knowledge)

- **dn-memory:**
  - `memory_items.origins`. `extract` stamps each item with the union of its excerpts' origins (`Excerpt` gains `origins`).
  - `remove_by_origin` deletes matching items, their sources and their versions. It writes a `memory_forgotten` row per (kind, ref) so Undo can't bring them back, and a tombstone with no text.
  - Tagged excerpts count as `Who::ThirdParty`, so they only reach a local model.
- **dn-artifacts:**
  - `artifact_versions.origins` and `redacted_at`.
  - The append-only trigger allows one update: setting `content` to a marker and `redacted_at` once.
  - A version made by a run that read tagged content takes the run's origins (the app passes them in `new_version`).
  - An artifact whose every version is redacted keeps its title and history.
- **Knowledge:**
  - `knowledge_chunks.origins`. A chunk of an indexed chat message takes the message's origins.
  - `remove_by_origin` deletes those chunks and their FTS rows. Re-indexing a redacted message indexes the marker only.

### 2.4 What W-tools builds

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
  - The executor reports each result's origin (`ToolOutcome.origin: Option<OriginId>`, from the capability's source and the origin table).
  - The app's run writer carries the run's origin set forward (ADR-0022 §2).
  - The assembler gets a `Locality` and the consent set, and refuses as §4 of the ADR says.
- **Connect:**
  - `data_rules` in catalogue entries (validated against `rule_named`).
  - Rules saved with the server, like tool rules.
  - The consent answer per origin in settings.
  - Revocation on disconnect, removal (after Undo), sign-out and a refused refresh.
  - The built-in Outlook connector uses `provider_mail`.

### 2.5 Sync (owner to confirm)

- Every collection that syncs a tagged row syncs its `origins` field.
- A new collection, `origin_revocations` (origin, generation, at), is written when an origin is revoked. Receiving one runs `Revoke` locally.
- Redaction of an append-only message syncs as a `redacted` field set once: last writer wins, and redacted wins over content.
- Expiry isn't synced: every runtime computes it from `first_at`.
- The Node runs the same sweep.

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
| No leftovers | after removal, the content (a sentinel string) is in no table, FTS index, tombstone, memory version or sync envelope | runner (scans every table) |
| Consent | cloud model without consent: the tool call is refused, and the assembler refuses; with consent or a local model, both go ahead | dn-runtime, app |
| No logs | a run at `debug` logs no tool-result text (the sentinel) | app |
| Unruled | servers without a rule: no column set, nothing swept | each crate |
| Undo | removing a server, then Undo within the window, keeps its content; after the window, the purge runs | app |

The "No leftovers" test is the main guard. It writes a unique sentinel through a tagged tool result, lets it spread (memory, artifact, index, ledger), removes the origin, then searches every table in the database (including FTS shadow tables) for the sentinel.
