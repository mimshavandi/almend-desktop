# ADR-0022: Data origin and retention: data read from a connected service carries its origin, expires, and goes when access goes

**Status:** Accepted (owner, 2026-11-29); amended 2026-12-02 (§4a); Amendment A (§7, add-ons): Accepted (lead, by the owner's delegation, 2026-12-10); amended 2026-12-10 (§3b, searching again, owner); amended 2026-12-19 (§2a, a message sent from an inline block) · **Date:** 2026-11-29 · **Deciders:** project owner, lead · **Extends:** [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0007](0007-local-storage-and-secrets.md), [ADR-0014](0014-demios-node.md), [ADR-0018](0018-connect-catalogue.md), [ADR-0020](0020-agent-runtime.md) (§4) · **Issue:** #484 · **Design:** [data-origin.md](../design/data-origin.md)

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
- **Rules are declared per catalogue entry** (owner, 2026-11-29). Mail and calendar from Google and Microsoft have them on. Other services have them off, unless their own terms require them; turning a rule on for an entry is a catalogue change, reviewed and signed like any other.
- A stored row carries an **origin set**: for each origin, the time of the **oldest** content from it in that row (`first_at`). Rows read from no ruled origin carry an empty set, which costs nothing.
- The types live in `dn-core` (`origin` module). Changing them is a contract change under this ADR.

### 2. Derived content inherits the origins of everything it was made from

- **Within a run** (one turn of the agent loop), once a tool result with an origin has been read, every message the run writes after it inherits that origin: the answer and later tool-call arguments may quote it.
- **Stored content passes its origins on.** A tool or context step that reads stored rows returns the union of their origins, and the run inherits it as if a connected service had answered. This covers:
  - built-in tools: past-chat search, memory retrieval, knowledge search, artifact reads;
  - the context assembler's compaction summaries;
  - the memories, artifacts and past messages it puts into the prompt.
  Without this, an answer quoting old mail through past-chat search would be stored untagged and never expire.
- **The person's own messages never inherit.** We don't guess what a person typed or pasted. Text the person copies out of a mail into their own message is theirs, and Google's terms don't reach it. The one exception is a message sent from an inline block (§2a).
- **Across stores**, anything made from tagged content takes the union of its inputs' origin sets, keeping the oldest `first_at` per origin:
  - a memory from its source messages;
  - an artifact version from the run that wrote it;
  - a job's held approval from the run that queued it;
  - an index chunk from the message it indexes;
  - a ledger entry from its capability's origin.
- **Edits keep origins.** Editing a tagged memory or making a new artifact version from a tagged one keeps the earlier origins; only deleting the item clears them. An Undo never restores content whose origin was removed or expired during its window.
- **Mixed content isn't split.** A row with several origins follows all of their rules: it expires at the earliest `first_at + max_age` among them and is purged when any one of them is revoked. A memory built from a chat message and a mail is treated as mail.

### 2a. Amendment (owner's decision in [ADR-0034](0034-inline-blocks-a2ui.md) §9.6, accepted 2026-12-18; written 2026-12-19): a message sent from an inline block inherits the origins of the message that held the block

A button or form in an inline block is written by the model, yet pressing it sends a message that enters the chat as the person's own. If that message carried no origin, a block written after a mail result could put the mail's content in its label, and one click would turn it into an untagged message that escapes expiry and revocation. So:

- A message sent from a block takes the origin set of the message that held the block, as if the run that wrote the block had written it. This covers typed form values too, because the form's labels are model-written and sit next to them.
- The labels the model wrote (a button's text, a form's title and field labels) reach the model as quoted, untrusted text through the untrusted renderer ([ADR-0020](0020-agent-runtime.md) §1); only the typed values count as the person's.
- It is stored with a `from_block` marker (ADR-0034 §5 rule 4). The marker does not change the origins; it tells the history and the model that the model-written parts of the message are quoted, untrusted text. It never reaches a top-trust path (memory writes, approvals, settings).
- Cloud consent (§4) applies to the message like any other tagged content.
- Every other message of the person's still never inherits.

### 3. Expiry and purge remove content, not history

- **Expiry:** a sweep runs at start-up and then every hour, on every device and the Node. It removes the content of every row whose origin rule has a `max_age` that has passed. Every runtime computes the same answer from the same `first_at`, so the sweep needs no network.
  - **Clock:** `first_at` comes from the sync clock (the hybrid logical clock, never lower than any time already seen), not the bare wall clock. The sweep compares against the highest time this runtime has seen, which never goes backwards. Setting a device's clock back can't keep content alive, and the Node's sweep still runs on its own clock.
- **Revocation:** these all revoke the origin:
  - disconnecting the server;
  - removing it, once its Undo window ends;
  - signing out;
  - a refresh refused with `invalid_grant` or a 401, which revokes at once with no Undo window.

  While a removal's Undo window is open, the origin's tools can't be called and its content can't go to a cloud model. The revocation is a synced record, so every device and the Node purge the origin's rows at once, and so does any device that comes online later. Reconnecting starts a new origin generation (the highest known plus one, merged across devices), and earlier content stays gone. Once a generation is revoked, a change carrying it is refused when it arrives, so an offline device can't bring it back.
- **What removal means per store:**
  - Where a row can go without breaking anything, it is deleted: memories, index chunks, held approvals, ledger output.
  - Where a row holds a place in a history (a chat message, an artifact version), its content is replaced by a short marker ("Removed: this came from Gmail and is kept for 30 days."). The row and its id stay, so chats and version chains keep their shape. Chats are never deleted whole for this (owner, 2026-11-29).
  - Deletions and redactions sync, carrying no content. Redaction wins over any edit, whatever order they arrive in.
  - **Sync's own copies go too.** Sync's logs, queues, conflicts and snapshots hold the content of every change, on devices and on the Node. Each change records its origins in its unencrypted metadata. Removal drops the matching log entries, inbox and outbox rows and conflicts, then makes a new snapshot without them.
  - **On disk:** the stores turn on SQLite's `secure_delete`, which also covers the full-text index tables, and checkpoint the write-ahead log after a sweep, so deleted text doesn't stay in free pages. Copies the app can't reach (Time Machine, iCloud or other OS backups) are named in the privacy text.
- Redacting a message also redacts every copy of it: the index chunk built from it, and memories whose only sources it was. That is the same cascade ADR-0020 §4.1 already uses.

### 3b. Amendment (owner, 2026-12-10): expired content can be searched for again, never rebuilt from what was kept

An earlier proposal kept the Gmail message or thread id in the marker so a removed message could be opened again. The owner rejected it: no id or other data from the service is kept past its rule (#484). Instead:

- **What the marker keeps.** A chat message whose content expired keeps only:
  - the origin id it came from (`mcp:<server>`), as a checked id with no free text;
  - its own place and time in the chat, which it already had.

  No subject, sender, snippet, label, id or other text from the service is kept. A message removed because access ended (revocation) keeps no origin at all. When access to a service ends, every marker of that service loses its origin too. This applies to chat messages only; other stores keep their plain markers.
- **Searching again.** Only when the person asks, the app builds a search of that service:
  - from the person's own words in the chat near the removed message (letters and digits only, so nothing they wrote becomes a search operator);
  - limited to about 7 days either side of the message's time.

  The search runs like any tool call: approval, the ledger, and an origin stamp taken when it starts. Nothing runs by itself, on a schedule, or for all chats at once.
- **Putting back.** The matches wait in memory until the person chooses, one item per thread or event. What they choose goes right after the marker as the search's tool call and its result. The model reads the matches as someone else's text, like any tool result. Both messages carry the origin stamped when the search ran, so they start a new 30-day period. The marker stays.
- **A whole chat or project.** The person can search again for every removed message in one chat or one project in one run, up to a fixed number of searches per run (#732). Every message is planned before any search runs. A message that can't be searched (nothing the person wrote nearby, a service that can't be searched again) is skipped and reported with its reason. Messages that would send the same search share it. If a search fails partway, the run keeps none of its matches. The matches come back grouped by message for review before anything is put back.
- **Refusals.** A search is refused when the service is no longer connected, its sign-in has ended, or its access was revoked (the marker then has no origin left).
- Services that can be searched again: Gmail and Google Calendar.

### 4. Consent before tagged content goes to a cloud model

- Connecting an entry whose rule has `cloud_consent` asks, besides sign-in: "Allow what <service>'s tools read to be sent to your cloud chat model?" The prompt says the provider keeps requests under its own terms, including caches and logs. We never ask a provider to cache longer than its default.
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
  Only cloud needs consent. A remote endpoint on localhost (Ollama) counts as local only once the person has confirmed it answers by itself (§4a).
- Memory extraction already sends third-party content only to a local model (ADR-0020 §4). Tagged content counts as third-party.

### 4a. Amendment (owner, 2026-12-02): a server on this computer or the network can send requests on to the cloud

A server at a local address doesn't always answer by itself. Ollama's cloud models, a LiteLLM proxy or a company gateway on `*.internal` take the request on to a cloud provider. Counting such a server as local would send a service's content to the cloud without consent. So:

- **A model counts as local only when Almend knows it answers there:**
  - one that runs in Almend (the built-in engine);
  - or one on a server the person confirmed doesn't send requests on.
- **Ollama's cloud models count as cloud**, on any server: a model whose name ends in `-cloud` (or `:cloud`). Ollama runs them on its own cloud.
- **Any other server at a local address is asked about once**, when it's added: an Ollama server, LM Studio, or any OpenAI-compatible server.
  - The question: "Does this server send requests on to another service?" The answers are **No, it answers by itself** and **Yes, it passes them on**.
  - Until it's answered, the server counts as cloud.
  - The answer is saved with the server and can be changed on its row.
  - Servers added before this amendment count as not answered.
  - The answer belongs to the server's address. Changing the address resets it. A named host (`nas`, `*.local`) can later resolve elsewhere, so confirming one trusts it by name. The question says so, and suggests the IP address instead.
- **A server at an address that isn't local** counts as cloud, as before.
- What counts as cloud needs consent as §4 says. A server the person said forwards needs it just like a cloud provider.
- **Tests:** an Ollama `-cloud` model, an unanswered server and a server marked as forwarding each count as cloud for consent. A server confirmed as answering by itself and the built-in engine each count as local.

### 5. No content outside the person's own copies

- Logs, diagnostics, crash reports and any future support bundle never contain message, tool or artifact content of any origin. Error text from services is cleaned and capped, as Connect sign-in already does.
- The person's own exports (memory export today, chat export later) may include tagged content, marked with its origin. Google's terms require that people can export their data while it is stored.
- Nothing tagged is used for feedback, evaluation datasets or training.

### 6. Where each part is built

- **W-tools:** the dn-core contract, dn-store (messages, tombstones, the sweep runner), the ledger (dn-tools), dn-jobs, the Connect side (the `data_rules` field, consent, revocation triggers) and the runtime checks.
- **W-artifacts:** dn-memory, dn-artifacts and the knowledge index.
- **Sync** (the revocation collection, redaction of append-only records): the sync owner, against the shape in the design note.
- **The contract both sides build against** is fixed in the design note (§2): the types, and one pair of functions per storing crate. The two sides can then work in parallel.

### 7. Amendment A (accepted by the lead, by the owner's delegation, 2026-12-10): add-ons read a ruled origin only with a grant, and what they keep from it carries its origin

Until now an add-on never got content of a ruled origin: its tool calls to such a server were refused, and chat text holding it reached the add-on as a "Left out" marker. The meeting brief and mail triage add-ons need Gmail and Calendar, so this amendment says how an add-on gets them without the content escaping these rules.

- **A grant per add-on and origin.** An add-on reads a ruled origin's content only after the person allows it, for that add-on and that service. Its consent screen asks when the add-on's permissions reach the origin: a listed tool of that server, or chats holding its content. The screen names the service and its rule (kept 30 days, removed when the service or the grant goes). Without the grant, nothing changes: the refusal and the marker stay. The grant doesn't include cloud consent (§4): that stays per origin, as for chats.
- **The host tags the add-on's run.** Add-ons run in the app's process and can't be trusted to carry tags themselves. So the host keeps, for each add-on run (a tool call, a job run, a view drawn), the union of the origins of everything it handed the add-on in that run: tool results, chat text, memories, rows of the add-on's database. Each write through the host in that run carries them:
  - its memories;
  - its held calls;
  - the result its own tool gives back to a chat, which then tags the chat's run as in §2;
  - the rows its database statements write.

  A write carrying an origin generation already revoked is refused (§3).
- **The add-on's database holds tags it can't see.** The host keeps a tag per row the run writes, in a table of the same database file. The add-on can't read or change that table. A statement that reads tagged tables tags the run with their origins. Settings, secrets, files and network calls can't hold tags, so they're refused in a tagged run, with a message naming the service.
- **A model run in a tagged run** needs the origin's cloud consent when the add-on's model is in the cloud, like a chat turn (§4).
- **Removal reaches the add-on's copies:**
  - expiry and revocation of the origin (§3) remove its tagged memories, held calls and database rows like any other store;
  - taking the grant away, or removing the add-on, removes only that add-on's copies. Content elsewhere stays, and nothing is revoked.
- **What the host can't see.** An add-on can keep content in its own process memory between runs, and the host can't reach it there. Two things limit this:
  - only reviewed add-ons are offered a grant;
  - an add-on is stopped and started again when a grant it used is taken away, or its service is revoked.
- **Held approvals inherit their run's origins** (§2 already said so; this is now built with the rest). A held call of a revoked origin is removed, and an approved one of an origin without the grant is refused.
- **Add-ons are not sandboxed.** They run in the app's process (ADR-0013 §1). A malicious add-on can reach everything the app can, including what the host keeps from it. The grant and the tags limit what a *well-behaved* add-on does with ruled content and make it removable; they don't contain a hostile one. The protection against that is review, signed builds and the CI bans (below), not the grant.
- **Further rules (amendments 1–7, 10 and 11).** Amendments 8 and 9 are tracked as issues (#712: a removed grant deletes the tagged copies on every device and the Node; #713: a token check at least every 24 hours, with `invalid_grant` revoking).
  1. **Tools on other servers.** In a tagged run, a call to a tool on a server other than the origin's own is held for an answer that names the origins, or refused for a job. A tool that isn't read-only never runs without that answer.
  2. **A tag only sticks.** Once an instance has been given content from origin O, all its later runs are tagged with O until the process restarts. Revoking O disables the add-on until then, since the host can't see what the process kept. CI rejects mutable globals (`static mut`, `Mutex`/`RefCell` statics, `OnceCell` holding state) in add-on crates that hold a grant.
  3. **Notifications, views and jobs.** `notify()` in a tagged run takes only fixed host text, never content. A view document rendered in a tagged run is never cached. Job records and outputs carry the run's origins and are removed like memories.
  4. **Logs.** Log lines and panic text from a tagged run are replaced by a fixed code. §5 covers add-ons.
  5. **Tags on the add-on's database.** A tag is only ever widened, and only deleting a row clears it. A full-text or virtual table is refused unless every shadow row is tagged. `secure_delete` and the WAL checkpoint apply to `plugin.sqlite3`, so a deleted row doesn't stay in the file or the log.
  6. **`chats_read` is desktop-only.** A grant reached only through `chats_read` is honoured on a desktop only. A Node refuses it with `not_asked` until §6a of ADR-0014 is amended to say how a Node gets chats.
  7. **Cloud consent travels with the grant.** Each `origins` entry in `dn-addon-consent` carries `cloud: bool`, and a missing entry means no consent. The consent stack in W-inference's branch must add this field before its PRs open.
  10. **Which providers can be offered consent.** Cloud consent for a ruled origin is offered only for providers whose API terms exclude training on inputs, and the prompt names the provider.
  11. **What "reviewed" means.** An add-on is offered a grant only if its build's signed manifest carries `ruled_origins: reviewed`, which is set after a named checklist kept in the repo. Reviewed isn't a claim that the add-on is safe against a hostile author; it says the checklist was done for that build. For static add-ons the marker's trust root is the signed app build (ADR-0013 §1). A separately signed list of reviewed add-ons is required before any add-on can be loaded from outside the build (#748).
- **Tests:**
  - the no-leftovers test (test 6) also covers an add-on's memories, held calls and database rows, after a disconnect and after the grant is taken away;
  - a tagged add-on run is refused a cloud model without consent;
  - a settings write in a tagged run is refused;
  - an add-on without the grant still gets the marker;
  - a tagged run's call to another server's tool is held, or refused for a job; a `notify()` with content is refused; a view from a tagged run isn't cached;
  - after content from O, a later run of the same instance is tagged with O; revoking O disables it; a full-text table with an untagged shadow row is refused; a statement run in a tagged run leaves no deleted row in the file after a checkpoint;
  - a Node refuses a `chats_read`-only grant with `not_asked`; a consent entry without `cloud` is no consent.
- **Where it's built:**
  - W-tools: the run's tag in the app's host, stamping, the removers, and the held approvals.
  - W-inference: the host API (`ToolResult` carries origins), the grants table in dn-addons, the add-on database's tags and its removers.

## Tests that prove each rule

Each rule has a test that fails if the rule breaks. The design note lists them per crate. In short:
1. A tool result from a ruled origin is stored with its origin. Every later message of the same run inherits it, and so does a run that reads tagged rows back (past-chat search, memory, compaction). The person's messages don't, except a message sent from an inline block, which takes the origins of the message that held the block (§2a).
2. A memory, an artifact version, a held approval, an index chunk and a ledger entry made from tagged content carry the union of origins with the oldest `first_at`.
3. At `first_at + 30 days − 1 minute` nothing is removed. At `+ 30 days`, every store has redacted or deleted the row. A row with two origins goes at the earlier time.
4. Revoking an origin purges its rows in every store at once, including rows that have other origins too. Rows of other origins stay.
5. A revocation record received by sync purges on the receiving device. A device that was offline purges when it next syncs.
6. **The no-leftovers test,** a test of the whole workspace:
   - a unique sentinel is spread through every store and synced to a second device and a Node;
   - the origin is revoked, and separately it expires;
   - the test then searches every table and full-text shadow table on all three databases, including sync logs and snapshots, and finds the sentinel nowhere.
   A clock set back doesn't stop expiry. A revoked generation arriving late from an offline device is refused.
7. With a cloud model and no consent, the tool call is refused and the assembler refuses a request holding tagged content. With consent or a local model, both go ahead.
8. A run's logs at `debug` contain no tool-result text (a sentinel string is checked).
9. Servers without a rule are untouched by all of this.

Searching again (§3b):
- An expired message keeps only its origin, and the database holds none of its content or the service's ids.
- A revocation clears every marker's origin.
- No search runs unless the person asks; a run over a chat or project stops at its limit.
- A search is refused after disconnecting, when sign-in has ended, and after revocation.
- What is put back sits after the marker and expires 30 days after the search.

## Consequences

- Gmail and Calendar can be offered once this is built (#484 gates them). Outlook (#475) needs nothing extra.
- Chats that used mail lose those parts after 30 days. People will see markers where mail was. This is the owner's choice, and the marker says why.
- Every storing crate gains one column (the origin set) and two functions (remove, list present origins). The design note lists every text column per table with what happens to it. Rows without origins aren't touched by the sweep: it uses an index on "has origins".
- Migrations change append-only tables (messages, artifact versions): their triggers allow exactly one change, replacing the content with the marker.
- The consent prompt adds a step to connecting mail. It's one question, asked once per service.

## Alternatives considered

- **Encrypt tagged content with a key per origin and destroy the key on expiry or revocation** ("crypto-shredding"). It removes content without finding every copy. But copies in other forms (memories, summaries, the index, a cloud provider's request) aren't encrypted under that key, so we would need the tags anyway. Rejected for now; it could be added inside dn-store later without changing this contract.
- **Don't store tool results from mail at all.** Chats would lose their context on reload, and answers already quote the mail. Rejected: the 30-day rule keeps chats usable while they matter.
- **Tag at the conversation level only.** Simpler, but one mail read in a long chat would expire or purge the whole chat. Rejected for messages; used only where a row can't be finer (an artifact version).
- **A different rule per provider.** Google's terms are the strictest we know. Applying them to Outlook too costs nothing and gives people one behaviour to learn.
