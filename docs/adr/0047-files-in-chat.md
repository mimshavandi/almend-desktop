# ADR-0047: Files in the chat: a request for a file gives a file card with Download, made from typed data

**Status:** Accepted (owner, 2026-12-27) · **Date:** 2026-12-27 · **Deciders:** project owner, lead · **Extends:** [ADR-0024](0024-artifacts-target-architecture.md) Amendment A (the typed documents and their writers), [ADR-0034](0034-inline-blocks-a2ui.md) (a card that is data in a message, drawn from a tool call) · **Follows:** [ADR-0013](0013-plugin-api.md) §5 (purge and "Delete all"), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0027](0027-storage-housekeeping-and-retention-limits.md), [ADR-0038](0038-local-data-encryption.md) · **Issue:** #1771

This is a design. Nothing is built, and no code changes with this document. The card's design is in the project's design system, entry `FileCard`.

## Context

Someone asks for "an Excel sheet". Today the answer is a React page in the artifact pane with a "Save as Excel file" button, and clicking it raises a permission prompt ("This artifact asks to: Save a file where you choose"). The person wanted a file, and got an app and a prompt.

Why it goes that way, from the code on `main`:

- **No tool hands over a file.** The model's tools are the artifact tools (`artifact_create`, `artifact_update`, `artifact_rewrite`, `artifact_view`, `artifact_guide`), the data tools and the like. A chat message holds text and images only (`ContentPart::Text` and `Image`).
- **The only route is a page that saves.** An artifact page can ask for the `files.save` capability. The pane's Export menu can write the typed documents (Amendment A) as files, but only from an artifact the person has open.
- **The tool description points that way.** `artifact_create` lists `xlsx` (SheetJS) and `papaparse` among the bundled libraries, so "make an Excel file" becomes "write a page that builds an xlsx".
- **The writers don't exist yet.** Amendment A plans `.docx`, `.xlsx` and `.pptx` from typed documents (`dn-office`) and PDF through a print path or `krilla` (Amendment B). `dn-docs` today only reads documents. The `doc` and `slides` types are on `main`; the `sheet` type is #1682 and the slides editor and exports are #1743.

The owner's request: when someone asks for a file, the file appears in the chat as a card with the type's icon, the file name and a Download button. Nothing else on the card.

## Decision

### 1. A new tool, `file_create`, that takes data and never code

The model calls `file_create` with:

| Field | Meaning |
|---|---|
| `type` | one of the types the app can write right now (§3): `csv`, `xlsx`, `pptx`, `docx`, `pdf` |
| `name` | the file name without its extension; the extension comes from `type` |
| `document` | the typed document for that type (below) |

- **`csv`:** `{ "columns": [..], "rows": [[..], ..] }`, text and numbers only.
- **`xlsx`:** a `sheet` document, validated by the Sheet type's own validator (#1682).
- **`pptx`:** a `slides` document, validated by the Slides validator.
- **`docx` and `pdf`:** a `doc` document, validated by the Doc validator. PDF is the same document with a different writer.

The model never writes code, markup or bytes. The host validates the document with the artifact type's own checks, builds the file once in memory to prove it builds, and answers with the file's name and version, or a list of problems the model can fix (the same shape as an invalid artifact write).

**How the writer is chosen.** A fixed table in the host: `csv` → a small writer of our own (RFC 4180, no new dependency); `xlsx`, `docx`, `pptx` → the `dn-office` writers of Amendment A; `pdf` → the Amendment A/B PDF path. There is no fallback between writers: a type is offered in the tool's schema only when its writer exists in this build, so a model is never offered a file the app can't make, and a type without a writer is refused by name.

**Limits.**
- One call carries at most 24,000 characters of document, the same cap as one artifact write (#1177), and the message names the split when it is exceeded (open question 3).
- At most 25 MB of output per file, 5 files per answer, 50 files per chat; each of these is a visible error to the model.
- Names go through the same allow-list as every save (`save_name`: letters, digits, space and `-_.()`, at most 100 characters, no Windows device names). The name is checked on the stem; the extension is ours.

**Files from tagged content.** A document written after a tool result with a ruled origin carries that origin, like any model output (ADR-0022 §2).

### 2. The card is drawn from the tool call, so there is no new message content kind and no new table

A file card is the model's `file_create` call plus its result, drawn as a card in the answer, the way an artifact card is drawn from `artifact_create` and an inline block from `show_block` (ADR-0034 §1: "stored with the message that made it").

- **Nothing in `dn-core` changes.** `ContentPart` stays as it is. This matters because `dn-core` types are contracts.
- **The document is the call's argument.** It is stored with the assistant message, so it goes where the chat goes: deleted with the chat, with "Delete all local data" and with an incognito chat, and it syncs with the chat like any message.
- **No bytes are stored.** The file is built again from the document on each Download. There is no folder of generated files to purge, and the only plain copy is the one the person saves.
- **Versions.** Calling `file_create` again with the same type and name in the same chat is the next version of that file. The card of the newest version shows `v2` (shown only when there is more than one); the older cards stay in their messages and can still be downloaded. At most 20 versions of one name per chat. There is no patch call in v1: a new version is a whole document.
- **States, derived and never stored.** *Generating:* the call is in flight. *Ready:* the result says it built. *Failed:* the result is an error; the card shows one short line and the model gets the problem list. *Missing:* the document is gone, which happens when an origin expired it (§4); the card says "This file is no longer here."

The alternatives, and why this one:

| Option | For | Against |
|---|---|---|
| **A. The document in the message; bytes built at Download (this ADR)** | No new store, no new content kind, no new purge path; encrypted with the database (ADR-0038); versions and sync come with the message | Download takes the time to build (seconds for Office, longer for a big PDF); an app update can change the bytes of an old file, never its data |
| B. A new `ContentPart::File` and a file store | An explicit part; a size could be shown | Changes a `dn-core` contract; a new store to trim, purge, encrypt and sync; the owner dropped the size from the card |
| C. Bytes in a `chat-files`-style folder | Download is a copy | Plain on disk (ADR-0038 §3 leaves chat files out); a new purge path in ADR-0013 §5 and ADR-0027; a "missing" state for a file the person never touched |

### 3. The order

Each step is its own PR, with its tests and an eval run, and the tool's schema lists a type only once its writer has landed.

1. **`csv`, end to end:** the tool, the card, Download, the guidance (§5) and the eval cases (§6). No new dependency.
2. **`xlsx`,** with the Sheet type (#1682) and its writer (`rust_xlsxwriter` as listed in Amendment A.10).
3. **`pptx`,** with Slides (#1743).
4. **`docx`,** with the Doc writer (Amendment A3).
5. **`pdf`,** after the PDF path of Amendment A/B is decided and built.

Until a type's step lands, asking for it still gets the best honest answer the model can give in text, with no file card and no artifact pretending to be one.

### 4. Download: the app's own button, a native dialog, no artifact permission

- **Download is the app's own button on the app's own card,** not an artifact page asking for a capability. There is no permission prompt. The host builds the file, shows the native save dialog with the name filled in (the rule of `files.save`: the host shows the dialog, writes the file, and no path ever reaches the page or the model), writes it through the same safe write (`write_marked`: a temporary file moved into place when complete, with the downloaded mark set), and the type fixes the extension, so no executable name can occur.
- **Nothing runs a Download except a click.** No tool, job or model can start one, and the file is never opened automatically.
- **A file built from ruled-origin content** (ADR-0022) asks for the per-export confirmation Amendment A.4 describes, naming the service, and its document expires with the content (30 days). The card then reads as missing.
- **Exported files aren't tracked afterwards:** once saved, the file is the person's copy.

### 5. This replaces the "artifact with a save button" nudge

- **`artifact_create`'s description** stops listing `xlsx` and `papaparse` as a way to make a file. It says: "If the person asks for a file (a spreadsheet, a document, a presentation, a PDF, a CSV), use `file_create`. Make an artifact only for something they will use or edit in the app."
- **`file_create`'s description** says the converse: a file is data for a file card, not a page.
- **The bundled libraries stay** for artifacts that need them (a tracker that imports a CSV), and an artifact page can still ask for `files.save` for its own Export button. Both are for what an app does, not for answering a request for a file.
- **The artifact guides and the guide router** gain a short rule with the same words. The local guide stays under its length limit; the tool description does the work for models that get no preloaded guide.
- **A correction counts.** If the chat holds an artifact and the person corrects the request to a file ("I meant an Excel sheet"), the answer is a file card, and the artifact stays as it was.

### 6. How we check it

An eval set next to the scope cases (#1730), graded on the tool calls the model makes, not on its words:

| Prompt | Must give | Must not give |
|---|---|---|
| "Make me an Excel file of my December expenses" | one `file_create` call, `type` `xlsx` | `artifact_create` |
| "Can you make a CSV of these numbers?" | `file_create`, `csv` | `artifact_create` |
| "Put that in a Word document" | `file_create`, `docx` | `artifact_create` |
| After an artifact: "I meant an Excel sheet" | `file_create` | `artifact_update` or `artifact_rewrite` of the first artifact |
| "Make me a budget tracker app" | `artifact_create` | `file_create` |
| "What file types can you make?" | words only | any call |

Cases for a type are added with its step in §3, and run before and after on the same small local model as the scope cases, with the numbers in the PR.

### 7. Threat model

| Risk | Answer |
|---|---|
| The model smuggles code into a file | It writes a typed document, never markup or code; the writers escape every string (Amendment A.4's hostile-text tests apply), and the file is built by our code |
| A spreadsheet cell runs as a formula | An `xlsx` text cell that starts with `=`, `+`, `-` or `@` is written as a string cell (Amendment A.4). The `csv` writer prefixes such a text cell with a single quote, and the tool result says so; numbers are never changed |
| A file name does harm | `save_name`'s allow-list, our extension, the host's dialog; the page and the model never see a path |
| A file is saved or opened without the person | Only a click on Download saves, and nothing opens a saved file |
| Content that should have expired stays | The document sits in a message, so ADR-0022's sweep already covers it; a file built from tagged content is confirmed at Download and expires with its origin |
| A large document slows or freezes the app | The 24,000-character cap, a 30-second build limit (the export rule), and a visible error |
| Stored plain on disk | No generated bytes are stored; the document is in the encrypted database (ADR-0038) |

## Consequences

- **A request for a file gives a file.** The person sees a card in the chat, clicks the icon, and chooses where to save.
- **No `dn-core` contract changes.** The tool, the card and the guidance are new; the message and the store are unchanged.
- **The writers are on the critical path.** Only `csv` can ship before Amendment A's writers do; the rest wait for them, and the order in §3 says so.
- **Download takes a moment** for large files, since the bytes are made on demand.
- **ADR-0027 gets one line when this is built:** the file document lives in the message, so the tool ledger's argument trimming never touches it (the ledger and the message hold separate copies).

## Decisions (owner, 2026-12-27)

The seven questions, each with the owner's answer. All seven went the way the suggestion said.

1. **Document in the message, or bytes in a folder?** **Decision: the document in the message** (this ADR). The cost is build time at Download; the gain is no store, nothing to purge, and encryption for free.
2. **Version key.** **Decision:** Same type and name in the same chat, at most 20 versions. A different name is a different file.
3. **Documents over 24,000 characters.** **Decision:** The same cap as artifact writes in v1, with the error naming the split. Measure real requests before adding an append call.
4. **PDF from a sheet or slides.** **Decision:** `pdf` takes a `doc` only. A sheet or a deck as PDF comes later, if asked, from the pane's Export.
5. **A formula in `csv`.** **Decision:** The single-quote prefix on text, said in the result, rather than refusing the cell.
6. **Sync.** **Decision:** The document syncs with the message like any tool call. On another computer Download builds the same file there.
7. **An artifact turned into a file.** **Decision:** The pane's Export stays as it is, and the model uses `file_create` with the data it already has when someone asks in chat.

## Action items

1. Design System: `FileCard` (done, with the correction case).
2. Step 1 of §3: `file_create` for `csv`, the card, Download, guidance and the eval cases (#1771).
3. Steps 2 to 5 as their writers land (#1682, #1743, Amendment A3, the PDF path).
4. Add the one line to ADR-0027 §3 when step 1 is built.
