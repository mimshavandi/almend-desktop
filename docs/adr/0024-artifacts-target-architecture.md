# ADR-0024: Artifacts target architecture: React by default, a fixed offline library set, a permission bridge, and installed apps

**Status:** Proposed (for the owner's review) · **Date:** 2026-11-30 · **Deciders:** project owner, lead · **Amends:** [ADR-0004](0004-artifacts-runtime.md) · **Extends:** [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0013](0013-plugin-api.md), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0017](0017-licence-polyform-shield.md), [ADR-0020](0020-agent-runtime.md), [ADR-0021](0021-skill-scripts.md) (Amendment A), [ADR-0022](0022-data-origin-and-retention.md) · **Threat model:** [artifact-sandbox.md](../security/artifact-sandbox.md) · **Issue:** #515 (egress proxy), this PR

The owner decided the five points below in chat ("All five artifacts as you recommended", 2026-11-30). This ADR writes them down with what they need: the library set and its licences, the bridge protocol, installed apps, the threat-model changes and a rollout order. Every library, and the one new crate it names, needs the owner's OK here. **No code is written until this ADR is accepted.**

## Context

Artifacts today (ADR-0004, T-ART-01…06):
- `html`, `svg`, `mermaid`, `markdown`, `code`, and **single-file** `react` (JSX/TSX);
- React is transpiled **inside the frame** with sucrase and run as an inline script, and only `react`, `react-dom` and `react/jsx-runtime` may be imported;
- every artifact renders in an opaque-origin iframe (`sandbox="allow-scripts"`), served from the `artifact:` scheme, with a CSP that allows no network;
- a per-artifact network toggle opens `https:` to **any** host, `https://localhost` and the LAN included (residual R6 in the threat model);
- there's no storage, no model access, no files, and no way to keep an artifact as a small app.

People ask for what Claude-style artifacts do: interactive tools with charts and icons, spreadsheets that parse a CSV, small apps that remember their state and can ask a model something. This ADR decides how to give artifacts that without giving them the app's powers.

## Decision

### 1. Formats: TSX by default, HTML for simple pages

- **React with TypeScript (TSX)** is the default for anything interactive. The artifact tools' description tells the model so, and the system prompt's artifact section says when to use HTML instead.
- **HTML** stays for simple, mostly static pages, and `svg`, `mermaid`, `markdown` and `code` stay as they are.
- **Compiled on the device, with no build step** for the person: the person never installs Node, runs a bundler or sees a terminal.

### 2. Multi-file artifacts

- An artifact may be **one file** (as today) or **an entry plus modules and assets**:
  - `index.tsx` (the entry, which `export default`s a component), other `.ts`/`.tsx` modules, `.css`, and assets (`.png`, `.svg`, `.json`, `.csv`, fonts);
  - stored as one version with a file table (`path → content`, text or base64), every path relative, no `..`, no leading `/`, at most 64 files and 5 MB per version;
  - the tools gain a `files` form: `artifact_create {type, title, files}`, `artifact_update {id, path, old_str, new_str}`, `artifact_rewrite {id, path, content}`.
- **Served from the artifact origin**, never from the app's: `artifact://localhost/v/<artifact>/<version>/<path>`, read-only, `nosniff`, with the version's own CSP (§3). One version can't read another's files.
- **Imports between the artifact's own files** use relative paths (`./chart`, `../data/sales.csv?raw`).

**Compiler (owner's choice):**

| Option | How | For | Against |
|---|---|---|---|
| **A (recommended). sucrase in the frame, for single and multi-file** | As today: each module is transpiled in the frame, wrapped as an inline script and linked by a small module table in the frame (the `imports` transform turns `import` into `require`). | One compiler; the host still never parses artifact content (threat model C7); no new dependency; no `eval` and no WebAssembly. | sucrase only strips types and JSX, and does no type checking (neither option does). The frame does the work on every load (fast: about 1 ms per 1,000 lines). |
| B. oxc in Rust for multi-file, sucrase for single files | The host transpiles and links modules with oxc (`oxc_transformer`, `oxc_resolver`, MIT) and serves plain JS. | Faster for very large artifacts; one place to refuse imports. | **The host parses attacker-written code** in the app process (a parser bug becomes an app bug; C7 has to change); **two compilers** for one format; a new crate family to vet and update. |

Option B needs the owner's OK for **oxc** as a new crate family (MIT; `oxc_parser`, `oxc_transformer`, `oxc_resolver`). Option A needs nothing new.

### 3. Libraries: a fixed set, pinned and bundled offline, resolved through an import map

- **Bundled with the app at pinned versions**, never from a CDN: served from `artifact://localhost/lib/<name>@<version>/…` as ES modules, with immutable content hashes checked at build.
- **An import map** that the host writes as the first element of every React artifact's document maps each bare name (`react`, `recharts`, `d3`, …) to its file. The host's map comes first and lists every allowed name, and a later map can't take over a name an earlier one set.
- **Any other import is refused**, three times over:
  - the in-frame compiler refuses a bare name not in the set, with a clear error under the artifact ("`lodash` isn't available in artifacts. Use: …");
  - the CSP lets scripts load only from `artifact://localhost/lib/` and the version's own path (plus inline);
  - there's no network to fetch from anyway.
- **Lazy:** a library is loaded only when an artifact imports it.
- **The module files are served with `Access-Control-Allow-Origin: *`**, because the opaque-origin frame fetches modules in CORS mode. They hold only public library code.

| Library | Version line | Licence | Approx. size (min, to be measured at build) | Notes |
|---|---|---|---|---|
| react, react-dom | 19.x | MIT | 0.2 MB | already bundled |
| Tailwind CSS (browser build, `@tailwindcss/browser`) | 4.x | MIT | 0.3 MB | generates CSS in the frame from class names; no build step |
| recharts | 3.x | MIT | 0.5 MB with its d3 parts | |
| lucide-react | 0.x | ISC | 0.8 MB (all icons; tree-shaken per artifact isn't possible without a bundler) | |
| d3 | 7.x | ISC | 0.3 MB | |
| three | 0.17x | MIT | 0.7 MB | WebGL works in the frame; no network for textures (assets come from the artifact's files) |
| papaparse | 5.x | MIT | 0.02 MB | |
| SheetJS (`xlsx`), **Community Edition 0.20.x from `cdn.sheetjs.com`** | 0.20.x | Apache-2.0 | 0.9 MB | **Not the npm `xlsx` 0.18.5**, which is unmaintained there and has known advisories (prototype pollution, ReDoS). The Community Edition's tarball is Apache-2.0; SheetJS Pro (commercial) isn't used. Vendored from the tarball with its checksum. |
| mathjs | 13.x | Apache-2.0 | 0.7 MB | its dependencies are MIT |
| date-fns | 4.x | MIT | 0.3 MB | |
| `@almend/ui` (ours) | — | Apache-2.0 | 0.1 MB | a small kit from the Design System: Button, Card, Badge, Tabs, Table, Field, built on the design tokens, so artifacts look like the app without copying its CSS |
| **Total** | | | **≈ 4.8 MB** | **budget 5–10 MB on disk**; a library that would take the set over 10 MB needs a new decision |

mermaid (≈ 5 MB) stays as it is, outside this budget.

- **Each library needs the owner's OK** (one box per row in "Owner's answers" below). Every one is recorded in `docs/dependencies.md` with its licence, and `cargo deny`'s and the UI licence check's allow lists cover it.
- **Updates** are ordinary dependency updates: a pinned bump in a PR, with the escape suite run again.

### 4. The `window.almend` bridge: capabilities an artifact asks for and the person grants

An artifact gets nothing beyond rendering unless it asks, and the person says yes for that artifact.

**Declared, not detected.**
- The artifact tool call carries a typed `capabilities` field (`["storage", "model", "files.open", "files.save", "network:api.example.com"]`).
- It's stored with the version, and the host never reads it from the artifact's code.
- **A new version that asks for more** asks again for what's new.

**Granted per artifact, per item.**
- When it first opens, the pane shows what the artifact asks for, one line each, in plain words. The person allows each one or not.
- What isn't allowed fails with a typed error the artifact can show ("Storage isn't allowed for this artifact").
- Grants are kept with the artifact and listed in its details, where each can be taken back.

**The channel.**
- For each rendered instance, the host makes a `MessageChannel` and transfers one port into the frame with the first render message (once per frame, as C5).
- The bridge script exposes `window.almend` on top of that port. Every request is `{id, method, params}` with a typed schema, and every reply `{id, ok, value | error}`.
- The host checks, for every request:
  - that it came on that instance's port, and that the instance is the current one;
  - that the method is declared **and** granted;
  - the schema and the size limits.
- The window-level `message` listener stays as it is (source, `"null"` origin, nonce) and carries only size and errors.
- The bridge isn't a boundary (it shares the realm with artifact code), so the port is treated as artifact-controlled: **everything that comes back from the frame is untrusted data**, and **everything the host returns to it is data**, never code.

**Capabilities, in rollout order:**

1. **`storage`:** a per-artifact key–value store (`get`, `set`, `delete`, `keys`).
   - Local, in the app database (`artifact_storage_*` tables in `dn-artifacts`), 5 MB per artifact.
   - Each value carries the **origins** of the artifact version that wrote it (ADR-0022), so content that came from mail expires and goes with it.
   - It's removed with the artifact.
   - Shared storage (several people, one store) is §7's paid feature, through ADR-0015's encrypted sharing.
2. **`model`:** the person's **own** chat model, local or BYOK, through the shared runtime (ADR-0020). It's never a model the artifact names, and never an Almend-paid one.
   - **Budget:** a per-artifact limit per day (tokens, and for BYOK an estimated cost), set when granting and shown in the artifact's details. A request over it fails. The pane shows what it used ("12 calls · about 3,400 tokens today").
   - **What's sent:** only what the artifact sends. No chat history and no system prompt beyond a fixed one that says the text comes from an artifact.
   - **Origins:** a request from a version carrying origins follows ADR-0022: a cloud model needs that origin's consent, as for chat.
   - **Output is untrusted:** it goes back to the artifact as data. It's never fed into the chat or the agent loop, and never becomes a tool call.
3. **`files`:**
   - `files.open`: the host's file dialog, where the person picks a file and the artifact gets its name and bytes (at most 20 MB).
   - `files.save`: the host's save dialog, with the artifact's suggested name and bytes; the person picks where.
   - Each call needs a click inside the artifact (a user gesture the host checks). The artifact never sees a path and can't list folders.
4. **`network:<host>`:** `almend.fetch(url, init)` through the **egress proxy** (ADR-0021 Amendment A3's `EgressProxy`).
   - It works only for the hosts the person allowed for this artifact, and only to public addresses, so not `localhost` and not the LAN.
   - Requests and responses have size caps, and the artifact's details list each refusal.
   - The frame's CSP keeps `connect-src 'none'`.
   - **The current all-`https:` toggle is removed** (no fallback), which **closes R6**. Images from the network come through `fetch` as `blob:` URLs.
5. **`tools` and connectors:** later, only through ToolsConnector (ADR-0006) and its normal approvals. A tool call from an artifact asks like any other, and its result is untrusted. Not in this ADR's rollout.

### 5. Install as app

An artifact the person likes can be installed as a small app.

- **Its own window, the same sandbox.**
  - A separate window whose webview has **no capability** (like the Windows artifact webview, ADR-0012) and loads the same frame shell, with the same CSP and the same bridge.
  - It's a pinned version, updated only when the person chooses.
  - It works **offline**, with its storage.
- **No desktop powers:** no file system beyond `files.open`/`files.save`, no processes and no terminal. Its capabilities are the artifact's grants, shown again at install.
- **An Apps launcher** in the sidebar lists installed apps. Optionally there's an OS shortcut, or a deep link `almend://app/<id>`, which opens the app, never anything else.
- **Never looks like Almend's own screens.**
  - The window has a **fixed frame the app can't draw over**: a top strip with the app's name, "App made in Almend", its source chat, and a menu with Details, Permissions and Uninstall.
  - The window title starts with the app's name and ends with "(Almend app)".
  - It has no borderless or full-screen mode without the strip.
- **Uninstall** removes it, its grants and its storage (a Toast with Undo for 10 s, then gone).

### 6. Export, editing, templates

- **Export:**
  - *Save as HTML*: one self-contained file with the libraries it uses inlined and a strict CSP `<meta>`. Opened outside Almend, `window.almend` is missing, and capability calls fail with "This needs Almend".
  - *Copy* (the code or the file table).
  - *Open in browser*: the same HTML file, opened by the app, never from the frame.
- **Editing:** the person can edit an artifact's code in the pane. Saving makes a version `created_by: user`. A **diff view** between any two versions (per file for multi-file) shows what the model or the person changed.
- **Templates** (Slides, Sheets, Board) come later, as starting files on this same engine: an `index.tsx` and the UI kit. There's no separate runtime.

### 7. What's in every build, and what's paid

- **In every build:** every artifact type, the libraries, multi-file artifacts, the bridge with storage, files and network, and **model calls on the person's own models** (local or BYOK).
- **Paid features** (their terms per ADR-0017): **installed apps** (§5) and **shared storage** (§4 `storage`, across people). The app checks the licence (ADR-0013 §6) at install and when a store is shared. Without it, the person can still use the artifact in the pane.

## Threat model changes

`docs/security/artifact-sandbox.md` gets a section per capability before each one ships.

| Capability | New risk | Control |
|---|---|---|
| Libraries, import map | A library with a vulnerability, or a remapped name. | Pinned, hashed, vendored; the host's map comes first; CSP `script-src` only `lib/` and the version's path; the escape suite runs against every library update. SheetJS from the maintained Community Edition only. |
| Multi-file | One version reads another's files; path tricks. | Paths validated at store time (relative, no `..`, length and count caps); served per version, read-only. |
| Bridge | Artifact code forges or floods requests. | Per-instance port; declared **and** granted checks on the host; typed schemas and size caps; a rate limit per method; no code ever returned. |
| Storage | **Persistence**: an injected artifact keeps state across sessions, or hides content that should expire. | Per artifact, 5 MB; values carry origins (ADR-0022) and expire or purge with them; the store is visible and clearable in the artifact's details; removed with the artifact. |
| Model | **Prompt-injection loops:** artifact code (written by a possibly injected model) runs the person's model in a loop, steers it, or asks it to write more code. **Cost:** BYOK spending. | Output is data only, never fed back into the chat, the agent or a tool; daily budget per artifact with visible use; a fixed system line; no chat context; ADR-0022 consent for cloud models; a "Stop" in the pane that revokes the grant at once. |
| Files | Reading files the person didn't mean to share; writing over files. | Only through the host's dialogs, after a click in the artifact; the artifact never sees paths; size caps. |
| Network | Exfiltration to an allowed host; the LAN. | The allow-list is per artifact and per host; the proxy refuses private and loopback addresses and logs refusals; CSP `connect-src 'none'` stays, so nothing goes around it. Closes **R6**. Data sent to an allowed host can't be taken back, and the grant says so. |
| Installed apps | **Impersonation:** an app that looks like Almend's own Settings, a sign-in or an approval. | No capability in its webview; the fixed strip and title it can't draw over; the deep link opens only that app; a spoofed "enter your key" inside it is still R5, and the strip makes it plainly an app. |

## Rollout order

Each step is its own PR (or a few), with its threat-model section, escape tests and a Design System proposal where it has UI:
1. **Libraries and the import map** (§3), with the owner-approved list; TSX as the default in the tool description (§1).
2. **Multi-file artifacts** (§2), with the compiler the owner picks.
3. **The bridge and `storage`** (§4.1), with the consent pane (Design System first).
4. **`model`** (§4.2), with budgets.
5. **`files`** (§4.3).
6. **`network`** through the egress proxy (§4.4); the all-`https:` toggle is removed in the same PR, which closes R6.
7. **Export, editing and the diff view** (§6).
8. **Installed apps** (§5), a paid feature (§7), with the window, the launcher and the strip (Design System first).
9. Later: tools and connectors (§4.5), shared storage, templates.

## Options considered

| Option | Verdict |
|---|---|
| **A. This ADR:** fixed offline libraries, a declared-and-granted bridge, installed apps in the same sandbox | Chosen by the owner. |
| B. Allow any npm import, fetched from a CDN at render time | No: the network for every artifact, no pinning, and a CDN outage or compromise reaches every artifact. |
| C. Give artifacts the app's IPC behind a filter | No: one filter bug is a full local compromise (threat model, assets). |
| D. Installed apps as real desktop apps (own process, file access) | No: that's a different trust level from a model-written page, and it would look like Almend's own windows. |

## Consequences

- **Easier:** most of what people ask artifacts to do (charts, spreadsheets, small tools that remember things) works offline, with no setup.
- **Harder:** the library set is ours to update and vet; every capability adds host code, UI and tests; the per-artifact grants need careful design so they stay readable.
- **Revisit:** the compiler choice, if very large artifacts are slow; the library list each half year (a library nobody uses goes).

## Owner's answers needed

1. **The library list:** an OK for each row of §3's table (react/react-dom, Tailwind, recharts, lucide-react, d3, three, papaparse, SheetJS Community Edition, mathjs, date-fns, `@almend/ui`), and the 5–10 MB budget.
2. **The compiler:** A (sucrase in the frame, recommended) or B (oxc in Rust, a new crate family: `oxc_parser`, `oxc_transformer`, `oxc_resolver`, MIT).
3. **Limits:** storage 5 MB per artifact; files 20 MB; a multi-file version 64 files and 5 MB; the model budget's default (proposed: 50 calls or 50,000 tokens a day per artifact, whichever comes first).
4. **The R6 change:** removing the all-`https:` toggle when per-host network lands, with no transition period.
