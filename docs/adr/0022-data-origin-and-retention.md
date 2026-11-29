# ADR-0022: Data origin and retention: data read from a connected service carries its origin, expires, and goes when access goes

**Status:** Proposed · **Date:** 2026-11-29 · **Deciders:** project owner, lead · **Extends:** [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0014](0014-demios-node.md), [ADR-0018](0018-connect-catalogue.md), [ADR-0020](0020-agent-runtime.md) (§4) · **Issue:** #484 · **Design:** [data-origin.md](../design/data-origin.md)

## Context

The app is about to read people's mail and calendars: Gmail and Google Calendar through Google's MCP servers (#474), and Outlook through our own Graph client (#475). What those tools return doesn't stay in the tool call. It is stored and copied:
- in the chat history, as the tool result and the answer that quotes it;
- in the side-effect ledger, as the call's arguments and output;
- in memories taken from the chat, artifacts made in it, job runs and held approvals;
- in the index of past chats;
- on every paired device and the Node, through sync;
- in the request to a cloud chat provider, when the person uses one.

Today none of these copies knows where its content came from, nothing expires, and disconnecting a service leaves everything it returned behind.

Google's Workspace AI Tools Addendum and its user-data policy (#484, with sources) require, among other things:
- derived data ("Google Technical Information": embeddings, memory indexes, profiles, findings) kept no more than 30 days;
- nothing kept after access is disconnected or revoked;
- transfers only for the user-facing feature, with consent;
- no human reading and no training.

The owner decided (2026-11-29) to go further than the text requires:
- stored copies of mail expire after 30 days, as well as derived data;
- everything is purged on disconnect or revocation;
- the same rules apply whichever OAuth app is used (the person's own now, Almend's registered app later).

We also want one mechanism, not one per provider: Outlook follows the same rules, and a later service can choose them in its catalogue entry.

## Decision

### 1. Every piece of stored content read from a connected service carries its origin

- An **origin** names where data came from: one connected service on this account. Its id is the tool server's id for a Connect server (`mcp:<server_id>`), or the built-in connector's id (`plugin:outlook`).
- A **retention rule** belongs to the origin. It comes from the catalogue entry's new `data_rules` field (`"provider_mail"` for Gmail, Google Calendar and Outlook), never from the content. A rule says:
  - how long the content may be kept (`max_age`, 30 days);
  - whether disconnecting or revoking purges it (`purge_on_revoke`);
  - whether sending it to a cloud model needs consent (`cloud_consent`).
  Servers added by hand, and entries without `data_rules`, have no rule. Nothing about them changes.
- A stored row carries an **origin set**: for each origin, the time of the **oldest** content from it in that row (`first_at`). Rows read from no ruled origin carry an empty set, which costs nothing.
- The types live in `dn-core` (`origin` module). Changing them is a contract change under this ADR.

### 2. Derived content inherits the origins of everything it was made from

- **Within a run** (one turn of the agent loop), once a tool result with an origin has been read, every message the run writes after it inherits that origin: the answer may quote it. The person's own messages never inherit: we don't guess what a person typed or pasted.
- **Across stores**, anything made from tagged content takes the union of its inputs' origin sets, keeping the oldest `first_at` per origin:
  - a memory from its source messages;
  - an artifact version from the run that wrote it;
  - a job's held approval from the run that queued it;
  - an index chunk from the message it indexes;
  - a ledger entry from its capability's origin.
- **Mixed content isn't split.** A row with several origins follows all of their rules: it expires at the earliest `first_at + max_age` among them and is purged when any one of them is revoked. A memory built from a chat message and a mail is treated as mail.

### 3. Expiry and purge remove content, not history

- **Expiry:** a sweep runs at start-up and then every hour, on every device and the Node. It removes the content of every row whose origin rule has a `max_age` that has passed. Every runtime computes the same answer from the same `first_at`, so the sweep needs no network.
- **Revocation:** disconnecting the server, removing it (once its Undo window ends), signing out, and a refresh refused with `invalid_grant` or a 401 all revoke the origin. The revocation is a synced record, so every device and the Node purge the origin's rows at once, and so does any device that comes online later. Reconnecting starts a new origin generation: earlier content stays gone.
- **What removal means per store:**
  - Where a row can go without breaking anything, it is deleted: memories, index chunks, held approvals, ledger output.
  - Where a row holds a place in a history (a chat message, an artifact version), its content is replaced by a short marker ("Removed: this came from Gmail and is kept for 30 days."). The row and its id stay, so chats and version chains keep their shape.
  - Deletions and redactions sync, carrying no content.
- Redacting a message also redacts every copy of it: the index chunk built from it, and memories whose only sources it was. That is the same cascade ADR-0020 §4.1 already uses.

### 4. Consent before tagged content goes to a cloud model

- Connecting an entry whose rule has `cloud_consent` asks, besides sign-in: "Allow what <service>'s tools read to be sent to your cloud chat model?"
  - The answer is saved per origin.
  - It can be changed in the server's settings.
  - A local model needs no consent.
- The runtime enforces it in two places:
  - The agent loop refuses to **call** a tool of such an origin while the chat's model is in the cloud and consent hasn't been given. The person sees why and how to allow it.
  - The context assembler (dn-runtime) refuses to **send** a request to a cloud model that contains tagged content without consent. This is the backstop: it covers a chat whose model was switched after the tool ran.
- **Locality** becomes one type in dn-core:
  - on this device;
  - on the local network (an endpoint `is_local_host` accepts);
  - cloud.
  Only cloud needs consent. A remote endpoint on localhost (Ollama) counts as local.
- Memory extraction already sends third-party content only to a local model (ADR-0020 §4). Tagged content counts as third-party.

### 5. No content outside the person's own copies

- Logs, diagnostics, crash reports and any future support bundle never contain message, tool or artifact content of any origin. Error text from services is cleaned and capped, as Connect sign-in already does.
- The person's own exports (memory export today, chat export later) may include tagged content, marked with its origin. Google's terms require that people can export their data while it is stored.
- Nothing tagged is used for feedback, evaluation datasets or training.

### 6. Where each part is built

- **W-tools:** the dn-core contract, dn-store (messages, tombstones, the sweep runner), the ledger (dn-tools), dn-jobs, the Connect side (the `data_rules` field, consent, revocation triggers) and the runtime checks.
- **W-artifacts:** dn-memory, dn-artifacts and the knowledge index.
- **Sync** (the revocation collection, redaction of append-only records): the sync owner, against the shape in the design note.
- **The contract both sides build against** is fixed in the design note (§2): the types, and one pair of functions per storing crate. The two sides can then work in parallel.

## Tests that prove each rule

Each rule has a test that fails if the rule breaks. The design note lists them per crate. In short:
1. A tool result from a ruled origin is stored with its origin. Every later message of the same run inherits it; the person's messages don't.
2. A memory, an artifact version, a held approval, an index chunk and a ledger entry made from tagged content carry the union of origins with the oldest `first_at`.
3. At `first_at + 30 days − 1 minute` nothing is removed. At `+ 30 days`, every store has redacted or deleted the row. A row with two origins goes at the earlier time.
4. Revoking an origin purges its rows in every store at once, including rows that have other origins too. Rows of other origins stay.
5. A revocation record received by sync purges on the receiving device. A device that was offline purges when it next syncs.
6. A purge or redaction never leaves the content in a tombstone, a sync envelope, the FTS index or a memory version.
7. With a cloud model and no consent, the tool call is refused and the assembler refuses a request holding tagged content. With consent or a local model, both go ahead.
8. A run's logs at `debug` contain no tool-result text (a sentinel string is checked).
9. Servers without a rule are untouched by all of this.

## Consequences

- Gmail and Calendar can be offered once this is built (#484 gates them). Outlook (#475) needs nothing extra.
- Chats that used mail lose those parts after 30 days. People will see markers where mail was. This is the owner's choice, and the marker says why.
- Every storing crate gains one column (the origin set) and two functions (expire, purge). Rows without origins aren't touched by the sweep: it uses an index on "has origins".
- Migrations change append-only tables (messages, artifact versions): their triggers allow exactly one change, replacing the content with the marker.
- The consent prompt adds a step to connecting mail. It's one question, asked once per service.

## Alternatives considered

- **Encrypt tagged content with a key per origin and destroy the key on expiry or revocation** ("crypto-shredding"). It removes content without finding every copy. But copies in other forms (memories, summaries, the index, a cloud provider's request) aren't encrypted under that key, so we would need the tags anyway. Rejected for now; it could be added inside dn-store later without changing this contract.
- **Don't store tool results from mail at all.** Chats would lose their context on reload, and answers already quote the mail. Rejected: the 30-day rule keeps chats usable while they matter.
- **Tag at the conversation level only.** Simpler, but one mail read in a long chat would expire or purge the whole chat. Rejected for messages; used only where a row can't be finer (an artifact version).
- **A different rule per provider.** Google's terms are the strictest we know. Applying them to Outlook too costs nothing and gives people one behaviour to learn.
