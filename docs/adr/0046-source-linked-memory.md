# ADR-0046: Source-linked memory: every memory points at the words it came from, and recall cites the message

**Status:** Accepted (owner, 2026-12-27) · **Date:** 2026-12-27 · **Deciders:** project owner, lead · **Relates to:** [ADR-0020](0020-agent-runtime.md) §4 (memory), §5 (retrieval); [ADR-0022](0022-data-origin-and-retention.md) (origin and retention); [ADR-0013](0013-plugin-api.md) §5 (purge); [ADR-0027](0027-storage-housekeeping-and-retention-limits.md); [ADR-0038](0038-local-data-encryption.md) (local data encryption); #1766, #1768, #1769

No code changes with this document, and no new dependency.

## The short answer

- **Keep the quote, not just the message.** Each memory already records the message it came from (`memory_sources`: kind `message`, the message id and the conversation id). It doesn't keep the words that support it, so **Why** can only say "from the chat *Trip planning*, 3 December". Store the checked quote, and where it sits in the message, with each source.
- **Check the source when the memory is shown or used, and say when it's gone.** A memory whose quote can no longer be found (the message was edited, redacted, or removed by a regenerate) is marked **Source changed** or **Source gone**. It is never quietly deleted or kept as if nothing happened; the person decides.
- **Index past chats per message, so a hit names the message.** Today a chat is indexed as one transcript file, chunked by line, and a hit can't be traced back to a message. Index each message as its own chunks, carrying its message id. Same BM25 + vectors + RRF as today.
- **Recall is a tool the model calls, and its results are cited data.** Keep the small frozen profile in the prompt (ADR-0020 §4.1). Everything else, memory items and past messages alike, is pulled through one tool whose results carry the message they came from.
- **A local reranker only if the eval says so.** Measure first, with the eval cases in §6.

## 1. Context: what exists today

From the code on `main`:

**Extraction** (`dn-memory`, `extract.rs`). After a finished answer, the app passes the last turn's messages to a model as untrusted excerpts labelled `E1`, `E2`, … The model returns candidates with `source_ids` and a `quote`, "the exact words from one of those excerpts". The quote check (`quote_found`) normalises both strings (Unicode NFKC, quote marks, Persian and Arabic letter and digit forms, case, spacing) and needs a whole-word match of at least three words in one of the cited excerpts. A candidate that fails is dropped, with a reason in the run's report. The check stops made-up quotes, not misreadings: a real quote with a different fact still passes, as its own comment and test say.

**What's stored.** `memory_items` holds the memory. `memory_sources` holds one row per cited excerpt: `(item_id, kind, ref_id, conversation_id, title, at)`, deduplicated by message id. **The quote isn't stored,** and neither is which of the cited excerpts it matched.

**Why** (`memory_why`). It returns the memory, its sources (kind, chat title as it was at extraction, date, conversation id), its versions and when it was last used. The message id is in the database but isn't passed to the UI.

**Messages can disappear under a memory.** With message versions off, regenerate and edit delete the message and everything after it (`truncate_from` in `dn-store`). Nothing updates `memory_sources` when that happens, so a memory can point at a message id that no longer exists (#1769). Deleting a whole chat is handled: the purge removes that chat's sources, and a memory left with none is deleted (ADR-0013 §5).

**How memory reaches the model.** A frozen core profile (active, trust ≥ 2, not third-party) sits in the cached prefix and is cited as `[M1]`, `[M2]`, … Per-request retrieval of further memory items, which ADR-0020 §4.1 describes, isn't wired in the app (`read::retrieve` is called only from its tests; #1768). Past chats are pulled through the `search_chats` tool.

**Search** (`dn-knowledge`). FTS5 BM25, plus a brute-force dot product over stored embeddings (nomic-embed-text v2 by default, computed locally), fused by RRF with k = 60. There's no reranker. A past chat is one "file" (`transcript()`: `Person: …` and `Almend: …` paragraphs of finished user and assistant messages), chunked by line, so chunks keep line numbers but no message ids. Tool results and incognito chats aren't indexed. Memory items have their own keyword-only FTS table.

**Eval.** `dn eval memory-extract` runs the real extraction pass on 40 hand-written cases and scores precision, recall and the unsupported rate by rules. It doesn't look at sources or quotes. `dn eval longmemeval` compares full history with retrieval over the knowledge index, and `dn bench-search` compares BM25 with hybrid search on small sets.

**Storage and wipe.** All of this is in the main database, encrypted with SQLCipher where the keychain allows (ADR-0038). **Delete all local data** empties every memory table, the knowledge index and the frozen profiles, then runs `VACUUM` and truncates the WAL. Without a key the database stays plain and is labelled **Not encrypted**.

## 2. Prior art: funes

Hugging Face's [funes](https://github.com/huggingface/funes) (Apache-2.0) is a memory layer for coding agents. We take ideas from its documentation only: no code, no dependency.

- **No model at ingest.** Raw turns are kept as written; only parsing, chunking and embedding happen at ingest. The stated reason is that model extraction ties memory to that model's reading and breaks the link to the source turn.
- **Turn-level provenance.** Every chunk carries its session, turn id and position; a hit prints a command to fetch the whole turns around it.
- **Hybrid retrieval with a reranker.** BM25 plus vectors fused by rank, then a local cross-encoder over about 30 candidates to return 8. Its authors report the reranker as one of the few changes that improved recall, at a cost of seconds per call.
- **Pulled, not injected.** Recall is a tool the agent calls; per-turn injection is rejected as context spent on guesses.
- **Append-only, with limits it states.** Edits add a new turn and deletions in the source are never reflected. That fits a coding agent's log, not a personal assistant: people expect deleting a chat to delete what came from it (ADR-0013 §5, ADR-0022). **We don't adopt append-only.**

## 3. Options

### 3.1 Linking a memory to its source

| Option | What's stored | Why shows | Cost |
|---|---|---|---|
| **A. As today** | message id and conversation id | chat title and date | none |
| **B. Quote with each source** (recommended) | plus the checked quote and its character range in the message's text at extraction | the quoted words, and a link that opens the chat at the message | one migration in `dn-memory`; quotes are at most one sentence |
| **C. Copy the whole message** | the message text with the memory | the full message | duplicates chat text into memory, which then has to follow every redaction and expiry rule separately |

B keeps one copy of the person's words in the chat, plus one sentence beside the memory. C doubles what must be forgotten. A is what we're fixing.

### 3.2 When the source can't be found

| Option | Behaviour |
|---|---|
| **A. Ignore** (today) | The memory stays and Why points at nothing. |
| **B. Delete the memory** | Matches "no made-up memories", but deletes memories the person kept or relied on when they only regenerated an answer or fixed a typo. |
| **C. Flag, and let the person decide** (recommended) | The memory shows **Source changed** (the message is there but the quote isn't) or **Source gone** (the message is gone). A flagged memory isn't used in the profile or in recall until the person keeps or deletes it. |

C follows the "fail clearly, no silent fallback" rule in both directions: nothing is silently kept on a broken source, and nothing is silently deleted. Chat deletion keeps today's purge (the chat is gone, so are memories that came only from it). Memories the person wrote or edited have a `settings` source and are never flagged.

### 3.3 Recall over past chats

| Option | Index | A hit cites | Cost |
|---|---|---|---|
| **A. As today** | one transcript per chat, chunked by line | the chat | none |
| **B. Per-message chunks in `dn-knowledge`** (recommended) | each finished user and assistant message is a chunk, split only when long, carrying message id, conversation id and character range | the message, and the exact span | a re-index of chats; more, smaller chunks |
| **C. A separate append-only turn store, funes-style** | raw turns in their own tables, own indexes | the turn | a second search stack to keep, and append-only fights ADR-0013 §5 and ADR-0022 |

B reuses the one retrieval service ADR-0020 §5 asks for. A message is a natural unit for the people who'll read the result, and the message id makes a hit checkable the same way as a memory's quote.

### 3.4 How recall reaches the model

| Option | Behaviour |
|---|---|
| **A. Inject retrieved items every turn** (what ADR-0020 §4.1 describes for items beyond the profile) | Spends context and cache on guesses; the model can't say why an item is there. |
| **B. One pulled tool, cited results** (recommended) | A `recall` tool (extending today's `search_chats`) returns memory items and past messages together, each with its kind, date, chat title, conversation id, message id and quote or excerpt, rendered as untrusted data. The frozen profile stays in the prefix. |

B matches how `search_chats` already works, and the citations let the answer link to the message. If B is accepted, ADR-0020 §4.1's sentence on per-request retrieval is amended to say items are pulled.

### 3.5 Reranking

| Option | Behaviour |
|---|---|
| **A. None** (today) | RRF order only. |
| **B. A local cross-encoder over the fused top 30** | Run through `dn-inference` with a small reranker model from the catalogue. Adds latency per call. |

**Decide by measurement (§6), not now.** B is adopted only if it raises recall on the cases below by a margin the owner accepts for its latency, and only if `dn-inference` can run it without a new dependency. If it needs one, that comes back to the owner first.

## 4. Decision

1. **3.1 B:** `memory_sources` gains `quote TEXT`, `quote_start INTEGER`, `quote_end INTEGER` (characters in the message's text as extracted), and `matched INTEGER` (1 for the excerpt the quote was found in). Extraction stores the quote it already checks. Existing rows keep `NULL`, shown as "No quote kept (made before this version)". *Implemented without `matched` (#1773):* only the source the quote was found in keeps one, so a quote already marks it; slice 3 or 4 may add a marker to tell a quote cleared by redaction from one made before quotes were kept.
2. **3.2 C:** a source check runs when Why opens, when the profile is rebuilt, and before recall returns an item. It looks up the message and re-runs the quote check on its current text. Results are **Found**, **Source changed** or **Source gone**. Flagged memories leave the profile and recall until the person keeps (the quote is cleared and the item gets a `settings` source) or deletes them. Regenerate and edit don't delete memories; they lead to the flag. *Implemented for Why, the list and the profile (#1769), and for `recall`, which leaves out every flagged item it would return (#1768). A memory with a `settings` source (added, edited or kept by the person) is never flagged; a message counts only while the chat shows it, so with versions on, a version an edit or Retry hid reads as gone until it's chosen again. Of several quoted sources, any that still has its words is enough. One made before quotes were kept is **Source gone** only when no message it came from is shown, and **Source changed** when the only ones left were redacted. Keep is refused while the check says Found. The check reads each chat's shown messages once, without their content; a frozen profile keeps a stamp of its source chats and checks again only when one changed. A quote is shown only while its message is there and not redacted, and a redacted message's quotes are cleared (ADR-0022) by one statement that runs after an origin removal, in the same transaction as the undo copy of a delete and a restore (#1819), and before Export, whose read then leaves out the quote of any message redacted since (#1823); Why also hides and clears them as it reads.*
3. **3.3 B:** chats are indexed per message in `dn-knowledge`, with message id, conversation id and character range per chunk. The `transcript()` file form is retired once the re-index finishes (no two indexes kept side by side).
4. **3.4 B:** one `recall` tool, with cited results.
5. **3.5:** decided by the eval in §6.
6. **Why shows the quote** and opens the chat at the message, with the span highlighted where the message is still there.

## 5. Storage, privacy, encryption and Delete all

- **Where:** the main database, in each crate's own tables (`memory_` for sources, `knowledge_` for chunks). Encrypted with SQLCipher where the keychain allows (ADR-0038). No new file, no new key.
- **Size:** quotes are at most one sentence per source (well under 1 KB). Per-message chunks add rows, not text: the same words are indexed, split differently. Embeddings dominate: nomic v2's 768 dimensions at 4 bytes are about 3 KB per chunk. A person with 50,000 messages adds roughly 150 MB of vectors if every message is embedded, compared with fewer, larger transcript chunks today. Embedding stays optional, as today (BM25 only without the model).
- **The quote is a copy of the person's words, so it follows the message.** It must go when the message goes:
  - **ADR-0022 redaction or expiry** of a message clears the quote on every source pointing at it (the memory then shows **Source changed**), and the memory inherits the message's origins as today.
  - **Chat deletion and purge** remove the sources, quotes included, as today.
  - **Incognito chats** are never extracted or indexed, as today.
  - **Delete all local data** already empties `memory_sources` and the knowledge index; the new columns and chunks go with them. `VACUUM` and the WAL truncate already follow.
- **Export** (Memory › Export) includes the quote with each source, since it's the person's own data.
- **Sync:** I found no syncing of memory tables in `dn-sync` today. If memory sync is added later, quotes travel with their sources and follow the same tombstones.
- **Third-party content:** a quote from a received mail or a tool result is third-party text. It's shown in Why marked as such and rendered as untrusted, like the excerpt it came from.

## 6. Eval cases

Measure before adopting each step; record results with the PR that implements it.

**Memory extraction (`dn eval memory-extract`, new checks):**
- **Quote kept and true:** every stored memory has a quote that the quote check finds in its `matched` source message.
- **Quote supports the fact:** cases where a real quote sits beside a different fact ("I used to live in Lyon" quoted for "lives in Lyon"), scored as unsupported. Today's check passes these; the case measures how often.
- **Several excerpts:** the quote is in the second of two cited excerpts, and `matched` points at it.
- **Normalisation:** Persian and Arabic letter and digit forms, curly quotes, line breaks.

**Source check (new unit and integration cases):**
- message edited (quote gone) gives **Source changed**; message removed by regenerate gives **Source gone**; ADR-0022 redaction gives **Source changed**; chat deleted removes the memory as today; a memory the person edited is never flagged.
- Flagged memories are absent from the profile and from `recall`.

**Recall (`dn bench-search` and `dn eval longmemeval`):**
- Per-message chunks against transcript chunks, BM25 only and hybrid, on the existing passage and memory sets, plus LongMemEval retrieval: recall@5 and whether the top hit names the right message.
- The same with the reranker on the fused top 30: recall@5, and latency per call on a typical laptop and on a Node.
- Memory items and messages together in one `recall` result: whether the right item or message is in the top 5.

## 7. Implementation slices

Each is one PR with its own tests, in this order:

1. **Store the quote.** `memory_sources` migration; extraction stores quote, range and `matched`; export includes it; the new memory-extract checks.
2. **Why shows it.** `memory_why` returns the message id, quote and range; the UI shows the quote and opens the chat at the message.
3. **Source check.** The check, the **Source changed** / **Source gone** flags, keep or delete, exclusion from the profile; the regenerate and edit path stops leaving dangling sources unflagged (#1769).
4. **Follow redaction.** ADR-0022 redaction and expiry clear quotes.
5. **Per-message chat index.** `dn-knowledge` chunks with message ids; re-index; `search_chats` results cite the message; retire the transcript form; bench and LongMemEval numbers.
6. **One `recall` tool.** Memory items and messages, cited; ADR-0020 §4.1 amended (replaces the unwired per-request retrieval, #1768). *Built for memory items (#1768): a pulled tool, offered with memory on and not in an incognito chat, whose results are labelled after the turn's profile labels (`M<n>`), cited and recorded as used like profile items. Its results reach the model only in the turn that asked: a later turn reads a note in their place, so labels never meet and a memory deleted or flagged since isn't sent again. The running summary holds that note too, never what was recalled, and recalled items aren't suggested again as new memories (#1837). ADR-0020 §4.1 is amended. Past messages join it with slice 5; until then they're found with `search_chats`.*
7. **Reranker trial.** Only if `dn-inference` can run one with no new dependency; adopt on the §6 numbers.

## 8. Decisions on the questions left open

- **Message versions on by default** (which would make **Source gone** rarer) is decided separately, not in this ADR.
- **No background source check.** The three check points in §4.2 (Why, profile rebuild, recall) are enough.
- **No notification for a flagged memory.** The Memory page shows a count of flagged memories; nothing else alerts the person.
