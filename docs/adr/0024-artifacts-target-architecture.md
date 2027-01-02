# ADR-0024: Artifacts target architecture: React by default, a fixed offline library set, a permission bridge, and installed apps

**Status:** Accepted (2026-11-30); [Amendment A](#amendment-a-accepted-2026-12-11-typed-documents-docs-sheets-slides-board-with-exports-to-pdf-and-office-formats) (typed documents) is accepted · **Date:** 2026-11-30 · **Amends:** [ADR-0004](0004-artifacts-runtime.md) · **Extends:** [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0013](0013-plugin-api.md), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0017](0017-licence-polyform-shield.md), [ADR-0020](0020-agent-runtime.md), [ADR-0021](0021-skill-scripts.md) (Amendment A), [ADR-0022](0022-data-origin-and-retention.md) · **Threat model:** [artifact-sandbox.md](../security/artifact-sandbox.md) · **Issue:** #515 (egress proxy), this PR

The five points below were decided in chat (2026-11-30). This ADR writes them down with what they need: the library set and its licences, the bridge protocol, installed apps, the threat-model changes and a rollout order. Every library, and the one new crate it names, needed approval here; the answers are at the end.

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

- An artifact may be **one file** (as today) or **an entry plus modules and assets** (paths: relative, no `..`, no leading `/`, no `%`-escapes or backslashes):
  - `index.tsx` (the entry, which `export default`s a component), other `.ts`/`.tsx` modules, `.css`, and assets (`.png`, `.svg`, `.json`, `.csv`, fonts);
  - stored as one version with a file table (`path → content`, text or base64), every path relative, no `..`, no leading `/`, at most 64 files and 5 MB per version;
  - the tools gain a `files` form: `artifact_create {type, title, files}`, `artifact_update {id, path, old_str, new_str}`, `artifact_rewrite {id, path, content}`.
- **Delivered in the render message, not served.** The host sends the version's file table with the document, once per frame (C5).
  - The frame compiles the code files (below).
  - It turns binary assets into `blob:` URLs, which the CSP already allows for images, media and fonts.
  - So **the artifact origin serves no new path and no new document**. Today's frame CSP (C3) stays unchanged, there are no cross-version URLs, and one version can never ask for another's files. (A per-version route was considered and dropped: every frame requests with `Origin: null`, so the server couldn't tell which artifact asked, and an asset an artifact could navigate itself to would be a new document without the bridge's guards.)
- **Imports between the artifact's own files** use relative paths (`./chart`, `../data/sales.csv?raw`), resolved in the frame against the file table.

**Compiler: A, sucrase in the frame** (2026-11-30). The options, as they were weighed:

| Option | How | For | Against |
|---|---|---|---|
| **A (recommended). sucrase in the frame, for single and multi-file** | As today: each module is transpiled in the frame, wrapped as an inline script and linked by a small module table in the frame (the `imports` transform turns `import` into `require`). | One compiler; the host still never parses artifact content (threat model C7); no new dependency; no `eval` and no WebAssembly. | sucrase only strips types and JSX, and does no type checking (neither option does). The frame does the work on every load (fast: about 1 ms per 1,000 lines). |
| B. oxc in Rust for multi-file, sucrase for single files | The host transpiles and links modules with oxc (`oxc_transformer`, `oxc_resolver`, MIT) and serves plain JS. | Faster for very large artifacts; one place to refuse imports. | **The host parses attacker-written code** in the app process (a parser bug becomes an app bug; C7 has to change); **two compilers** for one format; a new crate family to vet and update. |

Option B would have needed **oxc** as a new crate family (MIT; `oxc_parser`, `oxc_transformer`, `oxc_resolver`); with A, nothing new is added.

### 3. Libraries: a fixed set, pinned and bundled offline, resolved through an import map

- **Bundled with the app at pinned versions**, never from a CDN: served from `artifact://localhost/lib/<name>@<version>/…` as ES modules, with immutable content hashes checked at build.
- **An import map** that the host writes as the first element of every React artifact's document maps each bare name (`react`, `recharts`, `d3`, …) to its file. The host's map comes first and lists every allowed name, and a later map can't take over a name an earlier one set.
- **Any other import is refused**, three times over:
  - the in-frame compiler refuses a bare name not in the set, with a clear error under the artifact ("`lodash` isn't available in artifacts. Use: …");
  - the CSP lets scripts load only from `artifact://localhost/lib/` (plus inline);
  - there's no network to fetch from anyway.
- **Lazy:** a library is loaded only when an artifact imports it.
- **The import map is a convenience, not the control.** A full-URL import, or a later map's scoped entry, goes around it. What holds:
  - `script-src` allows only `artifact://localhost/lib/` (and inline);
  - `/lib/` holds only the built entry files of the approved set, nothing else;
  - the escape suite is updated: a dynamic `import()` of `/lib/` now works, so its tests check that nothing else loads.
- **Library files can never be documents.**
  - Every `/lib/` response carries `Content-Security-Policy: sandbox; default-src 'none'` (ignored when it's loaded as a module, so a frame that navigates itself to it gets a document that can run nothing).
  - Navigation requests to `/lib/` are refused where the engine says so (`Sec-Fetch-Dest: document` or `iframe`). *The spike found that no engine sends `Sec-Fetch-*` to the scheme handler, so this can't be told from the request. Instead, the navigation guard refuses `/lib/` (WebKitGTK and WebView2 ask it about sub-frame navigations), and the response's `CSP: sandbox` holds on every engine, macOS included.*
  - An escape test checks that the frame navigating to a library file ends up with no script, no WebRTC, no nested frames and no history access.
- **CORS on the custom scheme is a spike before step 1.**
  - Module fetches from an opaque origin are CORS requests, so `/lib/` sends `Access-Control-Allow-Origin: *` (it holds only public code).
  - Engines do CORS only for schemes registered as CORS-enabled. That has to be checked on WKWebView, WebKitGTK and WebView2, including Windows's `http://artifact.localhost` form, before the libraries ship. If an engine can't, the libraries go in the render message instead, like the artifact's own files.
  - **Spike result (2026-12-01): all three engines load `/lib/` modules into the frame**, so the libraries are served from `/lib/` and don't need to go in the render message. The probe, `cors_spike` in `apps/desktop/src/artifacts.rs`, exists only in e2e builds, with its spec in `e2e/specs/cors-spike.e2e.mjs`. It checked five things in a sandboxed page, both served and written with `document.write`:
    - the page's origin is `null`;
    - an import of a bare name through the import map works;
    - a dynamic `import()` works;
    - a module served without `Access-Control-Allow-Origin` is refused;
    - each request carries `Origin: null`, and none carries `Sec-Fetch-*`.

    | Engine | How | Result |
    |---|---|---|
    | WebKitGTK (wry 0.55.1, Ubuntu) | the `e2e` CI job | passes |
    | WebView2 157 (`http://artifact.localhost`) | the `e2e-windows` CI job | passes |
    | WKWebView (macOS 26.5) | by hand: a WKWebView harness that registers the schemes as wry does, with the same responses (macOS has no WKWebView WebDriver) | passes |

    The probe stays in the e2e suite until step 1 replaces its modules with the real `/lib/` route, so an engine update that breaks this shows up in CI.
- **No module loads before the artifact document is written** (some engines stop accepting import maps after the first module load, and the shell keeps one window across `document.write`).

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

- **Each library has the owner's OK** (see "The owner's answers" below). Every one is recorded in `docs/dependencies.md` with its licence, and `cargo deny`'s and the UI licence check's allow lists cover it.
- **Updates** are ordinary dependency updates: a pinned bump in a PR, with the escape suite run again.

### 4. The `window.almend` bridge: capabilities an artifact asks for and the person grants

An artifact gets nothing beyond rendering unless it asks, and the person says yes for that artifact.

**Declared, not detected.**
- The artifact tool call carries a typed `capabilities` field (`["storage", "model", "files.open", "files.save", "network:api.example.com"]`).
- It's stored with the version, and the host never reads it from the artifact's code.
- **A new version that asks for more** asks again for what's new.
- **A new version written by the model** keeps `storage`, but `network` and `model` are suspended until the person confirms in the pane: "This artifact changed. Keep its permissions?", with a link to the diff view (§6). A version the person edited themselves keeps its grants.

**Granted per artifact, per item.**
- When it first opens, the pane shows what the artifact asks for, one line each, in plain words. The person allows each one or not.
- What isn't allowed fails with a typed error the artifact can show ("Storage isn't allowed for this artifact").
- Grants are kept with the artifact and listed in its details, where each can be taken back.
- **Data from a connected service (ADR-0022)** limits what a version can send out: a version whose origins carry a rule may use `network` and `files.save` only with that origin's consent (as `cloud_consent` for models). The grant line names it: "This artifact contains data from Gmail".

**The channel.**
- For each rendered instance, the host makes a `MessageChannel` and transfers one port into the frame with the first render message (once per frame, as C5).
- The bridge script exposes `window.almend` on top of that port. Every request is `{id, method, params}` with a typed schema, and every reply `{id, ok, value | error}`.
- **Enforced in Rust, keyed to the render.** For each rendered instance, Rust creates a render record (artifact, version, window and webview label, a token per window and per render). Every bridge request is checked there:
  - it came for that render, and the render is the current one;
  - the method is declared **and** granted for that artifact;
  - the schema and size limits;
  - a rate limit per method.
  It's never checked against an artifact id or version that the request carries.
- **Where the host page runs:** in the main window, the host page relays the port's requests to Rust. On Windows (ADR-0012) and in installed apps' windows, the host page is in a capability-less webview, and its relay goes through the existing token-checked route. The check is the same either way, because it's in Rust.
- **The host closes its end of the port** when the frame is replaced, so a stale port gets nothing.
- The window-level `message` listener stays as it is (source, `"null"` origin, nonce) and carries only size and errors.
- **C5 is amended:** besides the document, the host sends the frame its port and the bridge's replies, which are data only.
- The bridge isn't a boundary (it shares the realm with artifact code), so the port is treated as artifact-controlled: **everything that comes back from the frame is untrusted data**, and **everything the host returns to it is data**, never code.

**Capabilities, in rollout order:**

1. **`storage`:** a per-artifact key–value store (`get`, `set`, `delete`, `keys`).
   - Local, in the app database (`artifact_storage_*` tables in `dn-artifacts`), 5 MB per artifact.
   - Each value carries the **origins** of the artifact version that wrote it (ADR-0022), so content that came from mail expires and goes with it.
   - It's removed with the artifact. A purge removes whole entries, keys included (keys are content too).
   - Shared storage (several people, one store) is §7's paid feature, through ADR-0015's encrypted sharing.
2. **`model`:** the person's **own** chat model, local or BYOK, through the shared runtime (ADR-0020). It's never a model the artifact names, and never an Almend-paid one.
   - **Budget:** a per-artifact limit per day (tokens, and for BYOK an estimated cost), set when granting and shown in the artifact's details. A request over it fails. The pane shows what it used ("12 calls · about 3,400 tokens today").
   - **What's sent:** only what the artifact sends. No chat history and no system prompt beyond a fixed one that says the text comes from an artifact.
   - **Origins:** a request from a version carrying origins follows ADR-0022: a cloud model needs that origin's consent, as for chat.
   - **Output is untrusted:** it goes back to the artifact as data. It's never fed into the chat or the agent loop, and never becomes a tool call.
   - **A locked request shape:** user and assistant turns only; no tools, `tool_choice` or provider-side tools (a provider's web search or fetch would be a way out); `max_tokens` capped.
   - **The budget is checked before sending:** input plus `max_tokens` against what's left, with reasoning tokens counted.
   - **On the local runtime,** artifact text is tokenized with special-token parsing off, so text like `<|im_start|>system` can't replace the fixed system line.
   - **One request in flight per artifact,** so a loop can't take over the shared local model.
3. **`files`:**
   - `files.open`: the host's file dialog, where the person picks a file and the artifact gets its name and bytes (at most 20 MB).
   - `files.save`: the host's save dialog, with the artifact's suggested name and bytes; the person picks where.
   - **The host's dialog is the control,** not a click: a frame's click can't be verified across the frame boundary. For `files.save`, the host first shows the name and size, then the OS dialog.
   - **One dialog in flight per artifact,** and a pause after every dialog (5 s after a cancel, 2 s after a pick, doubling in a run up to 60 s), so an artifact can't stack dialogs or nag.
   - **Saved files are marked as downloaded:** macOS's quarantine attribute and Windows's Zone.Identifier, so Gatekeeper and SmartScreen check them.
   - **Executable and script names are refused** (`.app`, `.command`, `.sh`, `.desktop`, `.exe`, `.bat`, `.cmd`, `.ps1`, `.lnk`, `.jar` and the like), or saved with `.txt` added. The final name is shown in the host's UI.
   - The artifact never sees a path and can't list folders.
4. **`network:<host>`:** `almend.fetch(url, init)` through the **egress proxy** (ADR-0021 Amendment A3's `EgressProxy`).
   - It works only for the hosts the person allowed for this artifact, and only to public addresses, so not `localhost` and not the LAN.
   - Requests and responses have size caps.
   - The artifact's details list refusals by **host only** (never the full URL, which could carry content).
   - **The client:** `almend.fetch` is an app-side HTTP client that tunnels through the egress proxy (which accepts only CONNECT). It has one proxy and one client per artifact, with no connection pool shared across artifacts. Every redirect hop goes through the proxy. It has no cookie jar, no system proxy, no stored credentials and no disk cache. Fetch's forbidden headers (`Host` among them) are stripped, and it uses HTTPS only.
   - **Granting network takes two steps,** the second naming the risk (as C3's toggle today, since in-frame notices can be faked). Wildcard hosts are refused, and hosts are shown in punycode, so look-alike names are visible.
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
  - The window has a **fixed frame the app can't draw over**: a top strip with the app's name, "Made by a model in a chat", its source chat, and a menu with Details, Permissions and Uninstall. The strip has a look no Almend screen uses.
  - The window title starts with the app's name and ends with "(app from a chat)".
  - **Names are checked:** a name containing "Almend", or words of the app's own screens (Settings, Sign in, Approve, Update, Permissions), is refused.
  - OS shortcuts get a **generic icon** (a letter tile), never one the artifact picks.
  - It has no borderless or full-screen mode without the strip.
- **Its window is like the Windows artifact webview:** a fixed label pattern (`artifact-app-*`) that no capability can name. The capability test that checks the `artifact` label today covers the pattern, and the frame shell's isolated-window check accepts it.
- **Its pinned copy** carries the version's origins and is purged with them (ADR-0022).
- **Uninstall** removes it, its grants and its storage (a Toast with Undo for 10 s, then gone).

### 6. Export, editing, templates

- **Export:**
  - *Save as HTML*: one self-contained file. A CSP `<meta>` alone isolates nothing in a browser, where a top-level page can navigate anywhere, open windows and use WebRTC. So:
    - the content renders inside an `<iframe sandbox="allow-scripts" srcdoc=…>` in the exported file, under an outer strict CSP, which keeps the sandbox's limits on top navigation and popups;
    - the RTC guard is included;
    - the export dialog names what's left: in a browser, links and WebRTC can still send data out.
  - **Libraries in an export:** the frame reports which approved libraries it loaded (typed, and only names from the set), and the host inlines those. The host never parses the artifact's imports itself (C7).
  - **A version carrying ruled origins** (ADR-0022) can be exported only with that origin's consent, as for models.
  - *Copy* (the code or the file table).
  - *Open in browser*: the same file, written to an app-managed folder that's deleted after opening, and by the ADR-0022 sweep. It's opened by the app, never from the frame.
  - Exported and saved files get the quarantine marks (§4.3).
- **Editing:** the person can edit an artifact's code in the pane. Saving makes a version `created_by: user`, which **keeps the origins** of the version it came from (ADR-0022: edits keep origins). A **diff view** between any two versions (per file for multi-file) shows what the model or the person changed.
  - **C7 is amended for the editor and the diff:** they render artifact content as text nodes only, with no `innerHTML`, no HTML or Markdown preview, and no editor worker built from content. Escape tests cover hostile file names, paths and diff content.
- **Templates** (Slides, Sheets, Board) come later, as starting files on this same engine: an `index.tsx` and the UI kit. There's no separate runtime.

### 7. What's in every build, and what's paid

- **In every build:** every artifact type, the libraries, multi-file artifacts, the bridge with storage, files and network, and **model calls on the person's own models** (local or BYOK).
- **Paid features** (their terms per ADR-0017): **installed apps** (§5) and **shared storage** (§4 `storage`, across people). The app checks the licence (ADR-0013 §6) at install and when a store is shared. Without it, the person can still use the artifact in the pane.

## Threat model changes

`docs/security/artifact-sandbox.md` gets a section per capability before each one ships.

| Capability | New risk | Control |
|---|---|---|
| Libraries, import map | A library with a vulnerability, or an import that goes around the map. | Pinned, hashed, vendored; CSP `script-src` only `lib/`, which holds only the set's entry files; the escape suite runs against every library update. SheetJS from the maintained Community Edition only. |
| Multi-file | One version reads another's files; path tricks. | Not served at all: the file table comes in the render message; paths validated at store time (relative, no `..`, no `%`-escapes, length and count caps). |
| Bridge | Artifact code forges or floods requests. | Per-instance port; declared **and** granted checks on the host; typed schemas and size caps; a rate limit per method; no code ever returned. |
| Storage | **Persistence**: an injected artifact keeps state across sessions, or hides content that should expire. | Per artifact, 5 MB; values carry origins (ADR-0022) and expire or purge with them; the store is visible and clearable in the artifact's details; removed with the artifact. |
| Model | **Prompt-injection loops:** artifact code (written by a possibly injected model) runs the person's model in a loop, steers it, or asks it to write more code. **Cost:** BYOK spending. | Output is data only, never fed back into the chat, the agent or a tool; a locked request shape with no tools; the budget checked before sending; special tokens off locally; one request at a time; no chat context; ADR-0022 consent for cloud models; a "Stop" in the pane that revokes the grant at once. |
| Files | Reading files the person didn't mean to share; writing over files; a wall of dialogs. | Only through the host's dialogs (a frame click can't be verified, so the dialog is the control); one dialog at a time with a pause after every dialog that grows in a run; the artifact never sees paths; size caps. |
| Network | Exfiltration to an allowed host; the LAN; mail sent to a third party. | The allow-list is per artifact and per host, granted in two steps; the proxy refuses private and loopback addresses and logs refused hosts; ruled origins need their consent; per-artifact client and proxy, no shared pool; CSP `connect-src 'none'` stays, so nothing goes around it. Closes **R6**. Data sent to an allowed host can't be taken back, and the grant says so. |
| Installed apps | **Impersonation:** an app that looks like Almend's own Settings, a sign-in or an approval. | No capability in its webview (label pattern, tested); the fixed strip and title it can't draw over; name rules and a generic shortcut icon; the deep link opens only that app; a spoofed "enter your key" inside it is still R5, and the strip makes it plainly an app. |
| New model-written versions | A later, injected turn rewrites a granted artifact to use its grants. | `network` and `model` are suspended for a model-written version until the person confirms, with the diff. |
| Export | A browser gives a top-level page navigation, popups and WebRTC, so exported content can send data out. | The content renders in a sandboxed `srcdoc` frame; the RTC guard; the dialog names what's left; ruled origins need consent; open-in-browser files are deleted after opening. |
| Editor and diff | Artifact content parsed in the main webview, which holds IPC. | Text nodes only (C7 amended); escape tests with hostile names and diffs. |
| Saved files | Model-written bytes saved as a program and run with a double-click. | Quarantine marks; executable names refused; the final name shown by the host. |
| Navigation inside the origin | The frame navigates itself to a library file and runs without the bridge's guards. | `/lib/` responses carry `sandbox; default-src 'none'`; document navigations are refused; no per-version route at all. |

## Security review of this draft

Before opening, an independent review of the design (2026-11-30) found two High and eight Medium gaps, all addressed above:
- **High:** library files the frame could navigate itself to, landing in a fresh document without the bridge's guards (§3); exported HTML with no network isolation in a browser (§6).
- **Medium:**
  - files served per version that the server couldn't tie to a requester (§2: no longer served);
  - where capabilities are enforced on Windows and in app windows (§4: in Rust, per render);
  - an unverifiable click check for files (§4.3);
  - saved executables without quarantine (§4.3);
  - grants carried over to model-written versions (§4);
  - network outside the origin rules, and a one-step network grant (§4.4);
  - impersonation through names and icons (§5);
  - artifact content parsed by the editor and the diff in the main webview (§6).
- **Low:** the import map isn't a control, and CORS on the custom scheme needs a spike; locked model requests; a spec for the fetch client; ADR-0022 gaps (refused URLs, storage keys, edits, an installed app's copy); C5's wording.

The maintainers run an independent review of the PR as well.

## Rollout order

Each step is its own PR (or a few), with its threat-model section, escape tests and a Design System proposal where it has UI:
1. **Libraries and the import map** (§3), with the owner-approved list, after the CORS-on-custom-scheme spike on all three engines; TSX as the default in the tool description (§1).
2. **Multi-file artifacts** (§2), with sucrase in the frame.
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
| **A. This ADR:** fixed offline libraries, a declared-and-granted bridge, installed apps in the same sandbox | Chosen. |
| B. Allow any npm import, fetched from a CDN at render time | No: the network for every artifact, no pinning, and a CDN outage or compromise reaches every artifact. |
| C. Give artifacts the app's IPC behind a filter | No: one filter bug is a full local compromise (threat model, assets). |
| D. Installed apps as real desktop apps (own process, file access) | No: that's a different trust level from a model-written page, and it would look like Almend's own windows. |

## Consequences

- **Easier:** most of what people ask artifacts to do (charts, spreadsheets, small tools that remember things) works offline, with no setup.
- **Harder:** the library set is ours to update and vet; every capability adds host code, UI and tests; the per-artifact grants need careful design so they stay readable.
- **Revisit:** the compiler choice, if very large artifacts are slow; the library list each half year (a library nobody uses goes).

## The answers (2026-11-30)

1. **Libraries:** an OK to every row of §3's table (react and react-dom, Tailwind, recharts, lucide-react, d3, three, papaparse, SheetJS Community Edition, mathjs, date-fns, `@almend/ui`), and the 5–10 MB budget. They're listed in `docs/dependencies.md` as approved, and pinned when rollout step 1 adds them.
2. **Compiler:** **A**, sucrase in the frame, for single and multi-file artifacts. oxc isn't added.
3. **Limits as proposed:**
   - storage: 5 MB per artifact;
   - files: 20 MB;
   - a multi-file version: 64 files and 5 MB;
   - the model budget: 50 calls or 50,000 tokens a day per artifact, whichever comes first.
4. **The all-`https:` toggle** is removed when per-host network lands, with no transition period.

Also decided: the `.deb` depends on `pkexec` (ADR-0021 Amendment B's consent flow).

## Amendment A (accepted, 2026-12-11): typed documents (Docs, Sheets, Slides, Board) with exports to PDF and Office formats

**Status:** Accepted (2026-12-11, on all thirteen questions in A.15). This amendment itself changes no code; each step in A.13 is built in its own PR. It adds four artifact types, their exporters and a quality loop to the engine this ADR already describes, and it ends with the questions that need a decision, each with a recommended answer. Two independent reviews (security and design) were run on the first draft; what they found is in "Reviews of this draft" at the end.

### A.1 Why, and what this is not

People know what Claude produces for a document, a spreadsheet, a deck or a diagram: it looks finished, it can be edited, and it leaves as a file Word, Excel, PowerPoint or a PDF reader opens. Today the nearest we offer is a model-written HTML or React page. That page can look good, but it can't become a `.docx`, a `.xlsx` or a `.pptx` that someone can keep editing, because there is nothing structured in it to convert. A converter that guesses structure from HTML makes files that open with a "repair" prompt or turn out to be pictures of text.

So these four types are **typed**: the model fills a closed JSON schema, the host validates it, and our own renderer, editor and exporters work from that data. The model writes data, not code.

- **In scope:** the types `doc`, `sheet`, `slides` and `board`; their schemas and tools; rendering; exporters (PDF for all four, `.docx`, `.xlsx`, `.pptx`, PNG and SVG for Board); importers; editing in the pane; the quality loop; the libraries, the threat model and the rollout.
- **Not in scope:** `react`, `html`, `svg`, `mermaid`, `markdown` and `code` artifacts stay as they are. Installed apps, shared storage and templates (§5, §7) are unchanged. Collaboration between people is not part of this.
- **What stays the same:** the sandbox, versions, origins (ADR-0022), the bridge (§4) and the rule that the host never parses artifact *code* (C7). A typed document has no code in it.

**A typed artifact runs none of the model's JavaScript.** The frame loads our renderer, which draws the data as React elements. That removes the largest risk of a model-written page (script that tries to escape) for these four types. The sandbox, the CSP and the escape tests still apply to the frame, because it is still a frame. **Typed artifacts declare no capabilities in v1**: nothing in them asks for storage, model, files or network, so a bug in our own frame code gains no grants.

### A.2 The typed models

**Where it is stored.** One `document.json` per version, plus its assets. The schema field says which type and version it is, for example `"almend.doc/1"`. Assets (images) are **stored once per artifact, addressed by their content hash**, and a version's JSON refers to them by hash, so a document with photos isn't copied in full on every edit. This changes §2's "5 MB per version" for typed types only: the JSON has its own caps (below), and assets are capped per artifact (100 images, 40 MB in all).

**Every asset is checked and rewritten at store time, whoever supplied it** (the model, an import, a paste into the Board). The host reads the header first and refuses an image over 40 megapixels or 16,000 pixels a side, decodes it with a memory-safe decoder in a bounded task, downscales it to at most 2,560 pixels on the long side, and **re-encodes** it (PNG, JPEG or WebP). Re-encoding strips metadata such as GPS positions and anything hidden after the image data. Raster formats only: `png`, `jpeg`, `webp`, `gif` (first frame).

**Validation.**
- **The host validates every document in Rust** against the schema (`serde`, unknown fields refused, every size capped) when a version is stored, whoever wrote it, the model or the person. A document that fails isn't stored. The tool call's result is a typed error that names the path and the rule ("`blocks[4].level`: headings are 1 to 4") and **never repeats document text**. The model corrects and calls again; after two failed calls for one artifact in a turn the tool tells the model to stop and ask the person.
- **Hard errors and warnings.** The accessibility rules in A.3 are hard errors for a **model's** write, so a model learns to meet them. For an **import** or a **person's** edit they are warnings with a visible checker, because real files routinely skip heading levels and lack alt text, and a person must be able to save.
- **Ids and keys are constrained.** A block, slide or element id matches `^[a-z0-9]{1,16}$`. A cell key is a valid A1 reference. A sheet or defined name follows Excel's own rules (31 characters at most, none of `: \ / ? * [ ]`, unique ignoring case). Duplicate ids are refused. The frame keeps these in `Map`s and prefixes DOM ids, so a name like `__proto__` has no effect.
- **Versioning.** Stored versions are never rewritten (append-only, ADR-0004). The host holds one upgrade function per schema step and applies them in memory. **After an upgrade the document is validated again** against today's caps, link rules and function list. A document with a newer schema than this build knows is refused with "This was made with a newer version of Almend". A version whose content was removed by an ADR-0022 sweep shows a typed "Removed" state in every view and export, never a parse failure.
- **C7 is amended:** the host parses JSON of a closed schema, with a depth and size cap, never code. That is the same kind of work the host already does for tool calls.

**Caps** (all in one place in `dn-artifacts`, with tests at the edges).

| | Docs | Sheets | Slides | Board |
|---|---|---|---|---|
| JSON size | 2 MB | 6 MB | 3 MB | 2 MB |
| Main count | 5,000 blocks | 50 tabs; 100,000 filled cells in all | 100 slides | 5,000 elements |
| Nesting depth | 6 (lists, quotes) | – | 3 | frames in frames: 3 |
| Tables | 200 rows × 30 columns | 20,000 rows × 100 columns per tab | 30 rows × 12 columns | – |
| Images | 100 per artifact (all types), 40 MB in all | | | |
| One text field | 100,000 characters | 32,767 (Excel's limit) | 5,000 | 5,000 |
| Formula | – | 8,192 characters, depth 64 | – | – |

**An import over a cap is refused with a clear error, never cut down** ("This sheet has 140,000 filled cells; the limit is 100,000"). The cap rises only by a new decision (owner question 11).

**The shapes (abridged; the full schema is a build deliverable).**

- **Docs.** `{schema, lang, title, blocks[], sources[]}`. A block has an `id` (assigned by the host if missing) and a `type`: `heading` (level 1 to 4), `paragraph`, `list` (ordered or not, items that are blocks, to depth 3), `table` (`header_rows`, `columns`, `rows`; every cell holds inline text), `image` (`asset`, and either `alt` or `decorative: true`, plus an optional caption), `quote`, `code`, `callout` (`info` or `warning`), `divider`, `page_break`. Inline text is runs with marks (`bold`, `italic`, `code`, `link`) and `citation` runs that point at `sources[]`. A link's URL is `https`, `http` or `mailto` only.
- **Sheets.** `{schema, lang, sheets[], names{}}`. A tab has a `name`, `cells` keyed by reference (`"B4"`), column widths, `freeze`, `merges`, `tables` (header rows) and `charts` (`bar`, `line`, `pie`, `scatter`: source range, title, required alt text). A cell is typed: `{t:"text", v}`, `{t:"number", v, fmt}`, `{t:"bool", v}`, `{t:"date", v, fmt}` (`v` is an ISO 8601 date or date and time; exports use Excel's 1900 date system) or `{t:"formula", f}`. Because the type is a field, text that starts with `=` is text, never a formula.
- **Slides.** `{schema, lang, theme, slides[]}`. `theme` is one of a fixed set (A.3). A slide has an `id` and a `layout` from a fixed list (title, section, title and content, two columns, comparison, image left, image right, big number, quote, agenda, closing, title only) and the fields that layout has (`title`, `subtitle`, `body[]` as bullets, `left[]`, `right[]`, `image` with alt text, `notes`). Content layouts may also hold a `table` (the Docs table shape) or a `chart` (the Sheets chart spec with its data inline), so a pitch deck can show numbers. **There is no free positioning in v1**: layouts are what make slides look designed, export as real placeholders and keep a correct reading order.
- **Board.** `{schema, lang, theme, elements[]}`. Elements are `rect`, `ellipse`, `diamond`, `note` (a sticky note), `text`, `line`, `arrow`, `frame` (with child ids) and `image`. Connectors name the element ids they join, so moving a shape keeps its arrows. **Positions:** an element may give `x, y, w, h`, or the board may say `layout: {kind: "flow", direction}`, in which case the host places the elements with a layout library (A.10). Models are bad at coordinates, so the guide tells them to prefer `layout` for diagrams. Colours come from the board's theme palette, not free hex.

**How the tools change.**

- **Typed types get typed tools.** `artifact_create` and `artifact_rewrite` take `content` whose JSON schema is part of the tool definition (a `oneOf` on `type`), not only text in a guide. That matters for small local models: the llama.cpp backend already turns a tool's JSON schema into a grammar, so a local model's output is **constrained to the schema's structure** while it is generated. The guide adds style, not structure.
- **A new `artifact_patch {id, base_version, ops[]}`** does the targeted edit. `old_str` patches on JSON are fragile, especially for small models, so operations address things by id or reference:
  - Docs: `replace_block`, `insert_block_after`, `delete_block`, `move_block`, `set_table_cells`, `set_meta`.
  - Sheets: `set_cells` (a map of reference to cell), `clear_range`, `set_format` (a range), `insert_rows`, `delete_rows`, `insert_cols`, `delete_cols` (references in formulas shift through the engine), `add_sheet`, `rename_sheet`, `set_widths`, `add_chart`.
  - Slides: `replace_slide`, `insert_slide_after`, `delete_slide`, `move_slide`, `set_theme`.
  - Board: `add_elements`, `update_element`, `delete_element`.
  The ops apply all together or not at all. **A patch is based on `base_version`.** If the live version is newer and its changes touched ids the patch also touches, the patch fails and the error lists the ids (not their text). If they didn't, the patch is rebased onto the live version, so a person's edit in the pane doesn't make every model patch fail. A rewrite keeps the ids it is given.
- **`artifact_guide {type}`** is a read tool that returns the type's guide (A.6). The tool descriptions only name the types and point at it. (There is one mechanism, not a skill as well. **Superseded by [Amendment C](#c3-skills):** the guides become skills in the same `SKILL.md` format, loaded by this same tool.)
- `artifact_update` stays for text types. Calling it on a typed artifact fails with a message that names `artifact_patch`.
- **Every result these tools return is derived from a version, so it carries that version's origins** (ADR-0022 §2) and is quoted by the runtime like any tool result. They also carry **no document text**: errors, layout reports and conflict lists are typed codes, paths, ids and numbers. Without that, a tool result could carry mail into a chat that a cloud model reads, around ADR-0022 §4.

`ArtifactType` in `dn-core` gains `Doc`, `Sheet`, `Slides` and `Board`, and `ArtifactOp` gains a patch operation (a contract change made under this amendment, with the generated TypeScript bindings and no migration for old rows). The stored layout is `document.json` plus `assets/<hash>`, and §2's note that `files` holds an `index.tsx` applies to React artifacts only.

### A.3 Rendering

The frame loads one renderer per type from `/lib/` (§3: built by us, hashed, in the escape suite) and draws the data. These renderers are Almend's own code. They are in `/lib/` for typed artifacts only: a React or HTML artifact may not import them, and §3's refusal of every other import holds.

- **Design System tokens and the UI kit.** The renderers use `@almend/ui` (§3's kit) and the design tokens, so a document looks like the app. Typography, spacing, colours and table styles come from tokens, never from the model. The fonts are the app's bundled fonts, inlined as `data:` URLs (the frame's `font-src` stays `data:`).
- **Light and dark.** On screen, Docs and Sheets follow the app's theme. Slides and Board draw their own theme's surface. **Print and every export are always light "paper"**: a document must not change meaning with the reader's setting.
- **Themes.** Slides come with a fixed set of themes (a recommended eight: fixed foreground and background pairs, two font roles, a title style). The model picks one by name and may not give a hex colour. Every pair in every theme is checked for a contrast ratio of at least 4.5:1 (3:1 for large text) by a build test, so contrast holds by construction. Boards have the same kind of palette.
- **Print styles.** One print renderer per type lays out the **whole** document for paper: all slides at slide size (16:9, 13.333 × 7.5 inches), all sheet rows (up to the caps, with no virtual scrolling), A4 or Letter by the person's region for Docs and Sheets, margins, widows and orphans, `break-inside: avoid` for table rows, figures and callouts, and repeated table header rows. Page numbers use `@page` margin boxes where the engine supports them (a check in the spike; WebView2 is Chromium and recent Chromium does) and are otherwise left out, said in the export dialog.
- **Accessibility, enforced by the validator (A.2) and the renderer:**
  - the reading order is the order of the data (blocks, slides, cells row by row, board elements in data order);
  - a heading never skips a level;
  - an image needs `alt` or `decorative: true`; a chart needs alt text; a Board's PNG and SVG exports need an alt text, asked for in the export dialog;
  - a table has a header row (layout tables don't exist in the schema);
  - a slide has a title, except title-only, quote, big-number and continuation layouts, which may carry a short label instead; titles are unique unless a slide says it continues another;
  - the document has a `lang`, which becomes the page language and the export's language;
  - a link's text is not just a URL or "click here" (a warning).
  - The renderer sets landmarks and labels. For Board it emits an **accessible outline** (frames, then elements in data order, with connector text such as "Plan → Build"). Screen-reader and keyboard tests are part of each type's build step.
- **Frame policy per type.** The frame's CSP stays as §3 and C3 have it for `html`, `react` and the rest. **Sheets and Board frames add `'wasm-unsafe-eval'`** for the formula engine and the whiteboard's font handling, chosen by the host from the stored type when it writes the frame's document, so a frame can't upgrade itself. The WebAssembly bytes ship inside a hashed JavaScript module in `/lib/`, never as a separate fetch (`connect-src` stays `'none'`). Escape tests prove a React frame still can't instantiate WebAssembly. This loosens C3 for two types and is owner question 4.

### A.4 Exporters (all on the device)

**Where the work happens.** Exports run from the **validated typed document**, never from what a frame sends back. Files for Office are produced by Rust in the app. The PDF and the Board images are produced by a hidden **export webview** that runs our own print renderer on that document. Nothing the model wrote runs there, because a typed document has no code.

**The export webview.** A new webview with the fixed label `artifact-export`, built like ADR-0012's `artifact` webview:
- **No capability may name it** (the test that checks the `artifact` label is extended to it), and its isolation is the ACL.
- It is created hidden, **loaded once** from a document route served only to that label, with the per-session token never in a URL. It gets the validated JSON, the assets as `data:` URLs and the inlined fonts from the host. It uses the same WebView2 browser arguments as the main window.
- **Its policy is C3's, all of it,** in the header and a `<meta>`: `default-src 'none'`, `script-src` only the hashed `/lib/` files, `connect-src 'none'`, `img-src data:`, `font-src data:`, `form-action 'none'`, `base-uri 'none'`, `frame-src 'none'`.
- **Nothing loads from outside, and a request filter enforces it, per engine,** as well as the CSP (a CSP doesn't cover a navigation): WebView2's `WebResourceRequested` on every URL, a `WKContentRuleList` on macOS, and the `send-request` signal on WebKitGTK. A navigation after the first load is refused. An outside request is a test failure.
- It is **torn down** when the export finishes, on a timeout (30 seconds, longer for the largest caps) and on app exit.
- **A frame's output is never turned into a file.** There is no DOM snapshot and no HTML sanitiser, so there is no parser of frame markup in the app.

**PDF, through each engine's own print path** (recommended; owner question 2). A small crate, `dn-print`, calls each engine to write a paginated PDF from the export webview:
- **Windows (WebView2):** `PrintToPdf` or `PrintToPdfStream`, with an explicit page size (A4 is 8.27 × 11.69 inches; the default is Letter), explicit margins, backgrounds on and `ShouldPrintHeaderAndFooter` off (the built-in header would print the document's URL).
- **Linux (WebKitGTK):** a `WebKitPrintOperation` with `GtkPrintSettings` set to write a PDF file. This needs no `unsafe`.
- **macOS (WKWebView):** an `NSPrintOperation` that saves to a file, run asynchronously (modal for the hidden window) so a large document doesn't freeze the app. **Not `createPDF`**, which produces one tall page and ignores print CSS.
- **Writing is to an app-managed temporary file** (or WebView2's stream), moved to the person's chosen path only when it is complete, and then marked as downloaded (§4.3). A timeout therefore never leaves a half-written file at the chosen path.
- **`unsafe`** is needed on Windows (COM calls) and macOS (Objective-C calls), for printing and for the page captures the visual check uses (A.6: `CapturePreview`, `takeSnapshot`). It is confined to files in `dn-print`, pinned in `xtask-unsafe` like the sandbox launcher, and every dependency it needs is already in the lockfile (`webview2-com`, `objc2`, `objc2-web-kit`, `objc2-app-kit`, `webkit2gtk`). **This is an exception to the workspace's no-`unsafe` rule and is owner question 2. Without it there is no PDF export through the engine and no visual check** (A.6); the fallback is the print dialog (option F).
- **What each engine will and won't do (to check, not to assume).** Fonts differ by system, so layout and line breaks differ between operating systems. WebView2's print settings list no tagged-PDF or outline option; whether its output is tagged is unknown. WebKitGTK writes through cairo, whose tagging we expect to be absent. macOS tagging is unknown. **We don't promise PDF/UA tagging on the engine path.** The export dialog says what it does give: selectable and searchable text, real links (to be confirmed), embedded fonts, the document's title and language. Anything less on one system shows in that dialog, not hidden.
- **A verification spike comes first** (rollout step A1, like the CORS spike): a fixed four-page test document on all three engines, checked for page size (A4, Letter and 16:9), margins, `@page` and its margin boxes, page breaks (`break-before`, `break-inside: avoid`, tables that split), repeated headers, fonts embedded (`pdffonts`), text selectable (`pdftotext`), links and anchors (`qpdf`), backgrounds, SVG staying vector, the light scheme being used, title and language metadata, tagging, file size and time. macOS is checked for blank pages on the current release and with the window hidden. Windows is checked for the minimum WebView2 runtime. Linux is checked for writing a file with no dialog on the lowest WebKitGTK we support, and under confinement (Flatpak, a missing print backend). If an engine fails a check that matters, the step stops and comes back to the owner.
- **Alternatives, for the owner:** (a) print dialog only (option F); (b) Typst as a Rust library for Docs only (option E).

**`.docx`, `.xlsx` and `.pptx`, written by Rust from the typed model** (recommended; owner question 3). A new crate, `dn-office`, holds writers and readers. It writes the OOXML packages for Word and PowerPoint with `zip` and `quick-xml` (already in the lockfile), and Excel's with `rust_xlsxwriter` (a new dependency, A.10).
- **How the writers stay safe.** They use `quick-xml`'s escaping writer only, never string templates. Characters XML can't hold are removed or escaped. They emit a **fixed set of relationship types** (no attached templates, no external targets other than `http`, `https` or `mailto` links) and **one kind of field** (page number). Tests feed hostile text (`</w:t>`, `]]>`, a UNC path, a `DDEAUTO` string, a control character) and check that the result is plain text.
- **Docs → `.docx`.** Named styles in `styles.xml` (`Heading 1` to `4`, `Title`, `Normal`, `List Paragraph`, a table style, `Hyperlink`, `Caption`), with outline levels so Word's navigation pane and table of contents work. Lists use `numbering.xml`, never typed bullets. Tables have a repeating header row. Images are inline, with alt text. Links are relationships. Citations are footnotes. The language and the core properties are set: title from the document; **author empty or set by the person, never the account name, an email or the OS user**; no paths or tokens. Sections carry the page size and margins and a page-number field in the footer. Fonts are mapped to ones Office has (the Design System's own fonts may not be on the recipient's machine).
- **Sheets → `.xlsx`.** Typed cells (shared strings for text; numbers; dates as serial numbers with a date format; booleans), number formats, column widths, merges, freeze panes, tables with header rows, defined names, and **formulas stored with their cached results** computed by our engine (A.4a) so viewers that don't recalculate (Quick Look, Numbers, many mobile viewers) show values. `fullCalcOnLoad` is set so Excel recalculates over them and an engine difference isn't frozen into the file. No `calcChain` part is written. Charts are real chart parts with cached data and alt text. A text cell that starts with `=`, `+`, `-` or `@` is written as a string cell, never a formula.
- **Slides → `.pptx`.** A real slide master and the layouts our fixed set maps to, with **title and body placeholders** filled in (so Outline view, slide titles and the reading order work), theme fonts and colours in `theme1.xml` (so "change theme" works), tables as graphic-frame tables, charts as chart parts, speaker notes with a notes master, alt text on images, no transitions or animations.
- **Quality bar for all three:** golden-file tests that open each file with a strict OOXML validator in CI (the Open XML SDK's validator is a .NET tool and runs on any CI runner), a LibreOffice headless round trip, and a re-import through our own reader that gives the same typed document (modulo the ids the host assigns). Real Word, Excel and PowerPoint are checked by hand for each release, because LibreOffice is more forgiving than Office.
- **Risk we accept in the recommendation:** hand-written docx and pptx writers are our code to maintain, and the common failure is a file Office offers to "repair". The alternative that avoids this, the `docx` and PptxGenJS libraries run in the export webview, is option B in A.12.

**Board → PNG and SVG** are produced by the Board renderer **in the export webview** (Excalidraw's own exporters run on the validated document), as bytes with a size cap. The host checks the PNG signature. **SVG is read once more in Rust** with a small allow-list check (shapes, paths, text, `data:` images, and `<style>` only for `@font-face` with `data:` sources; no script, `foreignObject`, `use`, animation, external `href` or CSS `url()` to anything but `data:`), and refused if it fails. This is a C7 amendment: the host reads SVG text that our own code produced. **Board → PDF** uses the print renderer like the others.

**Export is not an escape route.**
- **Every export is started by the person,** from the pane's Export menu, and goes to a **host save dialog** (the same rule as `files.save`: the host shows the name and size first, then the OS dialog; executable names are refused; the quarantine mark is set, §4.3). The artifact never starts an export and never sees a path. **No tool, job or model can trigger one.**
- **A version carrying a ruled origin (ADR-0022) gets a confirmation for each export,** for every route: PDF, Office, PNG, SVG, the print dialog and Copy. It names the service ("This contains data from Gmail. The saved file won't expire or be removed when you disconnect"). This is not `cloud_consent` (that is consent to send content to a cloud model). ADR-0022 §5 says a person's own exports may include tagged content, marked with its origin: the PDF and Office properties record the origin names, the file name doesn't. §6's sentence "only with that origin's consent" is read this way.
- Exported files aren't tracked afterwards: once saved, they are the person's copy, and the dialog says so.

### A.4a The Sheets formula engine

- **Engine: IronCalc** (`ironcalc_base`, MIT or Apache-2.0, version 0.9.1 as researched), running **in two places from one pinned version**: in the Rust app, to compute cached values at export and to validate formulas at store time, and as WebAssembly in the frame (about 2.3 MB, loaded lazily from a hashed JavaScript module, A.3), for live recalculation while someone edits.
- **Excel compatibility is a stated subset.** The tool definition lists the supported function names. A formula that uses a function the engine doesn't implement is refused at validation ("`LAMBDA` isn't supported; use …"), so a cell is never silently wrong. The claim is "the listed functions give the same results as Excel on a test corpus", with the corpus (real budget, loan, grade and inventory workbooks) and the differences kept in the docs. Charts and Excel tables are the engine's known gaps, so charts are ours (rendered by recharts, §3) and tables are our metadata.
- **Formula safety is a positive list:** only functions on the supported list run. The list excludes anything that fetches (`IMAGE`, `WEBSERVICE`, `FILTERXML`, `RTD`, `STOCKHISTORY`), calls a service (`PY`, `COPILOT`), builds references from strings (`INDIRECT`, `OFFSET`), reveals the system (`CELL`, `INFO`) or calls code (`CALL`, `REGISTER.ID`, DDE), and no formula may reference another workbook. A link on a cell is a separate `link` field with the URL rules in A.2. **The list is checked again against the current formulas at export.**
- **Work is budgeted.** Evaluation counts the formula nodes it evaluates and the cells it fills, and stops with a typed error at a fixed budget, so `SUM(A:XFD)`, `SEQUENCE` over a huge range or a circular reference can't hang the app. A circular reference is a typed error naming the cells. Evaluation runs off the UI thread and is cancellable.
- **Excluded: HyperFormula.** Its licence is proprietary ("licensed, not sold"), read from the source file. Univer's open parts are Apache-2.0, but its import and export, slides and boards are commercial with watermarks, and its formula package is very large, so it isn't used as an engine.

### A.4b Board

- **Candidate: Excalidraw** (`@excalidraw/excalidraw`, MIT, 0.18.1), as the canvas and editor, and its `exportToSvg` and `exportToBlob` for PNG and SVG. **tldraw is excluded**: it needs a commercial licence key in production, read from its licence file.
- **The schema is a validated subset of Excalidraw's own element shape (A.10a).** Our validator accepts only the kinds in A.2 and their listed fields, so the editor opens a stored board with no converter. Excalidraw `link` and `embeddable` elements, free-draw strokes and unknown fields are refused by the validator, with a typed error for the model and a visible note for an imported or pasted board, never saved silently. Excalidraw's `restore` is only ever given validated data.
- **Offline, and only what we load.** The package is vendored with its fonts subset and inlined as `data:` URLs, and `EXCALIDRAW_ASSET_PATH` pointed at nothing outside the app. Embeds, the library browser, text-to-diagram and collaboration are **blocked by the CSP and the frame guard, not only by configuration**, because configured-off code is still shipped code. A test per feature shows the board makes no network request and opens no nested frame; the library's CDN font fallback is shown to be unreachable. A pasted image goes through the asset guard (A.2).
- **Links** in Boards, Docs and Slides never open from the frame. Opening one goes through the host, which shows the full URL (in punycode) first (the `open_link` path).
- **Size.** Excalidraw and its fonts take the library set past §3's budget unless fonts are subset hard (owner question 6). Whether it runs with `worker-src 'none'` (its main-thread fallback) is a check in the Board step.

### A.5 Import

Import turns a `.docx`, `.xlsx` or `.pptx` the person chooses into a typed document of the matching type. **The person starts it with the host's file dialog.** A file that came through a connected service's tool (a Gmail attachment, say) keeps that service's origin. A file the person picked has none (they gave it to us), and an imported file's text is **the person's file, not Almend's**: when a model later reads it, it is quoted as an untrusted excerpt, as any attachment is.

- **Where it runs.** In a **helper process under the existing OS sandbox** (ADR-0021: no network, no file system beyond what it is handed), not in the app's process. Parsing attacker-written Office files next to the keychain would otherwise be one parser bug away from the app, and a Rust thread can't be killed when it runs away. The helper reads the file's bytes from standard input and writes the typed document or a typed error to standard output. **If the helper proves impractical, the alternative is in-process import with a C7 amendment saying so, and the owner decides** (owner question 12).
- **Work is budgeted, not timed.** Inside the loops the importer counts cells materialised, formula nodes, nodes read and bytes allocated, and stops with a typed error at a fixed budget. A wall-clock limit on the helper is the last resort, and it can really kill the process.
- **Principles.** Only the typed model comes out. The original bytes are never executed, never re-embedded and never opened by another program. Anything the typed model can't hold is dropped and listed in a visible **import report** (what, where, how many). Nothing is dropped silently. Round-trip fidelity is not a goal: the report says what changed.
- **Third-party readers are used only on bytes the guard has already accepted,** held in memory, and never given a path. A reader that opens the file itself is not used.
- **The package guard (before any XML is read).** Compressed size at most 50 MB; total expanded size at most 256 MB, counted while streaming and never trusted from the headers; one entry at most 64 MB (16 MB for XML) and a ratio of at most 100:1 once an entry passes 1 MB; at most 5,000 entries (10,000 for `.xlsx`); only Stored and Deflate (encrypted entries refused; Zip64 refused only when its sizes pass these caps); no nested archives (an embedded zip or OLE container is dropped, never opened); no overlapping entry ranges; the sizes in the central directory must match the local header or data descriptor, or the file is refused; entry names with `..`, a leading `/`, a backslash, a drive letter, a NUL, a `%` escape or over 260 bytes are refused, and so are duplicate names (case-folded and unescaped). Nothing is ever extracted to disk.
- **The XML guard.** A streaming parser (`quick-xml`) with no DTD and no entity declarations: any `<!DOCTYPE` is refused with a typed error, and unknown entity and invalid character references are refused. Caps: depth 64, 256 attributes per element, 5 million nodes per part, 8 MB per text node, names 1 KB. **Elements are matched by their resolved namespace, never their prefix.** Style and numbering chains (`basedOn`, `numStyleLink`) are followed with cycle detection and a depth cap. Shared and array formulas expand only within the typed caps, and a sheet's `<dimension>` is never taken on trust.
- **Content types decide, not extensions.** The main part's content type must be the plain Word, Excel or PowerPoint one and must agree with the extension. **Macro-enabled types** (`.docm`, `.xlsm`, `.pptm` and the template and add-in variants) and any package holding a `vbaProject.bin` part or relationship are refused, even renamed. Macros never run and aren't read.
- **Relationships and fields.** External targets are never fetched. External images, attached templates, linked workbooks and OLE links are dropped, with the URL kept in the report as inert text. A hyperlink is kept only as `http`, `https` or `mailto` after parsing; `file:`, `smb:`, UNC paths and `ms-*:` links are dropped (a UNC link opened on Windows leaks the account's hash). **Field codes** (`HYPERLINK`, `INCLUDEPICTURE`, `INCLUDETEXT`, `DDEAUTO` and the rest) are never run: only the field's displayed result text is kept, and a `HYPERLINK` field passes the same scheme rule. Internal targets must exist in the package.
- **Dropped and reported, never parsed:** OLE objects, ActiveX, `vbaProject.bin`, custom UI, `altChunk` (embedded HTML, RTF or MHT), VML and its external image references, glossary documents, digital signatures (the report says "a signature was present; not verified and not kept"), custom XML, embedded fonts, thumbnails and printer settings, metafiles (`emf`, `wmf`; a raster fallback is used if the file has one), SVG inside Office files, data connections, query tables, Power Query and the data model, pivot tables, external workbook references (the cached value is kept, the formula is dropped), Excel 4 macro sheets, and sheet and workbook "protection" flags (the content is imported; the flag is reported as not kept). **Hidden content** (`vanish` runs, very hidden sheets, hidden rows and columns) is dropped with a report line, so a person never sees less than a model reads.
- **Images** go through A.2's asset guard.
- **Formulas on import.** The same positive list as A.4a: a formula with a function we don't support, or an external reference, becomes its cached value with a report entry.
- **Files we refuse with a clear error, not a prompt:** password-protected files (they are OLE containers, not zips, so they don't start with the zip signature) and the legacy `.doc`, `.xls` and `.ppt`. We don't take on a compound-file parser here. (The app's data tools already read `.xls` and `.xlsm` through `calamine`; that is a separate path this amendment doesn't change.)
- **Tracked changes and comments.** The import takes the document as Word shows it with all changes accepted, and the report says how many were. Comments are listed in the report and not imported (owner question 9). A Strict-OOXML file (a different namespace family) is refused with "Re-save it as a normal Word document"; only the Transitional variant is read.
- **What imports into each type:** Docs take styles as headings and paragraphs, lists, tables with header rows, images with alt text, links, page setup and the title and language; Sheets take tabs, typed cells, allow-listed formulas with cached values, number formats, widths, merges, freeze panes and defined names; Slides take the slide size, a mapping of each slide's layout to our nearest fixed layout, placeholders and text, bullets, images, simple tables and notes. **A typical free-form deck therefore imports as text, bullets, images and notes only**: shapes, charts, SmartArt, animations and free positioning go in the report. The owner should expect that (owner question 9).
- **Tests:** a synthetic zip bomb, an overlapping-entries zip, a duplicate-name zip, a `DOCTYPE` part, an external-entity file, a macro-enabled package renamed to `.docx`, a UNC hyperlink and a UNC `HYPERLINK` field, an `altChunk`, a 40-megapixel PNG, a shared formula over the full sheet, a `basedOn` cycle and a truncated file each give a typed error or a report, never a crash or a hang.

### A.6 The quality loop

**Guides.** Each type has a **guide**: a versioned prompt file next to the tool code (`crates/dn-artifacts/src/prompts/doc-v1.md`, and the same for the others), loaded by `include_str!` like the memory prompts, never written inline in code. It covers what good looks like (structure, headings, a slide's one idea, no walls of text, units and totals in sheets) and the mistakes to avoid. The structure itself is in the tool schema (A.2).

**Checks, in order, bounded.**

1. **Schema and accessibility validation** (Rust, every write): A.2.
2. **A layout report, from the export webview's print renderer** (not from the pane, so it exists on a desktop whether the pane is open or not). It measures typed facts: text that overflows its box or slide, an empty placeholder, a table wider than the page, a slide with more than a set amount of text, an image that didn't load, a formula cell showing an error. It is **the same for the same fonts and engine** (the fonts are bundled, so nearly the same everywhere), not "deterministic". The tool result waits for it up to 10 seconds, then says "layout not checked". **On the Node and in the CLI it is skipped, and says so.** The report holds codes, ids and numbers only, never document text, and carries the version's origins (A.2).
3. **A visual check for models that can see.** The host captures each flagged page or slide from the export webview at a fixed width, using the engine's own capture call in `dn-print` (counted in the `unsafe` exception, owner question 2), and shows the images to the model together with the report, so it fixes cramped tables, overlap and an unbalanced slide.
   - **Bounded:** two rounds, at most the flagged pages plus four, and a total image budget per run. The result is shown to the person whatever it is.
   - **Its own run.** It is a separate sub-run whose only tools are `artifact_patch` and `artifact_guide`, and a typed summary goes back to the chat. Text inside a rendered, imported document can carry instructions, and this keeps what the model reads in an image from reaching the chat's tools.
   - **A model that can't see images skips it, visibly.** Whether a model can see is a stored property of the model entry (set when it is added: a local vision model has its projector file and the server reports vision support; a cloud model is listed with it). If it isn't known, it counts as not seeing. The pane shows "Visual check skipped: this model can't see images". Nothing is faked from text.
   - **Origins apply to the images.** If the version carries a ruled origin and the model is a cloud model, the check needs that origin's `cloud_consent`, exactly as for any other use of the content.
   - **Cost.** It is **off by default for models the person pays for per use (BYOK)** and on for local models that can see and for models the person turns it on for (owner question 13).
4. **No checks run on a document the person is editing by hand.** The person has the checker (warnings, A.2).

**Evals.** A new suite, `dn eval artifacts`, runs each case through the **real artifact executor** over several turns (repairs included), because the existing parity suite makes single calls with mock tools. A browser-driven stage renders the results for the checks that need a rendered page (layout report, exports opening). Each type has **at least 25 cases** in the repository, with fixed seeds, so a threshold means something:
- **Docs:** a two-page report from notes; a memo from a long thread (synthetic: nothing from a person's mail, ADR-0022 §5); a README rewritten as a guide; and more.
- **Sheets:** a monthly budget with formulas and totals; a loan schedule; a grade book with a chart. Formula results are compared with known values.
- **Slides:** a ten-slide pitch deck with a chart; a short training deck with notes.
- **Board:** a process flow with decisions; a mind map.
- **Scores per run:** valid on the first write; valid within two repair calls; layout report clean; export opens and re-imports to the same typed document; accessibility checks pass; formula values correct; and a **judged score**: a pairwise judge (`dn eval judge`) compares rendered pages with a reference, and the win-or-tie rate against it is reported. Each is run on a set of local models and on the cloud models the owner names, and the table is published in the docs.
- **A type ships as "recommended"** only when cloud models reach a threshold the owner sets (recommended: first-write-valid at least 80%, valid-within-repairs at least 95%, and a judged win-or-tie rate of at least 60%). Small local models run below it, and the pane says so (owner question 8).

### A.7 Editing in the pane

**A person's edits are made in a working draft kept on the device, and become one version** when the person leaves the editor, stops typing for a minute, or exports, and at most every five minutes. Otherwise versions would number in the hundreds. The draft is checked by the same Rust validation as a model's write on each save to it. A new version is `created_by: user` and **keeps the origins** of the version it came from (ADR-0022).

The frame draws and edits, and sends typed operations to the host through the bridge's existing port, never HTML. **The host trusts the render record, not the operation:** the base of an edit is always the version that render shows, a new version takes that version's origins, and edits are their own method with their own rate limit and size cap, coalesced. A forged edit from a bug in the frame can therefore neither drop origins nor claim an older base. Typed artifacts declare no capabilities (A.1), so even a forged person-edit gains no grants.

The editors render content as React elements, with no `innerHTML` and no HTML or Markdown preview (§6's C7 amendment holds).

- **Docs:** a block editor on ProseMirror through Tiptap (MIT; its paid extensions are not used), restricted to the schema's blocks and marks, so the editor can't produce anything the schema can't hold. Its link-opening is turned off (links go through the host).
- **Sheets:** a grid editor over the engine's model (cells, formulas with live recalculation, number formats, column widths, tabs, insert and delete rows and columns). The grid is ours, virtualised, built from `@almend/ui` pieces; whether the engine's own component serves better is decided in the Sheets spike.
- **Slides:** a form-based editor (layout picker, text fields, image, table, chart, notes, reorder, add and delete a slide). No free dragging in v1.
- **Board:** Excalidraw's own editor, with our schema checked on save.
- The pane's history lists model and person versions. A4 builds its own per-block, per-cell-range, per-slide and per-element text diff over typed documents, and the generic diff view (§6) later reuses it.

### A.8 What is free and what is paid

**Recommendation: creating, editing, importing and exporting all four types is free, in every build.** §7 lists the paid features as installed apps and shared storage across people, and this amendment adds none. (Sync across devices and encrypted links are separate decisions under ADR-0015 and ADR-0016 and aren't changed here.) A person who can make a deck but not save it would find the app broken, and these features run on the device, so they cost us nothing to serve. Owner question 7.

### A.9 Where this runs

The Rust parts (validation, `dn-office` writers and readers, the formula engine) don't need a window, so **the Node (ADR-0014) can produce `.docx`, `.xlsx` and `.pptx` bytes for a desktop that asked for them.** The desktop runs the save dialog, the confirmation and the quarantine mark; the Node has no pane, so no tool, job or model there can start an export. PDF and image export need a web engine, so they run on a desktop. The layout report and the visual check need one too, and are skipped on the Node, visibly. The iPhone app (ADR-0019) shows typed artifacts through the same renderer and exports nothing in v1.

### A.10 New libraries

Every row needs the owner's OK (owner question 5) and a line in `docs/dependencies.md` when its step adds it. The facts below were read from each project's own licence file, registry page and advisory list on 2026-12-11, and each is read again, with the pinned version and the advisory ids, in the step that adds it. `cargo deny` and the UI licence check are run on the real tree at that step; the allowed licences are in `deny.toml` (MIT, Apache-2.0, BSD, ISC, MPL-2.0, Zlib, CC0 and Unicode).

| Library | Used for | Licence | Version line, size | Maintenance and advisories | Fit |
|---|---|---|---|---|---|
| `rust_xlsxwriter` (Rust) | `.xlsx` writer | MIT or Apache-2.0 | 0.105; 78 packages | Active; none known | Passes `cargo deny` |
| `ironcalc_base`, `ironcalc` (Rust) | Formula engine; xlsx read, only on guarded bytes | MIT or Apache-2.0 | 0.9.1; about 126 packages | Active; one maintainer on npm; none known | Passes; its xlsx crate uses `zip` 9 and `quick-xml` 0.42 |
| `@ironcalc/wasm` (frame) | Live recalculation | MIT or Apache-2.0 | 0.9.1; 2.3 MB (about 0.7 MB compressed) | Same project | Needs `'wasm-unsafe-eval'` on Sheets frames (A.3) |
| `@excalidraw/excalidraw` (frame) | Board canvas, PNG and SVG export | MIT | 0.18.1; about 3 MB JS plus fonts (13 MB, subset to about 3 MB) | Very active; an XSS advisory in 0.18.0, fixed in 0.18.1 | Full tree scan at the step; its network features blocked and tested (A.4b) |
| Tiptap starter kit and ProseMirror (frame) | Docs editor | MIT (paid extensions not used) | 3.x; about 0.5 MB, to be measured | Active; two advisories fixed in 3.30.x | Pin at 3.35 or later |
| `image` (Rust), with its PNG, JPEG, WebP and GIF decoders | Re-encoding every asset | MIT or Apache-2.0 | Not in the lockfile today | Active | Chosen at the step; memory-safe decoders only |
| A graph layout library for Board (`dagre`, MIT, in the frame) | Auto-placing flow diagrams | MIT | About 0.1 MB | Mature | Alternative: our own simple layered layout |
| `zip`, `quick-xml` (Rust) | OOXML writers and the import guard | MIT | Already in the lockfile (9.8 and 0.42) | `zip` had many advisories before 9.0.5; 9.8 passes | Pin the minimum patched version |
| `calamine` (Rust) | Only if the Sheets spike prefers it for xlsx read, on guarded bytes | MIT | Already in the lockfile (0.39) | Active | Optional |
| `dn-print` dependencies | PDF and captures through each engine | MIT, Apache-2.0 | `webview2-com`, `objc2*`, `webkit2gtk`: all already in the lockfile through Tauri | – | Need rows in `docs/dependencies.md`; the `unsafe` exception is owner question 2 |
| CI-only tools | Checking exports | Open XML SDK validator (MIT), LibreOffice (MPL-2.0), poppler's `pdffonts` and `pdftotext` (GPL, run as separate programs in CI, never shipped) | – | – | Not in the app |

- **Considered and not chosen:** `docx-rs` and `umya-spreadsheet` (pinned to a `zip` with open advisories), the `docx` and PptxGenJS npm packages (good, MIT, kept as option B), Typst (Apache-2.0, tagged PDF, a second layout engine and about 350 packages with a `quick-xml` advisory, RUSTSEC-2026-0194 and RUSTSEC-2026-0195), `pdf-lib`, `jsPDF` and `pdfmake` (a PDF written by code in the frame would have to cross the bridge as bytes), `fast-xml-parser` and `jszip` (the importer is in Rust), Univer and FortuneSheet (grid UIs without our export needs, with commercial parts in Univer's case), `mammoth` (its XML parser is old), ExcelJS (stale and large). HyperFormula and tldraw are excluded by their licences.
- **Budget.** §3's table says about 4.8 MB; `docs/dependencies.md` records about 4.3 MB measured, and this amendment uses the measured figure. The additions, all lazy, project to: IronCalc 2.3 MB, Excalidraw 3 MB plus about 3 MB of subset fonts, Tiptap and ProseMirror about 0.5 MB, the four renderers about 1.5 MB, the layout library 0.1 MB: about 10 MB more, **about 14 MB in all**. Owner question 6 asks to raise the bound from 10 MB to 20 MB.

### A.10a What can be reused (checked 2026-12-11)

Licences below were read from each project's own licence file or registry field, not from memory. "Depend" means use as a library or tool; "adapt" means copy or adapt text or code into this repository with credit and the licence kept; "read" means ideas only. Anything not read from a primary source is marked as unverified and is read-only for us. Each step re-reads the licence at the commit or version it uses.

**Anthropic's published skills** (`github.com/anthropics/skills`, read at commit `c82f95b`). The repository has no root licence file. Its README says the skills, **including the document skills `docx`, `pdf`, `pptx` and `xlsx`, are open source under Apache-2.0**, and the `LICENSE.txt` of each of those skills, of `skill-creator` and of the others read is the standard Apache-2.0 text. (`doc-coauthoring` has no licence file, so it is read-only.) What we may adapt, with credit, the licence text kept and changes marked:

| What | Where it helps | Notes |
|---|---|---|
| The QA checklists and gotcha lists in the `docx`, `pptx` and `xlsx` skills (leftover placeholders, font substitution, unescaped `&`, formula errors, "a passing validator is not proof Office opens it") | The guides (A.6) and the layout report's checks | Text; adapt freely with credit |
| The shape of `validate.py` (unpack, check against schemas, compare with the original, report with a fix hint) and the render-then-look loop (convert to PDF, then to page images, then inspect) | The export tests and the visual check (A.4, A.6) | Their scripts are Python for a skill sandbox; we reuse the method, not the scripts |
| `skill-creator`'s eval layout (cases, a grader prompt, a with-and-without benchmark, JSON schemas for results) | `dn eval artifacts` (A.6) | Adapt the grader and benchmark structure |
| The 10 slide themes in `theme-factory` (colours and font pairings) | The fixed themes (A.3) | Palettes only; each font's licence is checked before it is bundled |
| `recalc.py`'s idea: recalculate on a copy and report errors and uncomputed cells | The formula checks at export (A.4a) | Our engine does this in Rust |

**Read only:** the OOXML schema files bundled inside those skills (their own terms are unverified; the schemas come from ECMA-376 or the Open XML SDK instead), the fonts in `canvas-design`, and anything `THIRD_PARTY_NOTICES.md` lists.

**Validators, oracles and test patterns** (all run in CI, none is shipped):

| Tool | Licence (read) | Use |
|---|---|---|
| Open XML SDK validator (`dotnet/Open-XML-SDK`) | MIT | Depend; the schema gate per Office version |
| OOXML-Validator CLI (`mikeebowen/OOXML-Validator`) | MIT | Depend; wraps the SDK validator for `.docx`, `.pptx`, `.xlsx`, JSON output |
| python-docx, python-pptx, openpyxl | MIT | Depend; independent readers that check our files' text, sheets and formulas |
| XlsxWriter and `rust_xlsxwriter` tests | BSD-2-Clause; MIT or Apache-2.0 | Adapt the pattern of comparing output with files made by Excel |
| LibreOffice headless | MPL-2.0 and LGPL-3.0+ for the code (a GPL-3.0 notice file is also in the repository) | A separate CI program for round trips and page images; never linked or bundled |
| veraPDF | GPL-3.0 and MPL-2.0 (dual) | A CI program, under its MPL-2.0 option, for PDF/UA and PDF/A checks; never bundled; a documented check for now, and in CI only after the owner approves the workflow change (Amendment B.8) |
| qpdf, `pdf.js` | Apache-2.0 | CI structure checks and render checks |
| axe-core | MPL-2.0 | A dev dependency for the renderers' accessibility tests; unmodified use is fine |
| poppler (`pdftoppm`, `pdftotext`) | Not read (understood to be GPL) | A CI program only |

No real-world corpus (Apache POI's test files, GovDocs, SafeDocs) is redistributable as far as read, so **golden and eval inputs are synthetic, built by our own writers.**

**Eval sets.** No existing set is both about generating documents and redistributable. PPTC and PPTAgent are MIT (repository licence only; their datasets have their own terms, unread): we take their task design and judge rubric (content, design, coherence), not their data. SpreadsheetBench (CC BY-SA 4.0 in its README) and SheetCopilot (GPL-3.0) are read only: ShareAlike or GPL would pull our eval set under their licences. DocBench has no licence and measures reading, not generation. Our cases stay synthetic.

**Schemas and models, and what they change.**

- **Board adopts Excalidraw's element shape (MIT)** for its closed schema, a validated subset of it (rect, ellipse, diamond, text, line, arrow, frame, image, with its bound-element and binding fields for connectors), so the vendored editor opens a board without a converter. Kinds our exporters can't write (free-draw, embeddables, links) are refused by the validator. This replaces A.4b's "converter in both directions" with a validator.
- **Docs: the A1 step decides** whether the closed schema in A.2 is Tiptap's own JSON (`{type, attrs, content, marks}`, MIT) restricted by our validator to our blocks and marks, or ours with a mapping. Adopting Tiptap's shape saves the editor mapping; the cost is that tool calls carry its nesting. The decision and its reason are recorded in the step's PR.
- **Sheets: the IronCalc workbook** (`MIT OR Apache-2.0`) is the model behind our typed sheet; our `cells` map is a thin view of it.
- **Slides** has no open model to adopt. PptxGenJS's objects (MIT) and Google's Slides API page-element shapes (read for ideas only; not copied) are the references.
- **Read for ideas only:** Lexical and Slate (MIT, nothing gained over Tiptap), JSON Canvas (MIT, too small for Board, possible later as an import), Marp, Slidev and reveal.js (MIT, Markdown-based, possible later as an import), Pandoc's AST (GPL-2.0).

**What this changes in the amendment.** The quality loop's scripts in those skills are Python meant for a skill sandbox, and ours run in Rust on the device, so we reuse their checklists, report formats and grader structure, not the scripts. A.4b's converter becomes a validator. The CI list in A.10 gains OOXML-Validator, python-docx, python-pptx, openpyxl, veraPDF, qpdf and axe-core. Each is listed with its licence in `docs/dependencies.md` as a CI-only tool when its step adds it, and anything adapted from the skills is credited ("adapted from anthropics/skills, Apache-2.0, commit …") in the file that uses it and in `docs/dependencies.md`. veraPDF is a documented check until the owner approves adding it to CI (Amendment B.8).

### A.11 Threat model changes

`docs/security/artifact-sandbox.md` gets a section per step before it ships.

| Change | New risk | Control |
|---|---|---|
| Typed documents | A model puts script, a link or a path in data | No model code runs for these types; a closed schema with caps; links by scheme; ids and names constrained; assets rewritten by the host; the renderer draws React elements only; no capabilities declared |
| The renderers, editors and engine in the frame | A bug in our own frame code | They are in `/lib/` (hashed, in the escape suite); the same sandbox; no `innerHTML`; Sheets and Board frames alone get `'wasm-unsafe-eval'`, set by the host from the stored type, with a test that a React frame can't use it |
| The export webview | Markup or a request that leaks content | No frame output is ever loaded into it; full C3 policy; a request filter per engine; one load, no navigation; no capability on the label (tested); teardown on timeout and exit; escape-suite rows for markup and CSS network requests run against it |
| `dn-print` and its `unsafe` | A memory-safety bug in the calls | Files pinned in `xtask-unsafe`, small, reviewed; output goes to an app-managed temporary file, then to the path the person's save dialog gave |
| Rust Office writers | A malformed file; an injected relationship or field; an injected formula | Escaping writer only; fixed relationship and field types; typed cells decide formula or text; a positive function list re-checked at export; golden-file validation in CI |
| Import | Zip bombs, XML attacks, external references, field codes, macros, hash leaks, huge images, runaway work | A.5's guard, budgets and tests; a helper process under the OS sandbox; only the typed model comes out |
| Exports | Data leaving: an export of mail-derived content; a saved program | Person-started only, no tool can start one; the host save dialog; a confirmation naming the service for every route, and the origin recorded in the file; quarantine marks; executable names refused |
| The visual check and the layout report | Images or reports carry instructions or mail; mail reaches a cloud model | Reports carry no text; results carry origins; images need `cloud_consent` for ruled origins; the check is its own sub-run with only the patch and guide tools; skipped for a model that can't see |
| Imported content read by a model | Prompt injection from the file | Quoted as an untrusted excerpt, as an attachment |
| Person edits through the port | A forged edit drops origins | Base and origins come from the render record; own method, rate limit and size cap; no capabilities to gain |
| Boards | The vendored whiteboard calls out, or loads a CDN, an embed or a library | CSP and frame guard (not configuration) block each; a test per feature |
| Per-type frame CSP | A looser policy for two types | Chosen by the host from the stored type; the WebAssembly ships in a hashed module, no fetch; tests |

### A.12 Options considered

| Option | For | Against | Verdict |
|---|---|---|---|
| **A. Typed models, Rust exporters, engine print for PDF** | Real, editable files; no model code runs; the same validation for everyone; Office files can be produced on the Node | We write and maintain docx and pptx writers; PDF layout differs by operating system; `unsafe` in `dn-print` | **Recommended** |
| B. Typed models, but exporters are JavaScript libraries (`docx`, PptxGenJS, SheetJS Community Edition) in the export webview | Maintained libraries; less code of ours | More libraries in the app; the bytes come from a webview; no Node export; SheetJS CE can't write styles | The fallback if option A's writers prove too costly |
| C. Free HTML or React written by the model, converted to Office by a tool | The model keeps full freedom | The converter has no structure to use: pictures of text, lost styles, "repair" prompts; model code still runs | Rejected |
| D. A skill that runs Python document libraries in the skill sandbox (ADR-0021) | Exists, flexible | Needs a managed runtime; the result is a file, not an artifact the person can edit; no preview in the pane | A useful extra, not the design |
| E. Typst for Docs, with typed models | Tagged PDF/UA, the same output on every system | A second layout engine; about 350 packages and an advisory exception; a different look from the screen; no use for Slides or Board | Option for the PDF question only |
| F. Print dialog only for PDF | No `unsafe`, no new code | The person drives the OS dialog (which also offers mail and cloud drives, so the confirmation in A.4 comes first); settings are theirs; no capture, so **no visual check** | A step on the way if the owner won't allow `unsafe` |

### A.13 Rollout order

Each step is its own PR (or a few) and has its threat-model section, escape tests and tests of its own. **Screens go to the Design System for the owner's review before they are built.**

**Dependencies on other work.** Typed artifacts don't use the bridge's grants. They do need three shared pieces that §4.3 and §6 also need, so A1 builds them once, for both: the host save dialog with the name-and-size confirm, the refusal of executable names, and the quarantine marks (the `files` capability reuses them). A4 builds the typed diff and history (§6's generic diff view reuses it later). Frame-to-host messages (edits, the layout report) use the bridge's existing port.

1. **A1: Docs foundation, the save dialog pieces and the PDF spike.** `dn-core` types, the schema, validation, assets, caps, the typed tools, the guide and the renderer. The PDF verification spike on three engines (A.4). *Design System: the Docs view, the pane bar, the Export menu, the save confirm and the per-export origin confirmation.*
2. **A2: PDF export** with `dn-print` and the export webview, if the spike passes and the owner allows the exception. *Design System: the export dialog, with what each system can do.*
3. **A3: `.docx` export and import**, with the writers, the helper process, the package guard and the import report. *Design System: the import report.*
4. **A4: the Docs editor,** the typed diff and history, the layout report, then the visual check for Docs. *Design System: the editor, the history list, the "Visual check skipped" status.*
5. **A5: Sheets:** the schema, the engine in Rust and the frame, the per-type CSP, the grid, `.xlsx` export and import, charts. *Design System: the grid, the tab bar, the formula bar and the chart dialog.*
6. **A6: Slides:** themes, layouts, tables and charts, the form editor, `.pptx` export and import. *Design System: the slide strip, the layout picker, the theme picker.*
7. **A7: Board:** Excalidraw vendoring, the element validator, layout, PNG and SVG export. *Design System: the board chrome around the canvas.*
8. **A8: `dn eval artifacts` and the published scores,** which gate the "recommended" label of each type, run per type as it lands.

Docs, PDF and `.docx` go first because they are the most asked for, they use the least new technology, and they test the PDF question that Slides and Board also depend on.

### A.14 Consequences

- **Easier:** a model can make a finished-looking document, sheet, deck or board that works offline and leaves as a real file; edits by id are more reliable for small models than text patches, and a tool schema lets a local model's output be constrained; Office files can be produced on the Node.
- **Harder:** four schemas, renderers and editors to build and keep; our own OOXML writers to keep valid across Office releases; the PDF look differs by operating system; the library set grows; two frame types get a looser CSP.
- **Revisit:** the exporter choice (option B) if validity bugs outweigh the benefits; PDF/UA tagging if a path gives it; the theme set and layouts after the first evals; a template gallery on this engine.

### A.14a Reuse first

The owner's standing rule for this work is: **wherever possible, don't reinvent the wheel.** Reuse open-source tools, libraries and skills instead of writing our own, as far as their licences allow.

- **Before each step in A.13 is built,** its PR looks for existing open-source work (libraries, validators, guides, skills, eval sets, schemas) and records in the PR body and in `docs/dependencies.md` or the skill files **what was reused and why anything wasn't.** A step that writes something an open-source project already does well needs a stated reason.
- **Licences are read from the source,** not remembered. A licence that allows depending on a library is not one that allows copying its text; "source-available" is read-only for us. What we adapt is credited where it is used.
- **What this changes in the design:** nothing in A.2 to A.12 is withdrawn. Where a reuse candidate would replace something we planned to write (a validator, a schema, a guide), the step adopts it and records the change. The first findings are in A.10a.

### A.15 Questions for the owner, with recommended answers (all accepted as recommended, 2026-12-11)

1. **Typed models, instead of free HTML or React, for Docs, Sheets, Slides and Board?** Recommended: yes. They are what makes real, editable exports possible, and they remove model-written script from these four types.
2. **PDF and the visual check's page capture through each engine's own calls, with a new `dn-print` crate and an `unsafe` exception (a few files, Windows and macOS, pinned like the sandbox launcher)?** Recommended: yes, after the verification spike passes on all three. **No also means no visual check**, and PDF falls back to the print dialog (F) until the owner decides again.
3. **Office files written by Rust (option A), with the JavaScript libraries as the fallback (B)?** Recommended: Rust, with golden-file validation in CI.
4. **A looser frame CSP for Sheets and Board only (`'wasm-unsafe-eval'`, with the WebAssembly in a hashed module)?** Recommended: yes, per type, set by the host, with escape tests. This loosens C3, which this ADR said stays unchanged.
5. **The libraries in A.10:** `rust_xlsxwriter`, `ironcalc_base` and `ironcalc`, `@ironcalc/wasm`, `@excalidraw/excalidraw`, the Tiptap starter kit with ProseMirror, `image`, and `dagre`, each with its version pin and the CI-only tools. Recommended: approve each, with the versions and advisories read again at its step.
6. **Raise the library budget bound from 10 MB to 20 MB on disk** (about 14 MB projected, all lazy)? Recommended: yes.
7. **Free or paid:** create, edit, import and export of all four types free; the paid features stay as §7 has them. Recommended: free.
8. **When is a type "recommended"?** Cloud models must reach first-write-valid at least 80%, valid-within-two-repairs at least 95% and a judged win-or-tie rate of at least 60% on at least 25 cases, and small local models are labelled as likely to struggle. Recommended: these thresholds.
9. **Import choices:** tracked changes accepted and counted; comments listed in the report and not imported; hidden content dropped with a report line; password-protected and legacy binary files refused; **a free-form deck imports as text, bullets, images and notes only**. Recommended: as written.
10. **Rollout:** Docs, PDF and `.docx` first, then Sheets, Slides and Board, each behind its own owner-reviewed screens. Recommended: this order.
11. **The Sheets limits:** 100,000 filled cells, 20,000 rows by 100 columns a tab, an over-cap import refused rather than cut; and 100 images and 40 MB of assets per artifact. Recommended: these.
12. **Import in a helper process under the OS sandbox,** or in the app's process with a C7 amendment? Recommended: the helper process.
13. **Is the visual check on by default?** Recommended: on for local models that can see, off for pay-per-use cloud models until the person turns it on, with the cost shown.

### Reviews of this draft

Before opening, two independent reviews were run on the first draft: one on security and one on design and buildability. Their findings changed the draft as follows:
- **High (security).** The first draft loaded a sanitised snapshot of the frame's page into a second webview. A host can't read a cross-origin frame's DOM, so the frame would have sent it, and its markup and CSS could have made requests that `script-src 'none'` doesn't stop. It now loads only our own print renderer with the host's validated data and a full policy plus a per-engine request filter (A.4). Derived tool results (layout report, errors, conflict lists) were untagged and could have carried mail into a chat; they now carry the version's origins and no document text (A.2, A.6).
- **Medium (security).** Per-type CSP for WebAssembly and fonts (A.3); import in a sandboxed helper with work budgets instead of a wall-clock limit (A.5); the import drop list gained field codes, `altChunk`, VML references, hidden content and resolved-namespace matching (A.5); safer writers and a positive formula list (A.4, A.4a); forged edits and origins through the port (A.7); an export confirmation that isn't `cloud_consent`, covering every route (A.4); the Node can't start an export (A.9); `dn-print` writes to a temporary file and runs asynchronously (A.4); every asset is re-encoded (A.2).
- **Blockers and majors (design).** The snapshot design was unbuildable and contradicted itself (fixed as above). The frame CSP change was missing (A.3, question 4). The rollout's dependencies were wrong (A.13). The visual check's capture path and its link to the `unsafe` question were unstated (A.4, A.6, question 2). Evals needed a new suite and enough cases (A.6). The Sheets caps contradicted each other and cut data (A.2). Assets were copied into every version (A.2). Slides lacked tables and charts, and Board lacked coordinates, a theme and an accessible outline (A.2, A.3). Small models needed schema-bearing tool definitions (A.2). Sheets lacked row and column operations (A.2). The library table was incomplete (A.10).

## Amendment B (accepted, 2026-12-14): tagged PDF for Docs, written by our own layout with `krilla`

**Status:** Accepted 2026-12-14. Docs get tagged, accessible PDF through a new `dn-docpdf` crate using `krilla` with its `raster-images` feature off. It is built after A2 (`dn-print`); nothing in it is built yet, and the dependency is added in the PR that builds the crate, with its rows in `docs/dependencies.md` and a `cargo deny` check. veraPDF stays a documented check until adding it to CI is approved (a workflow change). **Issue:** #826.

### B.1 Why

A.4 sends PDF through each engine's print path and says plainly that it promises no tagging. The macOS spike wrote `Tagged: no`, and the other two engines are unverified. A screen reader gets no headings, lists, tables or picture descriptions from such a file. Docs is the type most likely to be read by someone who needs them, and it is the type whose structure we already hold in a validated, typed form (`almend.doc/1`), so tagging it is possible without guessing.

### B.2 The proposal

For **Docs only**, write the PDF ourselves from the validated document with `krilla` (MIT or Apache-2.0), which writes a tagged PDF and checks the PDF/UA-1 rules as it writes (it refuses to finish a file that breaks one it can see, for example a missing outline or a picture without a description). Sheets, Slides and Board keep the engine path from A.4.

The engine path stays for Docs too, as **Print…** (the system dialog), because that is what people expect from "print". The export dialog says which one it is: "PDF (tagged for screen readers)" and "Print…". The dialog names what each gives and what it doesn't.

This builds its own layout although option E (Typst) was rejected as a second layout engine, because the cost differs: Typst brings a few hundred packages and two advisories (RUSTSEC-2026-0194 and RUSTSEC-2026-0195), while `krilla` brings a small permissive tree (66 crates, no advisories) and the layout stays ours to test, with B.6's structure comparison holding it to the screen renderer.

### B.3 What our layout has to do

`krilla` writes pages; it does not lay text out. We would write, in a new crate (`dn-docpdf`, no `unsafe`, no window needed, so the Node can run it too):

- **Fonts.** One bundled text face with Latin, Cyrillic and Greek, plus one for Arabic script and one for CJK, subset into the file (SIL OFL fonts, licences recorded). Fallback by script run, never by system font, so the file looks the same on every computer.
- **Shaping and line breaking.** `rustybuzz` (already used by `krilla`) with `unicode-linebreak`, and `unicode-bidi` for right-to-left runs (Persian, Arabic, Hebrew) with mixed-direction lines, digits and punctuation placed by the bidi rules. This is where the most risk and most test cases are.
- **Blocks.** Headings 1 to 4, paragraphs, nested lists (marker and body tagged `Lbl` and `LBody`), quotes, callouts, code (monospace, no wrapping inside a word, long lines wrapped at the page edge), dividers and page breaks.
- **Tables.** Header cells tagged `TH` with their scope, column widths from content with a minimum, rows that split across pages with the header row repeated (the repeat is an artifact, not read twice).
- **Pagination.** A4 or Letter, margins, widows and orphans, "keep with next" for headings, no heading alone at the foot of a page.
- **Pictures.** From the asset store; a `Figure` with the description as its alt text, followed by its caption; a decorative picture is an artifact.
- **Links.** Real link annotations, with the link's words as the tagged content, only to the addresses the validator already allowed.
- **Metadata.** The document's title and language, `DisplayDocTitle`, the author the host sets (never the model's text), and the origin names required by ADR-0022.
- **Outline.** A bookmark per heading.

### B.4 Effort

About four to six weeks for one person for a first release that is right for Latin and right-to-left text, with tables and pictures, plus about a week for CI checks. The risk is concentrated in bidi lines, table splitting and font coverage. A first release can say plainly what it doesn't cover (below) and ship Latin and Persian first.

### B.5 Cost: the dependency

Checked on 2026-12-14 with `krilla` 0.8.2 in a scratch project outside the repository:

- **Licence:** `MIT OR Apache-2.0`. Across the whole tree (66 crates besides the project): MIT, Apache-2.0, Zlib, BSD-2/3, Unicode-3.0, 0BSD, Unlicense and BSL-1.0 options; `cargo deny check licenses` with this repository's `deny.toml` finds nothing it forbids.
- **Advisories:** `cargo deny check advisories` reports none.
- **Size:** 66 crates, of which the image decoders (`png`, `zune-jpeg`, `gif`, `image-webp`) are behind the default `raster-images` feature. We would turn that off and pass pictures our own asset store already decoded and re-encoded (A.2), so the decoders in the tree are the ones we already audit.
- **`unsafe`:** `zune-jpeg` is already accepted (see `docs/dependencies.md`); any other `unsafe` in the tree is third-party and covered by `cargo deny`, not by our `xtask-unsafe`.

### B.6 Two renderers, and how they don't drift

Docs would have two page renderers: the screen view (HTML, in the frame, A.3) and the PDF (`dn-docpdf`). They would drift in line breaks and page breaks unless we hold them together:

1. **One source of truth:** both read the same validated document; neither reads the other's output.
2. **The PDF is the thing that is checked:** a fixed test document (all block kinds, right-to-left text, a table that splits, a picture) is rendered to PDF, and CI compares its text order and structure tree with the screen renderer's reading order (headings, lists, table cells in the same order, the same alt text), not its line breaks. Line breaks may differ; content and order may not.
3. **The export dialog says it:** "The PDF is laid out by Almend, so line breaks can differ from the page you see."
4. **A new block kind** doesn't pass CI until both renderers handle it (a test over the schema's block list, as for capabilities).

### B.7 Spike

The spike is a throw-away project, not in the repository: one document with a heading, a paragraph, a Persian paragraph, a list, a table with header cells and a figure with alt text, written with `krilla` as PDF/UA-1. `krilla` finished it with its own PDF/UA-1 validator on. The first attempt was refused (`MissingDocumentOutline`: PDF/UA needs a bookmark outline); after adding an outline the validator accepted the file, so the check does catch real omissions, and the file has a structure tree, `MarkInfo` marked, the language, the title in the document information and XMP, `pdfuaid:part` 1 and an outline. **veraPDF 1.30.4, PDF/UA-1 profile, run on 2026-12-14: compliant** (106 rules passed, 0 failed; 730 checks passed, 0 failed). A control file with no tagging (made by macOS `cupsfilter`) failed the same profile, so the check does tell the two apart. veraPDF was the plain installer package from software.verapdf.org (SHA-256 `04415ef3f149526a3048b9889723e81320ddf013bd891bcc7f0f297f3eadcc23`; its detached signature verified as good against key `13DD 102B 4DD6 9354 D12D E5A8 3184 8632 78B1 7FE7`, the fingerprint veraPDF publishes), run with Temurin JRE 21.0.13.1+2 (`OpenJDK21U-jre_aarch64_mac_hotspot_21.0.13.1_2.tar.gz`, SHA-256 `848feb1906c7de79de4f8391636042193fbd46eff86e26299506c4656f62c260`, equal to Adoptium's published value). Both ran from scratch folders by explicit path and were deleted afterwards. A pass means the structure rules a program can check; it says nothing about reading order or the quality of the descriptions (B.9). The spike used the system font and one line per block, so it says nothing about layout quality.

### B.8 Checking it

For now veraPDF with the PDF/UA-1 profile is a **documented check**, run by hand (step and result in the PR that builds `dn-docpdf`); running it in CI is a later step that needs the owner's approval of a workflow change. The check is (MPL-2.0 option, a separate program, never shipped) on the fixed test document, and `qpdf --check` and `pdftotext` for text order. veraPDF needs a Java runtime, which CI has. A.4's engine PDF is checked the same way, and the check is expected to report it as untagged; the dialog says so.

### B.9 What it still won't cover

PDF/UA-1 includes rules that a program can't check (reading order that makes sense, meaningful alt text, a table whose header cells are really headers). We check structure, not meaning. Sheets, Slides and Board PDFs from the engine path stay untagged. Math has no tagging in v1. The model-written alt text is only as good as the model's (the validator requires it to exist). Complex scripts beyond Latin, Cyrillic, Greek, Arabic script and CJK are out until a font for them is bundled.

### B.10 Decision

Accepted for Docs. Adding `krilla` happens with the crate, with the maintainers' approval of that PR and a row in `docs/dependencies.md`.

## Amendment C (proposed, 2026-12-15): free-form artifacts that work: skills hold the know-how, the app holds the guarantees

**Status:** Proposed. This amendment changes no code. Each step in C.9 is built in its own PR, and screens go to the Design System before they are built. It covers the artifacts that are **not** typed documents (A.2): React and HTML pages a model writes freely, such as a to-do list, a tracker, a table, a dashboard, a form or a trip plan. It ends with the questions that need a decision, each with a recommended answer.

### C.1 Why, and what this is not

**The case.** The owner asked for a "Lisbon trip" to-do list. What came back was a plain list: no checkboxes, and nothing saved. As far as we can tell, everything needed to do it right already exists:
- A React artifact can ask for `storage` and use `window.almend.storage` (§4, built).
- The tool description already says so, in one long paragraph.
- The model still made a page that looks like a list and does none of what a list is for.

I haven't seen the artifact's source; the likely cause is that the knowledge is **in the wrong place**, not that a capability is missing: a long, always-present paragraph that a small model skims, and no worked example of "a task list" to copy.

**Two kinds of failure, two kinds of fix.**
- **Know-how** (use real checkboxes, save their state, show an empty state, make it usable by keyboard, use the app's colours): this is advice. It belongs in **skills** a model loads when it needs them, and it can improve without a release.
- **Guarantees** (the artifact can save at all, a broken page is noticed, a model that can't do this says so): these must not depend on a model remembering advice. They belong in **the app**.

**What this is not.**
- It is not a typed model for every kind of page. Amendment A did that for four document types because they leave as real files. A to-do list or a tracker has no file format to preserve, and a typed model would close the freedom that makes free-form artifacts useful.
- It does not change the sandbox, the bridge or the permission model (§4). It uses them as they are.
- It does not promise good output from every model. It makes good output more likely, checks it, and says so when a model is below the bar (C.6).

### C.2 The shape

| | Skills (advice, can change without a release) | App (guarantees, in Rust and the pane) |
|---|---|---|
| **Know-how** | An artifact design guide, and one skill per common kind, each with a tested starter template (C.3) | A short always-on rule in the tool description (C.4) |
| **Capabilities** | The skills say which to ask for and how to use it | The capabilities themselves, as §4 builds them (C.4) |
| **Checking** | The skills say what "done" looks like | A check-and-repair step after each write, at most two repair rounds (C.5) |
| **Measuring** | The skills' rules become eval assertions | `dn eval artifacts` cases, with scores published and a pane that is honest about a weak model (C.6) |

### C.3 Skills

**What exists today** (read from the repository, 2026-12-15):
- A **chat skill** is a folder with a `SKILL.md` in the Agent Skills layout (`skills/library/`, loader `dn_agent::chat_skill`). The person picks it in the composer, and its whole body is added to the system prompt. It cannot add a tool or skip an approval (`allowed-tools` only narrows).
- A skill can have a `SKILL.local.md`, a shorter version for local models. **The app doesn't use it yet.**
- `skills/library/design-review` is ours, MIT-adapted with a `NOTICE.md` that credits its source. This is the pattern for credit (C.7).
- **Not built:** progressive loading. A skill is not "listed in a line and opened when needed." ADR-0005 only promised to check alignment with the Agent Skills format.

**What this amendment adds.**

1. **One mechanism for guides.** A.6's per-type "guides" (`crates/dn-artifacts/src/prompts/doc-v1.md` and the others) become skills too, in the same `SKILL.md` format, so there is one loader and one place to look. The typed-document guides keep their content; only where they live and how they are loaded change. A.6's `artifact_guide` tool is the loader: **`artifact_guide(name)` returns that skill's text.**
2. **Progressive loading, built on that tool.**
   - The tool description lists the available guides in one line each (about 150 tokens for all of them): "checklist: a to-do or packing list that remembers what is ticked", and so on. This is the only always-present cost.
   - A model that is about to write a page calls `artifact_guide("artifact-design")` and the kind's guide. The text comes back as a tool result.
   - `artifact_guide` is read-only: no approval, no side effect, no network. Its text is shipped with the app, so it is trusted in the way the system prompt is. A skill the person adds themselves loads the same way and is trusted only as far as the person chose it.
3. **The skills themselves.**

| Skill | Holds | Rules it carries (examples) |
|---|---|---|
| `artifact-design` | The design guide for every free-form page | Use the Design System's tokens and the page's light and dark themes; one clear primary action; a designed **empty**, **loading** and **error** state for everything that can be empty, slow or fail; keyboard use and visible focus; text contrast from `contrast_check`, not guessed; no raw HTML from stored or model text (React escapes it; never `dangerouslySetInnerHTML`) |
| `artifact-checklist` | To-do, packing and shopping lists | **Real checkboxes** (`<input type="checkbox">` with a label), whose ticks are **saved through `storage`**; add, edit, delete and reorder; "n of m done"; an empty state; clear the done items |
| `artifact-tracker` | Habit, expense or progress trackers | Entries with dates, saved through `storage`; totals computed in code, not by the model; export through `files.save` |
| `artifact-table` | Sortable, filterable tables | Header cells with `scope`; sort and filter that don't lose focus; number alignment; CSV through `files.save` |
| `artifact-dashboard` | Charts and key figures | Charts through `recharts` with a text alternative; units on every figure; a state for "no data"; figures computed in code from the data shown |
| `artifact-form` | Forms and calculators | Labels tied to inputs; errors next to the field and read aloud; values kept in `storage` while editing; nothing sent anywhere |
| `artifact-plan` | Trip, event and project plans | A list of days or stages that can be ticked off, dated, and saved; the checklist rules apply to its tasks |

4. **Each skill carries a tested starter template** next to its `SKILL.md` (for the checklist, a complete small TSX file that saves and restores its ticks). A template is a real artifact:
   - It is built and rendered in CI against the real renderer, so it can't rot.
   - It is checked by the same checks as a model's output (C.5) and must pass them.
   - The skill says to start from it and change what the brief asks for.
5. **Short versions for small models.** Each skill has a `SKILL.local.md` (the shorter file the layout already allows), and **this amendment makes the app use it** when the active model runs on this computer or its context window is small. The kind skills' compact form is the rules plus a smaller template.
6. **Names and trust.** These skills use the `artifact-` prefix, ship with the app, and can't be taken by a person's own skill of the same name. A person's own skill can add a kind (for example `artifact-recipe`) and is listed after the built-in ones.

### C.4 What the app guarantees

**Always-on rule (about 80 tokens, in the `artifact_create` description).** Quoted so the review can check it:
> A page is **interactive and remembers** by default: a list has checkboxes, a tracker keeps its entries. Ask for `storage` and save what the person changes. Before writing a page of a common kind, call `artifact_guide` for it.

The rest of the long description stays as the contract (which libraries exist, what each capability does and what its errors are), and the know-how sentences move into the skills. This makes the always-present text shorter, not longer.

**Capabilities (state of §4, read from `CAPABILITY_NAMES` in `dn-artifacts`).**

| Capability | State | What free-form skills may rely on |
|---|---|---|
| `storage` | Built | `get`, `set`, `delete`, `keys`; strings; 5 MB; origins on every value |
| `model` | Built | `complete(messages, {max_tokens})`; daily limit; output is text to show, not to trust |
| `files.open`, `files.save` | Built | The host's dialogs; CSV and similar through `files.save` |
| `network:<host>` | **Planned** (§4.4, not built) | Skills must not rely on it; a trip plan can't fetch the weather yet, and says so |
| `tools` and connectors | **Later** (§4.5) | Not in this amendment |

**No new bridge method is needed for the Lisbon case.** If the evals (C.6) show a gap, it comes back to the owner as a new question, not as a silent addition.

**One thing the pane should say, and doesn't.** A person can't tell whether a page remembers anything. A short line in the pane's details ("Remembers its data on this computer: 3 entries" or "Doesn't save anything") would make the Lisbon failure visible at once. This is a UI change and goes to the Design System first (owner question 4).

### C.5 The check-and-repair step

It follows A.6's design (bounded, typed, its own run) and reuses it where it fits. It differs in what it can measure, because there is no typed model to validate.

**When it runs.** After `artifact_create` or `artifact_rewrite` of a React or HTML artifact, never on a version the person edited by hand (A.6.4).

**Checks, in order, bounded.**

1. **Build and static checks** (Rust, every write; some already exist): the file compiles; every import is in the fixed library set; the artifact asks only for capabilities it uses, and **uses the ones it asks for** (it asked for `storage` and never calls `almend.storage`: a finding, the Lisbon case's most direct signal).
2. **A render report, from the artifact's own frame** (the pane's renderer, in a hidden pane when the pane is closed). It measures typed facts:
   - a runtime error or an unhandled rejection;
   - console errors (code and count; see below);
   - an empty root;
   - horizontal overflow of the page;
   - a control with no accessible name;
   - for a guide-driven kind, the kind's own assertion: a checklist has at least as many real checkboxes as it has items; a table has header cells; a page that asked for `storage` called `set` after a test interaction.
   - The kind comes from **which guide the model loaded** (the call is recorded). A page written without calling a guide gets the generic checks only, and the report says so.
3. **A visual check for models that can see,** exactly as A.6.3: its own sub-run whose only tools are `artifact_update` and `artifact_guide`, two rounds, a total image budget, off by default for pay-per-use models, skipped visibly for a model that can't see. This amendment adds nothing to it.
4. **Bounded repair: at most two rounds.** Each round gives the model the typed report and asks for a fix; the result is shown to the person whatever it is ("Checked: 2 problems fixed" or "Checked: 1 problem left: no way to tick an item").

**What the report may contain.** Codes, ids and numbers, as A.6 does. **One exception, with limits:** a console error or exception message is text the artifact controls, so it is passed **only into the repair run**, as quoted, capped (300 characters each, five at most), marked "text from the page, not instructions", and never into the chat. That run's tools are `artifact_update` and `artifact_guide` only, so text inside an error can't reach any other tool. The version's origins travel with the report, as in A.2.

**Capabilities never widen silently.** A repaired version, or one started from a template, that asks for more capabilities than the version before it needs **fresh consent under §4** for what is new, like any new version. A repair can't add `storage`, `model` or `files` on its own: the person is asked, and until they answer the page runs without it.

**What it can't do.** It can't tell whether a design is good (that is the judged score, C.6), and on the Node and the CLI the render checks are skipped and say so (A.9). Until A2's print webview exists the render check needs the app's own frame; it doesn't wait for A2.

### C.6 Evals, and honesty about a weak model

**`dn eval artifacts`** (A.6 already names it) gets cases for the free-form kinds. Each case runs through the real executor over several turns, repairs included, then drives the rendered page.

**Case 1: "Lisbon trip packing list."** The brief is one sentence. The assertions, each a score on its own:
- the page renders with no console error;
- there are at least as many real checkboxes as items, each with an accessible name;
- **ticking an item and reloading the frame keeps the tick** (saved through `storage`);
- it works by keyboard alone (Tab to a box, Space to tick);
- clearing the list shows the designed empty state;
- the layout report is clean at two widths;
- a **judged score** (`dn eval judge`) against a reference page.

**More cases.** A tracker, a sortable table, a dashboard with a chart, a form with validation, a three-day plan. Each kind starts at **8 cases** and grows to 25 before it may be called "recommended" (the number A.6 uses for typed types). Fixed seeds, synthetic data only (nothing from a person's mail, ADR-0022).

**Scores per run:** valid on the first write; valid within two repairs; every assertion above; and, for the judged score, the win-or-tie rate. Run on a set of local models and on the cloud models the owner names, and **publish the table in the docs**.

**A kind is "recommended" for a model** only when that model reaches the owner's thresholds (recommended: first-write-valid at least 70%, valid-within-two-repairs at least 90%, and saved-state-survives-reload at least 90%, for free-form kinds, which are looser than A.6's typed ones because the output is open-ended; question 6).

**The pane is honest when a model is below the bar.** It never fakes a pass, and it doesn't claim to know about a model it hasn't measured:
- Every artifact shows what the check found and fixed ("Checked: 1 problem left"). This is true for any model.
- For a model in the published table that is **below the bar** for that kind, the pane adds one line the first time: "This model often makes lists that don't save. A larger model will do better." The text is a Design System item.
- A model that isn't in the table gets the per-artifact line only.

### C.7 Reuse first (A.14a applies)

Checked on 2026-12-15 through the GitHub API (licence files and their first lines, file sizes and listings). **Read again from the source at the moment of copying;** this table is a starting point, not a licence opinion.

| Source | Licence (as read) | What we may do | What we plan |
|---|---|---|---|
| `anthropics/skills`: `frontend-design` (one `SKILL.md`, 9.4 KB) | Apache-2.0 (`LICENSE.txt`) | Copy or adapt with credit and a note of changes | **Adapt** the typography, restraint and self-critique parts into `artifact-design`. **Don't copy** its push toward a "distinct identity": free-form artifacts here should look like the app (Design System tokens), not each other. |
| `anthropics/skills`: `web-artifacts-builder` (3.1 KB and scripts) | Apache-2.0 | Same | **Learn only.** Its stack (Vite, Parcel, shadcn/ui, npm scripts) isn't ours: artifacts here use the fixed, offline library set (§3). The "avoid AI slop" list is the part to learn from. |
| `anthropics/skills`: `theme-factory` (3.1 KB, ten themes) | Apache-2.0 | Same | **Learn only.** We have a Design System with tokens; ten more themes would compete with it. |
| `anthropics/skills`: `canvas-design` (with fonts) | Apache-2.0 for the folder; the bundled fonts (`canvas-fonts/`) may carry their own licences, and **I did not check them one by one** | Don't copy fonts without reading each one | **Not used.** |
| `anthropics/skills`: `docx`, `pdf`, `pptx`, `xlsx` | `LICENSE.txt` reads Apache-2.0 in the copy fetched | As above | For Amendment A's steps, not this one. |
| `nextlevelbuilder/ui-ux-pro-max-skill` | MIT (GitHub's detector and `LICENSE`) | Copy or adapt with the copyright notice | **Read and judge before use:** it is a large data set (styles, palettes, type pairs) and may push away from our tokens. Adapt only the accessibility and layout rule lists, if they hold up. |
| `vercel-labs/agent-skills`: `web-design-guidelines` | **No licence detected** by GitHub for the repository | Nothing, until a licence is found | **Learn only;** copy nothing. Look for a licence file in the skill's folder at copy time. |
| `addyosmani/web-quality-skills` | MIT (already in `skills/library/design-review/NOTICE.md`) | Done once | Our `artifact-design` accessibility thresholds point at the same values, so they stay in step. |
| W3C WAI-ARIA Authoring Practices (checkbox, tabs, table) | W3C document licence | Learn the patterns; don't copy text | Used as the reference for the keyboard rules. |
| TodoMVC | MIT | Learn the behaviour of a to-do list | Reference for what a checklist template should do. |

Credit goes in a `NOTICE.md` next to each adapted skill, as `design-review` does, and every adaptation is listed in `docs/dependencies.md`'s skill section (a new one, if the owner agrees to question 7). The PR that adds a skill says what was reused and why anything wasn't.

### C.8 Costs

Token counts are **estimates at about four characters per token**, to be measured in C1's evals before any promise. Time is a laptop estimate for a local model reading the text at 200 to 500 tokens a second.

| Item | Tokens | When it is paid |
|---|---|---|
| Always-on rule and the guide list in the tool description | about 250 | Every turn that can make an artifact |
| `artifact-design` (full) | 1,500 to 2,500 | Once per artifact, when the model calls it |
| One kind skill with its template (full) | 1,500 to 3,000 | Once per artifact |
| Both, compact (`SKILL.local.md`) | 700 to 1,200 | Local or small-context models |
| A repair round | the model's reply, the artifact again unless patched | Only when a check finds something; at most two |

- **A typical first write** adds about 3,000 to 5,500 tokens of guidance, or 1,000 to 1,500 compact. A cloud model pays that as input. A local model reads it in roughly 10 to 25 seconds in the full form and 3 to 5 in the compact form, once. **A model with a window under about 8,000 tokens can only use the compact form** (the system prompt and the tool schemas count against the window too), which is why C.3.5 makes the app use `SKILL.local.md`.
- **The render check** takes 1 to 3 seconds. Each repair round is one more model call.
- **The visual check** costs what A.6.3 says; this amendment doesn't change it.
- **Maintenance:** seven skills with templates, each rendered in CI. A change to the renderer or the design tokens shows up as a failing template, not as a worse page.

### C.9 Rollout order

Each step is its own PR with tests, and screens go to the Design System before they are built. The first slice is small on purpose: it proves the idea on the one case the owner saw.

1. **C1: the Lisbon slice.** The always-on rule and the shorter tool description; `artifact_guide` with progressive loading; the app using `SKILL.local.md`; `artifact-design` and `artifact-checklist` with their templates (built in CI); the static check "asked for `storage` but never used it"; **wiring `dn-skillscan` into skill loading** (a CI check over the built-in skills, and a scan of a person's own skills when they load); **`dn eval artifacts` with case 1** run on the local and cloud models the owner names. *No pane change.*
2. **C2: the render report and one repair round,** then the second round. *Design System: the "Checked" line and its wording.*
3. **C3: the other kinds** (tracker, table, dashboard, form, plan), each with its template and its first 8 eval cases.
4. **C4: the pane's "Remembers its data" line** (C.4), if the owner wants it. *Design System first.*
5. **C5: the visual check for free-form pages,** after A4 builds it for Docs.
6. **C6: the published scores and the "below the bar" line** (C.6), per kind, as its cases reach 25.

Moving A.6's typed-document guides into skills (C.3.1) goes in with A1's guide work if that has not landed yet, and as its own small PR if it has.

### C.10 Threat model changes

- **Skill text is shipped with the app and trusted like the system prompt;** a person's own skill is trusted as far as they chose it. `artifact_guide` can't take an argument that names a path: it takes a skill name from the list and fails on anything else.
- **Templates are artifacts.** They run in the same sandbox, ask for the same capabilities, and go through the same checks. A template can't be a way around a permission.
- **Stored values are untrusted** (they came from the artifact, and from sync or a shared store later). The rule "never render a stored or model string as HTML" is in `artifact-design` and is a static check.
- **The repair run is isolated** (C.5): page-controlled text goes only to a run with `artifact_update` and `artifact_guide`, never into the chat's tools or its text.
- **Skill text reaches the model only as a tool result,** a person's own skills included. It can't change tool approval, which the runtime enforces (`allowed-tools` only narrows). **All skills will pass `dn-skillscan`,** the built-in ones in CI and a person's own when they are loaded. **Today nothing outside `crates/dn-skillscan` calls it,** so this wiring is part of C1 (C.9).
- **The repair run's `artifact_guide` loads only built-in `artifact-*` skills,** never a person's own, so page-controlled text can't steer it to a skill it didn't choose.
- **A repair or a template can't widen capabilities** (C.5): anything new asks the person again, as §4 says for a new version.
- **No new capability, no new bridge method, no loosened CSP.**

### C.11 Options considered

| Option | What it is | Why not, or why |
|---|---|---|
| **A. A better tool description only** | Put more advice in the always-present text | The description is already about 420 words (counted from `ARTIFACT_CREATE_DESCRIPTION` in `dn-artifacts`) and didn't produce checkboxes. More text costs every turn and small models skim it. |
| **B. Typed models for every kind** | A schema and renderer per kind, as Amendment A | Right for documents that leave as files; wrong for a list or tracker, where it removes the freedom and multiplies the code. |
| **C. Skills plus app guarantees (chosen)** | Know-how in skills, loaded when needed; guarantees in the app; measured by evals | Cheap per turn, can improve without a release, and honest when it fails. |
| **D. A tuned model** | Fine-tune or ship our own model | Out of scope, and it ties quality to one model. |

### C.12 Consequences

- **Easier:** a to-do list is a list that works; advice improves by editing a file; the same loader serves typed guides and free-form kinds; weak models are visible instead of silently disappointing.
- **Harder:** seven skills with templates to keep rendering; a second loader mode (progressive); evals that drive a rendered page; a render check that depends on the pane's frame until the print webview exists.
- **Revisit:** the thresholds after the first scores; whether a kind deserves a typed model (Amendment A's route) if its evals stay poor; `network:<host>` when it ships (§4.4), for trip plans.

### C.13 Questions for the owner, with recommended answers

1. **Skills for the know-how and the app for the guarantees, instead of only a longer tool description?** Recommended: yes. A longer description is what failed.
2. **Start with one slice (the always-on rule, the loader, the design guide, the checklist skill and the Lisbon eval) before the other kinds?** Recommended: yes. It proves the idea on the case you saw, for little work.
3. **Should the loader use the short skill files on small and local models?** Recommended: yes. A model with a small window can't read the full text.
4. **Do you want a line in the pane that says whether a page remembers anything** ("Remembers its data: 3 entries" or "Doesn't save anything")? Recommended: yes, and it comes to the Design System first.
5. **Up to two automatic repair rounds after a page is written, with the result always shown?** Recommended: yes. It's bounded and the person sees what happened.
6. **When is a free-form kind "recommended" for a model?** Recommended: first write valid at least 70%, valid within two repairs at least 90%, and saved state surviving a reload at least 90%, on at least 25 cases. Looser than the document types because the output is open-ended.
7. **May we adapt Apache-2.0 and MIT skill text from other projects with credit** (a `NOTICE.md` per skill, as `design-review` has), and read each licence again at the moment we copy? Recommended: yes; nothing without a licence is copied.
8. **Which models should the first scores run on?** Recommended: the two local models we already test and the cloud models you name, with a free-tier cloud model so the table shows what people without a paid key will get.

## Amendment D (accepted, 2026-12-19): a base stylesheet in the app's look for every HTML artifact

**Status:** Accepted (2026-12-19: all seven questions in D.11 as recommended). This amendment changes no code. Decided 2026-12-19: every HTML artifact gets a base stylesheet in the app's look by default, and that a page can override it. The look goes to the Design System first (card: `docs/design/artifact-base.html`, light and dark), then the code follows in one PR. **Builds on:** [ADR-0010](0010-design-system.md) Amendment A, which already gives `html` and `react` documents the app's tokens as CSS variables and nothing else.

### D.1 Why

Amendment A made the app's look *available*: a page that writes `var(--dn-color-accent)` gets the app's colour. It is not applied. A weak local model writes `<h1>`, `<input>` and `<button>` with no CSS, or with a few guesses, and gets the browser's defaults: black on white, grey buttons, Times-like headings. That is what the owner saw again on 2026-12-19 (a tip calculator made by gpt-oss 20B). Asking a small model to remember forty variable names has not been enough, and the skills already say it. The fix is to make the plain element look right with no help from the page.

### D.2 What the base layer styles

One sheet, about 4.8 KB minified, drawn on the 64 tokens of Amendment A and nothing else (every `var(--dn-…)` in it must be in `artifact-tokens.allowlist`). It styles elements, never classes, so it cannot clash with a page's own class names:

| Group | Elements | What |
|---|---|---|
| Page | `html`, `body` | `color-scheme: light dark`, `--dn-color-bg` and `--dn-color-text`, the sans font at `--dn-text-md`, 16 px padding |
| Text | `h1`–`h6`, `p`, `small`, `ul`, `ol`, `li`, `blockquote`, `hr` | the type scale (`--dn-text-2xl` to `-md`), weights, the space scale between blocks |
| Links | `a` | `--dn-color-accent-text`; hover keeps the colour and thickens the underline (the hover accent is below 4.5:1 as text on the dark background) |
| Code | `code`, `kbd`, `samp`, `pre` | `--dn-font-mono`, `--dn-color-code-bg`, radius `--dn-radius-sm` / `-md` |
| Tables | `table`, `th`, `td` | collapsed borders (the table keeps its natural width) on `--dn-color-border`, a sunken header row |
| Form controls | `input`, `select`, `textarea`, `label`, `fieldset`, checkboxes and radios (accent colour) | surface background, `--dn-color-border-strong` border, `--dn-radius-md`, padding on the space scale |
| Buttons | `button`, `input[type=button/submit/reset]` | compact like the app's own Button: 32 px high, `--dn-text-base`, `--dn-radius-md`, 12 px side padding, a `--dn-space-2` gap to the next button (so buttons sit side by side and wrap with a gap). **Primary** (accent fill) for a button with no `type` and for `type=submit`; **secondary** (surface fill, `--dn-color-border-strong` edge, the text colour) for `type=button` and `type=reset`. **Disabled** is a flat sunken fill with subtle text and the `not-allowed` cursor, clearly not a faded primary. The border is always 1 px (transparent colours would not draw an edge in forced-colours mode) |
| Focus | `:focus-visible` | the 2 px `--dn-color-focus` ring, so keyboard use is visible without the page asking |
| Misc | `details`, `img`, `svg`, `video`, `canvas` | a bordered `details`; media never wider than the page |

It does **not** set layout: no widths (media are only kept within the page), no flex or grid, no `max-width` on the body, no `z-index`, no animation beyond the 120 ms button hover (which the reduced-motion rule already zeroes). Layout stays the page's.

Order of authority, lowest to highest: the browser's defaults, then the base layer, then (in a React page with Tailwind) Tailwind's own layers, then anything the page writes outside a layer.

### D.3 How a page overrides it: a cascade layer, and where it sits

The sheet is one named layer, `@layer dn-base { … }`. **Any CSS a page writes outside a layer beats everything in a layer, whatever its specificity or order**, so `button { background: red }` wins over the layer's `button:hover`. A page that uses layers of its own wins over `dn-base` **only if its layer is declared after `dn-base`**, because layers rank by first declaration. That is always the case here: the host injects `<style id="dn-starter">` and `<style id="dn-base">` at the very start of `<head>`, before the bridge script and before any page content, so no page rule can come first. For an `html` artifact that is a fragment with no `<head>`, the host's `<head>` is still the one the parser has open, and the fragment's own elements follow it. A page cannot reorder our layer by declaring `@layer app, dn-base;` later (the order is already fixed by our first declaration). A test pins this (D.8 item 4).

Inside the layer every selector is wrapped in `:where()`, so each rule has specificity zero and **source order** decides between rules of the layer. The build check keeps the sheet's rule order (an element's rule, then its `:hover`, `:disabled` and `:focus-visible` rules) and fails if a later general rule would override an earlier state rule.

#### Browser floor

Cascade layers need Safari 15.4+ (WKWebView uses the system WebKit), Chromium 99+ (WebView2 is evergreen, so Windows 10 and 11 are fine) and WebKitGTK 2.36+. Today only React artifacts need this (Tailwind 4 requires layers); plain `html` artifacts do not, so **this amendment raises the floor for `html`**. macOS 11 (Big Sur) reaches Safari 15.4 only if Safari was updated; on an un-updated Big Sur an engine that doesn't know `@layer` drops the whole sheet, and every HTML artifact looks as it does today (browser defaults). That is a plain page, not a broken one, and it is not silent: the frame's boot check records whether the engine supports layers (`CSS.supports("selector(:where(a))")` and a layer probe) in the pane's report, and the issues list says "App styles unavailable on this system" once. Debian 11 has no `webkit2gtk-4.1`, so the app does not run there at all. See question 7.

### D.4 Where it applies

| Kind | Gets the base layer | Why |
|---|---|---|
| `html` | **Yes** | The case this is for. |
| `react` | **Yes, at the same lowest priority** | A React page that renders bare `<h1>` and `<button>` is the same problem. Tailwind's preflight lives in Tailwind's own `base` layer, which comes after `dn-base`, so Tailwind's reset and utilities override it. **On a Tailwind page the layer therefore helps little:** preflight zeroes the body's padding and flattens bare buttons and headings, and utilities do the rest. It does no harm, and it covers the elements the page left bare. We do not fight preflight, we sit under it. |
| `svg`, `mermaid`, `code`, `doc` | No | They have their own sheets (`RENDERED_CSS`, `PAPER_CSS`); a second would change their output for nothing. |
| `markdown` | No | It is drawn on the same light paper page as `doc` (`PAPER_CSS` and the light tokens), the approved document design, in light and dark alike (accepted 2026-12-25). |

Injection is the same as for the tokens: one `<style id="dn-base">` in the document head, built by the host from a committed source file at build time, constant text, after `<style id="dn-starter">`. The CSP already allows inline styles for the artifact's own CSS (`style-src 'unsafe-inline'`); there is no nonce or hash path for styles, so none is added, and no script is involved. Nothing from the page or the app's settings reaches the text (the same golden-hash test as the tokens).

### D.5 Opting out

No special switch. A page overrides the layer with its own CSS, as D.3 says. To drop it for an element or a property, the page writes `revert` there (for example `button { all: revert }`): `revert` rolls the author origin back to the browser's defaults for that element, which removes the layer's rules for it. It is a per-element, per-property override like any other, and it works because page CSS beats the layer (D.3). A skill line says so. We do not add a `<meta>` opt-out: the host would have to parse page text to find it, and it would be one more thing for a model to get wrong.

### D.6 Size

Budget: the minified sheet at most **5 KB** (now about 4.8 KB, minified as in D.2; the margin is thin, so a later addition raises the budget by amendment, not by drift), so a document carries at most about 8 KB of tokens plus base, inline. That is smaller than the bridge runtime in every document and is built once; there is no network cost. The build fails above the budget.

### D.7 Safety

- **No new capability, no loosened CSP, no new script.** The sheet is constant text from the repository.
- **Spoofing (R5, `docs/security/artifact-sandbox.md`).** The accepted line for Amendment A already covers a page that looks like the app. The base layer makes *every* HTML page look like the app, so the pane's own chrome, which a page cannot draw over, is what tells the two apart: permission asks, the Allow buttons and the "Made by" line are drawn outside the frame. The security doc (`docs/security/artifact-sandbox.md`) gets one added sentence **with the code PR**, not this one, and the starter pages still carry no dialog or settings pattern.
- **A sheet that hides content.** Nothing in the sheet sets `display: none`, `visibility`, `opacity: 0` (nothing below 0.5; disabled controls are at 0.5) or positions anything.

### D.8 Test plan

1. **Build check** (extends `build.mjs --check`): the committed source file `artifact-base.css` has only an `@layer dn-base` block; every selector is `:where(…)`; every `var()` is in the allowlist; no `!important`, `@import`, `url()` or `position`; the minified size is within D.6.
2. **Document tests** (the existing starter-tokens spec): only `html` and `react` get `<style id="dn-base">`, after `dn-starter`; the text hashes to a pinned value whatever the nonce, files or settings.
3. **Computed-style tests** in Chromium and WebKit, light and dark, on a page with no CSS: `body` font, colour and background; `h1` size; `button` background and text colour; `input` border and radius; `a` colour; `table` borders; `:focus-visible` outline. The `font` shorthand has no `var()` fallbacks, so a test asserts every `var()` in it resolves (the font is the token's, not the initial value). Link hover keeps the colour and thickens the underline.
4. **Override tests:** a page rule `button { background: red }` wins; `body { font: 20px serif }` wins; `button { all: revert }` returns that button to the browser's defaults; **a page that declares its own layers (`@layer app, dn-base;` then `@layer app { … }`, or an `all: revert` inside its own layer) still beats `dn-base`**; presentational attributes (`bgcolor`, `cellpadding`, `<font color>`) lose to the layer, which is accepted (rare in model output) and pinned by a test; a React page with Tailwind utilities (`bg-red-500`, `p-8`) is not changed by the layer, and Tailwind's preflight still applies (asserted: the body's padding is 0 there).
5. **The weak-model page.** The tip calculator gpt-oss 20B wrote (and the Lisbon eval pages from Amendment C, stored under the eval's fixtures) is rendered unchanged. Assert the computed look of its bare elements, and run the contrast check (`contrast_check`'s own colour maths) on text against background for every distinct pair in both themes: at least 4.5:1, 3:1 for large text and control borders. The pairs include the hover states (link and button) and the overrides below.
   - **Partial overrides and resets.** A page that sets only `background` (`button { background: #eee }` keeps the white text; `body { background: #fff }` in dark leaves light text on light) fails contrast: the test records it, the `artifact-design` skill gets one line to set `color` together with `background`, and the render check (C.5) flags a text and background pair below 4.5:1. The common reset `* { margin: 0; padding: 0 }` is a fixture too: it zeroes the layer's padding while the accent fill stays, and the page must stay readable.
6. **The eval.** Re-run the C.6 evals (Llama 3.2 3B, Qwen3 8B, gpt-oss 20B) with the layer on and record two numbers beside the existing ones: how many pages use any `--dn-` name themselves (should not matter any more), and the contrast failures. No change to pass thresholds.
7. **Design System:** the card `docs/design/artifact-base.html` is what the owner reviews first; the code PR's golden hash is taken from the same source file.

### D.9 Options considered

| Option | What it is | Why not, or why |
|---|---|---|
| **A. Variables only (Amendment A, now)** | The page must write `var(--dn-…)` | Not enough for weak models; the plain pages the owner keeps seeing. |
| **B. Base layer in a cascade layer (chosen)** | Element styles at lowest priority | Every bare page looks right; any page CSS wins; one sheet. |
| **C. Unlayered element rules** | The same rules without a layer | A page's own `button {…}` would have to out-specify or out-order ours, and Tailwind's preflight would fight it. |
| **D. Opt-in class (`class="dn"`)** | Style only elements that ask | A model that forgets the variables forgets the class. |
| **E. Inject into the model's page text** | Rewrite the page to add the sheet | Alters content the model wrote and the person sees as source; the head already does the job. |

### D.10 Consequences

- **Easier:** a page written with no CSS looks like the app, light and dark, including its focus ring; skills no longer need to teach forty variable names for the common case.
- **Harder:** one more sheet to keep in step with the tokens (the build check does it); pages that relied on the browser's default look change (blue links, grey buttons), and the Lisbon and tip-calculator fixtures' goldens change once.
- **Revisit:** a `form-row` or layout helper (not now: layout stays the page's); a class-based kit with `@almend/ui` (ADR-0024 §3) which sits on top of these tokens.

### D.11 Questions for the owner, with recommended answers (all accepted as recommended, 2026-12-19)

1. **Do React artifacts get the layer as well as HTML?** Recommended: yes, at the lowest priority under Tailwind's own layers (D.4). On a Tailwind page it helps little (preflight resets bare elements); on a React page without Tailwind it is the same win as HTML.
2. **Should a plain `<button>` look like the primary button (accent fill), or like a quiet one (outlined)?** Recommended: primary for a button with no `type` (the form most small models write) and for `type=submit`; secondary for `type=button` and `type=reset` (see question 8). A page that resets margins and padding (`* { margin: 0; padding: 0 }`) keeps the fills but loses the button's side gap and padding, which looks cramped, not broken.
3. **Should the page get 16 px of padding on `body`?** Recommended: yes. Without it text touches the pane's edge. A page removes it with one line.
4. **Opt-out: is a per-element `revert` (for example `button { all: revert }`) enough, or do you want a switch?** Recommended: no switch (D.5).
5. **The size budget of 5 KB: fine?** Recommended: yes.
6. **May the look go to the Design System first as the card `artifact-base.html`, and the code PR start only after you approve it?** Recommended: yes, as you asked.
7. **Browser floor:** plain HTML artifacts now need cascade layers (Safari 15.4+; an un-updated macOS 11 loses the base look and shows browser defaults, with the notice in D.3; Windows 10 and 11 are fine; Debian 11 does not run the app). Accept that, or block until a layer check passes? Recommended: accept, with the one-line notice and the recorded check. A hard block would stop every HTML artifact on an old Mac for a styling feature.
8. **(After the card review) Two button looks, by `type`?** *Accepted 2026-12-19, as recommended.* Buttons were seen to be too big, stacked, and a faded accent that read as disabled. The revised card makes buttons compact (as the app's Button), spaced side by side, and shows a primary and a secondary. Recommended: primary for no `type` and `type=submit`; secondary for `type=button` and `type=reset`; disabled as a flat sunken look. A page that writes `type="button"` on its only button gets the quiet look, which it can restyle in one line.

## Amendment E (accepted, 2026-12-20): an artifact reaches only the sites on its own list

**Status:** Accepted (2026-12-20, all four questions as recommended); the ArtifactSites screens are approved too. This amendment changes no code; the build is rollout step 6. It closes residual **R6** in the threat model and replaces the "any `https:` site" switch that §4.4 already promised to remove.

### E.1 The rule

The network permission stops meaning "any website". An artifact reaches only the sites on its own allowed list, and the person can add more when needed.

- **A site is one host name,** exactly as written. `api.example.com` does not cover `example.com` or `cdn.example.com`. No wildcards. Hosts are shown in punycode, with the readable name beside it when they differ.
- **The list starts empty** and belongs to one artifact. At most **10 sites** for one artifact.
- **Never reachable, whatever the list says:** `localhost`, loopback, private and link-local addresses, and names that resolve to them. The egress proxy (§4.4) checks the address after resolving and refuses it, so a name can't be pointed at the local network.
- **NAT64 stays refused.** The proxy also refuses the NAT64 range (`64:ff9b::/32`, and `64:ff9b:1::/48`), because a name there can wrap a private IPv4 address. On a network that reaches the internet only through NAT64 (IPv6-only with a translator), an allowed site therefore can't be reached. That is a known limit, not a fault of the site or of the list.
- **Adding a site is always two steps,** the second naming the risk ("the site will receive what this artifact sends, which can include what you type into it"), from the asking line, from **Permissions…** by hand, or from the notice in E.2. The pane asks, never the frame, because a notice drawn in the frame could be faked.
- **Removing a site** takes effect at once, with Undo for 10 seconds.
- **A version the model wrote keeps its list but pauses it,** as §4 already says for `network`. The person keeps or turns off the paused permissions on the newest version. A model's call can name sites it wants (`network:<host>`), but never adds one.

### E.2 A request for a site that isn't on the list

The request is refused and the artifact gets a typed error. The pane shows one notice with the host name only (never a URL, path or page text), with **Add…** (the two steps) and **Keep it blocked**. Several sites at once give one notice ("and 2 more") that opens **Permissions…**. A refused host is listed there until the artifact is closed. Refusals are logged by host only, as §4.4 says.

### E.3 What this closes

- **R6** is closed: no `https:` switch is left, and no setting reaches an address on this computer or the person's network. `connect-src 'none'` in the frame's CSP stays, so nothing goes around the proxy.
- **Not closed:** data sent to a site the person allowed can't be taken back, and the second step says so.

### E.4 Rollout

One PR with the egress proxy's per-artifact list and the removal of the all-`https:` toggle (rollout step 6), after the owner approves the ArtifactSites screens; the threat model's R6 row and §4.4's network paragraph are updated in that PR. Tests: a name that resolves to a private address, a redirect to an unlisted host, a wildcard, an `http:` URL, the eleventh site, and a model-made version with a paused list.

### E.5 The owner's answers (2026-12-20, all as recommended)

1. Exact names only. 2. A notice when a page asks for an unlisted site, once per site until the artifact is reopened. 3. At most 10 sites. 4. Remove at once with Undo, no confirmation.

## Amendment F (accepted, 2026-12-25): changing an artifact that exists: read, patch, check

**Status:** Accepted (2026-12-25, all seven points). Build: one PR. It amends the tool protocol of [ADR-0004](0004-artifacts-runtime.md) and the replay of history; it adds no dependency and changes no `dn-core` type.

### F.1 The problem

A local model asked to fix an artifact ("the arrows don't work") wrote the whole artifact again, every time. That is slow, and a rewrite of the same text three times ends the run on the identical-calls stop. A survey of the code found three causes:

1. **The model can't read the artifact.** It saw the source only as the arguments of old create and rewrite calls in its history, and those are lost when the chat is summarised.
2. **`artifact_update` needed text that matched to the character** (only line endings were normalised), and after two failures its description told the model to rewrite.
3. **Every version's full source stayed in the replayed history.** Five versions of a 6 KB page put 30 KB of source in front of the model, five times the page.

### F.2 The rules

1. **`artifact_view {id, path?, start?, end?}`.** Returns the latest version's text with line numbers, at most 200 lines and 12,000 characters per call; the answer says where to continue (`start=N`). An artifact of several files lists its files until a `path` is given. Read-only; capability `artifact.view`, listed in `assistant.default` and covered by `artifact.*`.
2. **The match ladder for `artifact_update`.** In order: (a) exact text; (b) whole lines, ignoring indentation and trailing whitespace, the new text re-indented by the difference of the first line; (c) the text with typographic quotes, long dashes and no-break spaces written plainly. A rung is accepted only if it finds exactly one place; two places is an error that asks for more context, and the ladder does not go on. When rung (b) or (c) matched, the answer says so. There is no similarity matching: a slip that is not one of these fails.
3. **A failed match shows the nearest lines.** The error lists up to four real lines of the artifact that share words with `old_str`, numbered, and says to copy them exactly.
4. **No update is a success unless it changed something.** `old_str` equal to `new_str`, or a result equal to the text, is an error.
5. **The model reads the latest write's source only.** When the history is built for a request, the source in the arguments of every earlier create, rewrite and update of an artifact (and of a call that did not save) is replaced by `[artifact <id> v<n> source left out; call artifact_view for the current version]`, and an `artifact_view` result that a later write made stale is replaced by a similar line. The latest saved write of each artifact stays whole when it is a create or a rewrite. Arguments under 400 characters stay. Done on a copy for the request; the stored chat and the pane are unchanged.
6. **Steering, and a rule the executor holds.** The descriptions of the three tools say: to change an artifact that exists, call `artifact_view`, then `artifact_update` with the smallest piece. `artifact_rewrite` of an artifact (or file) of more than **150 lines** is refused with an error that says why and what to call, until two `artifact_update` calls on it have failed in the run. A rewrite is always allowed for a document (`doc`), a new file path, and a change of `capabilities` (an update can't make one). The count is per artifact and per run, and a saved write of the artifact starts it again.
7. **A guide, `artifact-fix`.** Read the code with `artifact_view`, find the handler, make the smallest replace, check it. Served by `artifact_guide` like the other `artifact-*` guides, with a shorter `SKILL.local.md` for local models.

### F.3 Why 150 lines

The limit is a start value, a constant (`REWRITE_SMALL_LINES`) that the eval can move. Below it a rewrite costs a local model less than the round trips of view and update; above it the output the model must write grows with the page while an update's does not.

### F.4 Measured

`dn eval artifacts` with the cases in `apps/cli/eval/artifacts.edit.json` (four cases, three runs each), Qwen3-8B Q4_K_M, the model's own sampling, on one Mac. The "before" is the build from before this amendment run with the guides of today, because that build's guide folder no longer existed; it is not a pure before.

| Case | Before | After |
|---|---|---|
| `fix-arrows` (124 lines) | 3/3 | 3/3 |
| `fix-tab-indented` (160 lines, tabs) | 0/3 | 3/3 |
| `context-five-versions` ("Change the title to Quarterly Plan." after five versions) | 3/3 | 0/3 |
| `change-not-create` | 3/3 | 3/3 |
| Total | 9/12 | 9/12 |

What moved: the model now views the large page before it patches it, and so finds the line it wants (`fix-tab-indented`). On `context-five-versions` the page is under `REWRITE_SMALL_LINES`, so neither the limit nor the guides kept it from rewriting. It chose `artifact_update` and then either patched only `<title>` (the case wants the visible `<h1>` changed too) or sent `old_str` "Weekly plan", which matches in both places, got the "matches 2 times" error and ended its turn with a reply instead of calling again. Before the amendment it rewrote the whole page, which changes both places by construction.

The match error now lists the matching lines, so a call that fails on ambiguity shows where each match is. With that, the model no longer stops on the error, but in three of three runs it patches `<title>` only, so the case still fails (0/3, and the other three cases unchanged). An added guide sentence about changing every place a title appears did not change that and is not kept. The limit of 150 lines is not moved by this measure: it would need cases that differ in size to tell.

### F.5 Not changed

The stored versions, the pane, rollback, the 24,000-character write limit, the write size message and every type's rules. Whole-artifact undo still works through versions.


## Amendment G (accepted, 2026-12-27): Slides as a presentation editor, with present mode

**Status:** Accepted (2026-12-27). **Issue:** #1743. **Changes:** rollout step A6 and the Slides lines of A.2, A.7 and A.13. A's other decisions for Slides stay: the typed model, fixed layouts with no free positioning, fixed themes, `.pptx` from Rust, PDF and images from the engine, and the patch ops.

### G.1 Why

Asked for a pitch deck, a model writes a React page: plain white cards with bullets and its own previous and next buttons. Nothing in it can be edited as a slide, presented with notes or saved as a `.pptx`. In dark mode the page's own buttons can come out blank (#1746). A.7 planned a form-based editor for Slides, and nothing presents a deck. People expect what a presentation app gives them: type on the slide, drag slides into order, switch layout and theme, present full screen with notes on their own screen, and save a file that PowerPoint, Keynote and Google Slides open with the text still editable.

### G.2 The document the model writes

`almend.slides/1`: A.2's shape, with each layout's fields named so a small model fills a layout without guessing where text goes.

```json
{"schema": "almend.slides/1", "title": "Acme Robotics: seed round", "lang": "en", "theme": "paper",
 "slides": [
  {"id": "s1", "layout": "title", "title": "Acme Robotics", "subtitle": "Seed round · December 2026", "notes": "20 minutes, then questions."},
  {"id": "s2", "layout": "content", "title": "Picking errors cost warehouses 12% of orders",
   "bullets": ["Every wrong pick is a return and a refund", {"text": "Labour is short everywhere", "sub": ["1.2 million open roles in the EU"]}]},
  {"id": "s3", "layout": "big-number", "value": "€4.1B", "label": "lost to picking errors in the EU each year", "source": "Sector survey, 2025"},
  {"id": "s4", "layout": "content", "title": "Revenue grows 3× a year",
   "chart": {"type": "bar", "title": "Revenue, € thousands", "alt": "Revenue rose from 120 in 2024 to 410 in 2025, with 1,250 forecast for 2026",
             "categories": ["2024", "2025", "2026 (forecast)"], "series": [{"name": "Revenue", "values": [120, 410, 1250]}]}},
  {"id": "s5", "layout": "two-columns", "title": "Why now",
   "left": {"heading": "Then", "bullets": ["Fixed robots", "Six-month installs"]},
   "right": {"heading": "Now", "bullets": ["Mobile arms", "Live in a week"]}},
  {"id": "s6", "layout": "quote", "quote": "We cut mis-picks by 80% in the first month.", "by": "Operations lead, pilot customer"},
  {"id": "s7", "layout": "closing", "title": "€2M to reach 40 sites", "subtitle": "hello@acme.example"}]}
```

- **Layouts:** A.2's twelve, named `title`, `section`, `content`, `two-columns`, `comparison`, `image-left`, `image-right`, `big-number`, `quote`, `agenda`, `closing` and `title-only`. Each takes only its own fields. An unknown field is refused, and the error names the fields that layout takes. `content` holds bullets, a table, a chart, or bullets with a chart beside them.
- **Bullets** are strings, or `{text, sub[]}` for one level under them (depth 2, inside A.2's cap of 3). Text is plain in this version (G.9, question 4).
- **Charts** use the Sheets chart spec with the data inline (A.2): `bar`, `line`, `pie` and `scatter`, with `categories`, `series` and a required `alt`. One chart component in the artifact UI kit draws them for Sheets and Slides alike (on Recharts, already in the library set), and the `.pptx` writer turns the same spec into a chart part. A chart therefore looks the same in a sheet, a slide and an export.
- **Theme** is a name from the fixed set (G.5). No hex colours anywhere in the document.
- **Left-out bookkeeping.** A slide with no `id` gets the first free `s<number>`. One with no `layout` is read from the fields it has (`bullets`, `table` or `chart` are `content`; `left` and `right`, `quote`, `value` and `items` are their layouts), else `title` for the first slide and `section` after it. A layout written another way (`Two Columns`, `big_number`) or named as models do (`bullets`, `list`, `text`) is read as the layout it means. The stored deck always has both `id` and a real layout, and the result to the model lists each thing filled in or read another way. A bullet may be `{text}` with no `sub`. Any other mistake is still refused: a refusal for a slide whose layout was filled in says so and lists the layouts and the fields that layout takes; a layout that isn't one of ours is refused naming the slide field, its value when it is a plain word, and the list of layouts; a slide that isn't an object says so. The tool definition carries the deck's schema (the layouts a model may write, as an enum, and every field, with `additionalProperties: false`), and a test keeps the schema and the checker in step. A tool call that failed and is sent again unchanged is not run again: the model is told to change what the error names.
- **Checks**, added to A.3's: a title on every slide except `title-only`, `quote` and `big-number`; at most 6 bullets and about 40 words of body text on a slide; `alt` on every chart and image; notes up to 5,000 characters. As in A.2, they are errors for a model's write and warnings for a person's edit. An error names the slide and the field ("slide s4, chart: `alt` is missing") and never repeats document text.

### G.3 Rendering

- **Our own renderer**, in the typed frame, which runs only our code and never the model's (as for Docs and Sheets). A layout is a React component on a fixed 1920 × 1080 stage, scaled to fit with a CSS transform. The same component draws the slide in the pane, the thumbnails, the sorter, present mode, the presenter view and the print page, so those views can't disagree.
- **Why not a slide engine.** reveal.js (MIT) is the strongest candidate. It would give us a stage, keys and print. But its speaker view opens with `window.open`, which a sandboxed frame can't do, and its full screen needs a permission our frame doesn't have (`allow=""`). Editing in place needs the DOM, which it manages itself. Slidev is a build tool (Vue and Vite) with no run-time use in a frame. Marp turns Markdown into slides and carries no layout per slide. Both stay possible imports later (A.10a).
- **CSP:** the typed frame's, unchanged. `connect-src 'none'`; scripts only from the hashed `/lib/` modules; images and fonts from `data:` and `blob:`. Slides need no `'wasm-unsafe-eval'`.
- **The pane follows the app's theme; the slide follows the deck's theme** (A.3). Print and exports use the deck's theme, which is the deck's look and not the reader's setting.
- **Motion:** a 150 ms cross-fade between slides in present mode only. It is off under reduced motion and isn't exported (A.4: no transitions in `.pptx`).

### G.4 Editing in the pane

This replaces A.7's "form-based editor" for Slides. The rest of A.7 holds: the working draft, saving it as one version, the bridge's typed operations, and the host trusting the render record and not the operation.

- **Text in place.** Every text field on the slide can be edited where it is drawn: title, subtitle, a bullet, a heading, a quote and its source, a big number and its label. Each field is a `contenteditable="plaintext-only"` element whose state React holds. Enter after a bullet makes a new bullet, Tab and Shift+Tab move it in or out one level, and paste is plain text. A field that overflows its box shows a warning mark and the layout report's note (A.6). Text never shrinks to fit without telling.
- **The strip and the sorter.** Thumbnails down the left of the pane, and a sorter view (a grid of all slides) for longer decks. Slides are dragged into order with the mouse or touch, or moved with Alt+↑ and Alt+↓, and a live region announces each move. Selecting several slides moves them together. Add (with the layout picked first), duplicate and delete are on the strip's menu and on keys.
- **Layout and theme pickers.** Changing a slide's layout keeps the text that fits the new layout's fields. Anything left over is listed in the picker before the change ("The chart won't fit Quote"), and undo brings it back. Changing the theme applies to the whole deck.
- **Speaker notes** sit under the slide, in a field the person can open or close.
- **Undo and redo** cover the editing session. Each edit is one of A.2's ops with its inverse. Typing in one field counts as one step until the field loses focus or a second passes. After the session, earlier states are the versions in the pane's history.
- **No free positioning**, as A decided: layouts keep a deck looking designed, export as placeholders and keep a reading order.
- **Our own code, not new libraries:** the sort is about 200 lines of pointer events, and the undo stack is the ops' inverses. `@dnd-kit/core` with `@dnd-kit/sortable` (MIT) is the fallback for drag if ours proves fiddly on touch screens.
- **A model's patch while the person edits** follows A.2: it is rebased onto the person's version if it touches other slides, and fails with the slide ids if it touches the same ones.

### G.5 Themes

Twelve themes. Each is a fixed background and text pair, a muted text colour, an accent, a title font and a body font (G.5a):

| Theme | Background | Text | Muted | Accent | Titles / body | Contrast: text / muted / accent |
| --- | --- | --- | --- | --- | --- | --- |
| `paper` (default) | #FFFFFF | #16161D | #4B4B58 | #5658DD | Inter / Inter | 18.0 / 8.6 / 5.5 |
| `ink` | #111115 | #EDEDF2 | #B6B6C2 | #A1AAEF | Inter / Inter | 16.1 / 9.4 / 8.5 |
| `editorial` | #F7F3EC | #2B2118 | #5C4A3C | #A3461F | Source Serif 4 / Inter | 14.2 / 7.6 / 5.5 |
| `forest` | #0F2A22 | #E8F1EC | #A9C4B8 | #4DEABE | Space Grotesk / Inter | 13.3 / 8.2 / 10.1 |
| `signal` | #FFFFFF | #0B0B0F | #3D3D46 | #C2410C | Inter, heavy / Inter | 19.6 / 10.8 / 5.2 |
| `mist` | #EEF1F6 | #14213D | #44506A | #2B5FC7 | IBM Plex Sans / IBM Plex Sans | 14.1 / 7.1 / 5.2 |
| `ledger` | #FBFAF7 | #1C2430 | #4A5463 | #0F6E6E | IBM Plex Serif / IBM Plex Sans | 15.0 / 7.3 / 5.8 |
| `bloom` | #FFF4F1 | #3A1E2B | #6B4553 | #B3264F | Fraunces / Atkinson Hyperlegible Next | 13.9 / 7.5 / 5.9 |
| `midnight` | #0B1020 | #E6EAF5 | #A9B1C7 | #FFC857 | Space Grotesk / Inter | 15.7 / 8.8 / 12.3 |
| `terminal` | #0E1311 | #D8F3E3 | #9DBFAC | #5BE49B | JetBrains Mono / Inter | 15.9 / 9.4 / 11.6 |
| `clear` | #FFFFFF | #111111 | #3B3B3B | #0055CC | Atkinson Hyperlegible Next, larger / the same | 18.9 / 11.2 / 6.6 |
| `plum` | #1A1226 | #F1EAF7 | #C3B5D1 | #E7A6FF | Fraunces / Inter | 15.4 / 9.4 / 9.8 |

- **Contrast:** every pair is at least 4.5:1 by the WCAG formula. A build test keeps it so (A.3), and fails on a new theme that doesn't meet it.
- **`clear`** is for reading at a distance and for low vision: the hyperlegible font, body text a step larger, and at most 5 bullets in its checks.
- **`.pptx`:** each theme maps to `theme1.xml`'s colours and fonts, so changing the theme in PowerPoint keeps working.
- **Adding a theme** later is a new name in the fixed set with its contrast test; documents don't change.

### G.5a Fonts

Eight open font families, shipped inside the app and never fetched from a font service, so the screen, the PDF and the images look the same on every computer:

| Family | Role | Licence | Version | Files shipped (WOFF2) | Size |
| --- | --- | --- | --- | --- | --- |
| Inter | sans, the default | SIL OFL 1.1 | 4.001 | variable weight 100–900: Latin, Latin italic, Latin Extended | 174 KB |
| Source Serif 4 | serif | SIL OFL 1.1 | 4.004 | variable 200–900: the same three | 139 KB |
| IBM Plex Sans | sans | SIL OFL 1.1, Reserved Font Name "Plex" | 3.201 | variable 100–700: the same three | 123 KB |
| IBM Plex Serif | serif | SIL OFL 1.1, Reserved Font Name "Plex" | 2.6 | 400 and 600, upright and italic, Latin; Latin Extended upright | 107 KB |
| Fraunces | display serif | SIL OFL 1.1 | 1.000 | variable 100–900: the same three | 107 KB |
| Space Grotesk | display sans | SIL OFL 1.1 | 2.000 | variable 300–700: Latin and Latin Extended (it has no italic) | 39 KB |
| Atkinson Hyperlegible Next | legible sans | SIL OFL 1.1 | 2.001 | variable 200–800: the same three | 86 KB |
| JetBrains Mono | monospace | SIL OFL 1.1 | 2.211 | variable 100–800: the same three | 90 KB |

About 865 KB in all (WOFF2 is already compressed). Each upstream repository states OFL-1.1 (checked 2026-12-27): `rsms/inter`, `adobe-fonts/source-serif`, `IBM/plex`, `undercasetype/Fraunces`, `floriankarsten/space-grotesk`, `googlefonts/atkinson-hyperlegible-next` and `JetBrains/JetBrainsMono`. Each file's own name table carries its family's copyright line and version, read from the files above.

- **Source:** the Fontsource npm packages (`@fontsource-variable/*` and `@fontsource/ibm-plex-serif`, 6.0.0). They carry the upstream files and each family's licence text with its copyright line, and are pinned and locked like the sandbox's other libraries.
- **Licence in the app:** OFL-1.1 is accepted for these eight packages only, as a scoped exception, the way `licenses-extra.json` scopes other exceptions. Each family's licence text appears in Settings › About › Open-source licences, as every bundled library's does.
- **The files ship unmodified:** no re-subsetting, renaming or conversion. IBM Plex has a Reserved Font Name, which the OFL forbids on a modified version, so this matters for it in particular.
- **Loading:** the typed frame's CSP allows fonts only from `data:` and `blob:` (G.3). The host passes in the deck's theme's two families, about 250 KB at most, never all eight. The export webview does the same.
- **In a `.pptx`** the theme names its fonts with a fallback: Inter, IBM Plex Sans, Space Grotesk and Atkinson Hyperlegible Next fall back to Calibri; Source Serif 4, IBM Plex Serif and Fraunces to Georgia; JetBrains Mono to Consolas. A `.pptx` names fonts rather than carrying them (A.10), so a computer without them shows the fallback.
- **Scripts beyond Latin** use the system's fonts, as B.9 says: the theme's colours stay and only the font changes.

### G.6 Present mode and the presenter view

- **Present** is a button in the pane bar. It opens a menu with the display to present on and whether to show the presenter view. It starts from the selected slide, or from the first with Shift.
- **The host opens the presentation window.** A sandboxed frame can't go full screen or open a window, so the host opens a full-screen window on the chosen display and draws the same renderer in it, in the same kind of typed frame with the same CSP. The presenter view stays in the app's own window. The host keeps the two in step (slide number, timer). The two frames never talk to each other.
- **Presenter view:** the current slide, the next slide, the notes in large text (a size control beside them), the elapsed time with pause and reset, the clock, "Slide 3 of 10", and a row of thumbnails to jump with. With a single display it opens beside the presentation window, which the person can switch to.
- **Keys:** →, Space, Page Down and ↓ go forward; ←, Page Up and ↑ go back; Home and End; a number then Enter jumps to that slide; B or . blacks out the screen, W whites it out; Esc ends. Presentation clickers send these keys, so they work with no setup.
- **Links** on a slide don't open during the presentation; outside it they open through the host as A.4b says.

### G.7 Export

The Export menu (the Docs pane's, A1) offers three choices in a small dialog:

- **PowerPoint (.pptx).** Written by `dn-office` in Rust, as A.4 decided: a slide master with the twelve layouts, title and body placeholders filled in (so Outline view and the reading order work), the theme's colours and fonts in `theme1.xml`, tables as tables, charts as chart parts with their data in an embedded workbook (so "Edit data" works), speaker notes, and alt text. PptxGenJS (MIT) stays option B as in A.12. It is not recommended now: its last commit was 2025-06-26, its bytes would come from a webview, and the Node would lose `.pptx`.
- **PDF.** The engine's print of the whole deck, one 16:9 page per slide (A.3). An option prints notes pages instead: the slide above its notes, on A4 or Letter by the person's region.
- **Images (.png).** Each slide at 1920 × 1080, from the engine's capture (A.6, `dn-print`). One slide saves as one file. More than one goes into a folder the person picks, with files named `01 Title.png`.

All three can cover all slides, the current slide or a range. They go through the host's save dialog and the save confirmation (A1), as every export does.

### G.8 The guide

- `prompts/slides-v1.md` (A.6), served by `artifact_guide` as a skill (Amendment C), with a shorter version for local models. It covers one idea per slide, titles that make a point ("Revenue grows 3× a year", not "Revenue"), at most 6 bullets, a chart over a table of numbers, notes for what is said aloud, and which layout to use when.
- The create tool's description and the `artifact-design` guide route **any deck, pitch, presentation or slides to `slides`, never a React page**, the way Amendment A routes documents to `doc`. The eval gains the cases A.6 lists: a ten-slide pitch deck with a chart, and a short training deck with notes. Each also runs a check that no React deck was written.
- A React deck that already exists stays as it is. Asked to change one, a model may offer to remake it as slides.

### G.9 Options considered

| Option | For | Against | Verdict |
| --- | --- | --- | --- |
| **A. Our renderer, editing in place, present mode in a host window, Rust `.pptx`** | One component for every view; editing works with the DOM; no new code libraries; the Node can make `.pptx` | Our code to write: layouts, sort, undo and the `.pptx` writer with charts | **Chosen** |
| B. reveal.js as the stage | Proven keys, scaling and print | Speaker view, full screen and editing all fight the sandbox; a `<style>` element and its own DOM | Runner-up for the stage only |
| C. A's form-based editor | Least code | Not what people expect from a presentation editor | Superseded by A |
| D. PptxGenJS for `.pptx` | Masters, placeholders, notes and charts already written | Quiet since 2025-06; bytes from a webview; no `.pptx` on the Node | Kept as option B (A.12) |
| E. Slidev or Marp | Popular authoring tools | Build-time Vue and Vite, or Markdown with no layouts; neither runs in our frame | Not chosen; possible imports later |

### G.10 Rollout

A6 becomes four steps, each behind its own screens:

1. **G1:** the format, the validator, the renderer in the pane (read-only), the twelve themes and the eight fonts, the guide and the routing, and the eval cases. Models stop writing React decks from this step.
2. **G2:** editing (text in place, the strip, the sorter, the pickers, notes, undo), with the working draft (A.7).
3. **G3:** present mode and the presenter view.
4. **G4:** export: `.pptx`, PDF and images. PDF and images use the engine path A1 builds; `.pptx` needs the `dn-office` crate, which the Sheets step starts.

### G.11 Threat model

- **The presentation window** is a new host window. It holds a typed frame with the same sandbox, CSP and origin rules as the pane, and no bridge capabilities: it gets the slide number and the document from the host and sends back only "next", "previous" and "end". It shows only artifacts already in the pane.
- **Edits** from the frame are typed ops checked by the same Rust validator as a model's write (A.7). A forged op from a bug in the frame can change only the draft of the deck shown, which is what the person could do by typing.
- **The `.pptx` writer** writes only what the schema holds: no macros, no external links, no OLE. Its output is checked in CI with python-pptx and OOXML-Validator (A.10a).
- No new network access: nothing in this amendment fetches.

### G.12 Questions and answers (accepted 2026-12-27)

1. **Edit slides in place (type on the slide, drag to reorder, a sorter, pickers, undo) instead of A.7's form?** Accepted: yes, with no free positioning, as A decided.
2. **Present mode in a host window on a chosen display, with a presenter view in the app (notes, timer, next slide)?** Accepted: yes.
3. **Keep `.pptx` in Rust (A.4) rather than PptxGenJS?** Accepted: yes, for the reasons in G.7.
4. **Plain text in this version (no bold, italic or links inside bullets)?** Accepted: yes. Formatted text can come later through Tiptap, which Docs already uses.
5. **Six themes to start (G.5), not eight?** Accepted with more: twelve themes (G.5).
6. **Bundle Inter and Source Serif 4 (both SIL Open Font License 1.1) as the themes' fonts?** Accepted with more: eight open families (G.5a).
7. **Our own drag and undo instead of a library?** Accepted: yes. `@dnd-kit` is the fallback.
8. **Route every new deck to `slides` and leave existing React decks alone?** Accepted: yes.
9. **Rollout G1 to G4 as in G.10?** Accepted: yes.

Screens for each step are in the Design System entry **SlidesEditor** (the deck in the pane, editing a slide, the sorter, present mode with the presenter view, the export dialog and the themes, each in light and dark), with a card that shows all twelve themes in their fonts.

## Amendment H (accepted, 2027-01-01): the model tests its artifact before handover

**Status:** Accepted, 1 Jan 2027. Screens and words: [`docs/design/artifact-selftest.md`](../design/artifact-selftest.md). Issue: #2048. This amendment changes no code; the build follows in small steps.

**Problem.** A page that fails is found by the person, not before handover. The sandbox's script errors lose their details on macOS, repair lives in the pane and not in the model's turn, nothing checks that an HTML page is a page, and the model's "it works" has no result behind it.

**Decision.**
1. **`artifact_test`**, a read-only tool beside `artifact_view`. It renders the latest version in a hidden webview of the kind Windows uses for artifacts (no capability, token-checked routes), waits for the page to settle, and returns: rendered, document (HTML), mounted (React), the errors with message, file, line and the lines around it, what the sandbox blocked, and the version tested. The bridge answers every request with a fixed "not available while testing"; a page that waits for a permission is reported as needing it, not as an error. Types: `html`, `react`, `svg`, `mermaid`; the others say "nothing to run".
2. **The loop runs inside the turn:** at most 3 fix rounds per artifact; a round that leaves the same first error stops it. The pane's automatic repair for HTML and Mermaid is removed; React's line-based repair stays.
3. **The app writes the result line** under every reply that makes or changes an artifact: one line per artifact, with exactly these strings: **"Tested: runs without errors."** (the latest version passed); **"Not working yet: ‹first error, one line›."** with **Show details** and **Ask to fix** (the rounds ended with a failed test); **"Not tested."** (no test of the latest version was made, which is also what shows on a platform where the tool is gated off). Artifact types with nothing to run (markdown, doc, sheet, slides) show no line. The model's wording is never trusted over this line.
4. **Ask to fix stays only as the last resort,** after the rounds fail, or for a page the person edited or opened from an earlier chat.
5. **The validator refuses a fix that changes the page's shape** (`artifact_update`, `artifact_rewrite`): an HTML page that is only script, a change of type, a React page without a default export, and a fix that removes more than 60% of the lines.
6. **The webview is hidden; no off-screen fallback.** A spike on macOS showed that a hidden webview runs the page and its timers, and that the page must be the top-level document, without the CSP `sandbox` directive, for an error to keep its message and line (the threat model below says what that changes).

**Threat model.**

*What changes.* In the pane, an artifact runs in an iframe whose CSP carries `sandbox allow-scripts`. That directive gives the page an opaque origin, so it cannot touch the app's origin, storage or routes, cannot navigate the window, open popups or submit forms, and cannot use plugins or downloads. A spike on macOS (WKWebView) showed that the directive also hides every script error's message and line ("Script error."), and so does any iframe. A test that returns "no details" is no test, so the test webview loads the page as its **top-level document, without the `sandbox` directive**. This is a weaker control than the pane's, for the length of one test, and it is the one decision in this amendment that changes a security control.

*What replaces it.* All of these, each with a test:
1. **Its own label, named by no capability** (ADR-0012's design). The test webview gets a label constant of its own, not the pane's `artifact` label. Tauri's ACL refuses every call from it, so the IPC scripts Tauri injects into every webview reach no command. A unit test fails if any capability names the label, and a gate test shows `ipc://` and `postMessage` invokes from a top-level page are refused. The page loads from the artifact scheme (`artifact://`, `http://artifact.localhost` on Windows), which Tauri treats as a local origin; the ACL is what stands between it and the IPC. **A one-off origin per test:** the host part of the page's URL is a fresh random name for each test (`artifact://t-<random>/`, `http://t-<random>.artifact.localhost/` on Windows), so no test shares an origin, storage or service worker with another or with the pane; the scheme handler accepts only names it issued for a test that is running. If an engine cannot resolve such a host, the tool's PR says so here and the explicit wipe in control 3 stands in for it on that engine.
2. **Its own scheme-handler answer.** The handler serves this label only the artifact document and `/lib/`; every other route (search suggestions, `/host/`, `/frame/`) answers 404 for it, with a test for each.
3. **A non-persistent store.** The mechanism is chosen per platform in the tool's PR and written here before it merges: an incognito or non-default data store where the webview library exposes one for a child webview (WebView2 needs the main window's browser arguments, so the Windows way may be an explicit wipe instead), and otherwise an explicit wipe of cookies, local storage, IndexedDB, caches and service workers before and after each test. In every case a gate proves the store is empty at the start of a test.
4. **No network:** `default-src 'none'` (no `connect-src`, images, frames, media or fonts), with `form-action 'none'` and `base-uri 'none'`. The CSP does not govern WebRTC, DNS prefetch, preconnect, `<link rel=prefetch>` or `navigator.sendBeacon` in every engine, so the gate checks them with a local listener and a DNS probe on each engine, not by assuming the CSP covers them.
5. **No microphone, camera, location or clipboard, proved by an automatic check.** WebKit ignores `Permissions-Policy`, and wry grants microphone requests without checking the origin (`NO_MICROPHONE` in `lib.rs`: no artifact may have a top-level webview on macOS or Linux before #827 lands). **Hard ship gate:** the test webview ships on macOS only once an automatic check shows that microphone, camera, location and clipboard requests from the test page are all denied; Linux has the same gate. The check is a CI or e2e test that runs on each platform and fails the build if any request is granted, not a manual check. If it cannot pass on a platform, `artifact_test` stays off there until #827 has landed, and the model gets no test tool on that platform (the validator refusals and the result line still apply).
6. **No bridge:** the test host answers no request from the page.
7. **Navigation, new windows and downloads refused.** The repo has only a navigation handler today; the tool's PR adds a new-window handler that denies and a download handler that cancels, and tests `window.open`, `target=_blank`, `<a download>` and navigation to a blob or data URL.
8. **A kill and a timeout:** a test lasts at most 8 seconds, then the webview is destroyed, whatever the page is doing, and one test runs at a time. A busy-loop page and a memory-hungry page are in the gate.
9. **No person input:** the page gets no clicks or keys.

*What a hostile artifact could still reach.* Its own page and its own temporary store; CPU and memory for up to 8 seconds; the text it prints to the console, which goes to the model inside an untrusted-data block (`dn_core::untrusted`, with its notice; the pane's fix report uses the ARTIFACT_REPORT block) (a page can try to talk the model into something, as it can today through the pane's fix report). The test loop runs with nobody watching, so the report is limited: at most 20 errors, 200 characters per message and 5 source lines each, control and invisible characters removed (the rule `dn-blocks` already has), and wrapped as untrusted data. `artifact_test` never changes which tools the model may call next. It cannot reach the app's data, the keychain, files, other windows, the network or any Tauri command, if the nine controls above hold. Two things the CSP does not govern in every engine are checked by tests before the tool ships: WebRTC and DNS prefetch (no outbound connection may be seen), and `window.open` (no window may appear).

*The rAF shim is test-only.* A hidden page's `requestAnimationFrame` stops after one frame, so the test webview replaces it with a 16 ms timer so a game loop runs and its errors show. The shim is injected only into the test webview and never into a page that a person sees.

*Hard gate for the tool's PR.* The spike used a plain WKWebView. Before `artifact_test` merges, its PR repeats the spike inside Tauri's own (child) webview on macOS, and runs on Windows and Linux CI: (a) an error in a top-level page keeps its message and line; (b) a hidden or zero-size webview runs the page; (c) a call to any Tauri command from the test page is refused, and no capability names the label; (d) every route but the document and `/lib/` answers 404; (e) no outbound connection (HTTP, WebRTC, DNS, beacon) and no new window or download can be made; (f) the store is empty at the start of each test and `navigator.serviceWorker.register` fails; (g) a busy-loop page and a memory-hungry page are killed within the timeout; (h) the automatic check of control 5 passes on macOS and Linux (or #827 has landed). If any of these fails, the PR does not merge and this amendment is reopened.

### H.1 A written spec first, and a clean last round (accepted, 2027-01-01)

Builds on Amendment H; the card has the screens and words. Observed with an 8B Q4 local model: a direct request for a game failed repeatedly and each same-chat fix made it worse, while the model's own written prompt, run in a new chat, worked first time. Two generic causes: a small model plans and codes better in two steps, and failed attempts in the context are copied by the next fix.

1. **Spec step.** `artifact_create` takes an optional `spec` (plain text, at most 2,000 characters) before `content`, for `html`, `react`, `svg` and `mermaid`. It is stored with the version and carried forward like the design (ADR-0040); the validator refuses a `spec` on another type and a spec over the limit. The pane shows it as a collapsed **Spec** line; it is data, rendered as text, never markup.
2. **Clean last round.** When the first two fix rounds fail, the third is one separate model turn whose context is the core profile, the artifact guide, the spec, the person's request and the latest test report (at most 3 errors, inside the ARTIFACT_REPORT block as untrusted data). It asks for the whole artifact with `artifact_rewrite`. It carries no failed attempts. An artifact with no spec has an ordinary third fix round. This turn gets no tools beyond `artifact_rewrite` and `artifact_test`, so a hostile test report cannot widen what the model may do. The rule in Amendment H that a round leaving the same first error stops the loop does not skip this round: it still runs once, because a fresh context is the point.
3. **Off until measured.** Each step sits behind its own setting, off by default. It is turned on by default only when the artifact eval set, on the small local models and at least 3 runs per case and arm, shows the share of pages that pass within the rounds up by at least 10 points for the small models, not down for the others, and the share that fail the first test not up. The numbers go in the PR that turns it on.
4. **No domain rules.** Neither step names a kind of page; the spec's outline (what it does, controls and inputs, states, layout) is the same for every artifact.
