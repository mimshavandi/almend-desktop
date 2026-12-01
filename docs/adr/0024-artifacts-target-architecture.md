# ADR-0024: Artifacts target architecture: React by default, a fixed offline library set, a permission bridge, and installed apps

**Status:** Accepted (owner, 2026-11-30: "All as you recommended") · **Date:** 2026-11-30 · **Deciders:** project owner, lead · **Amends:** [ADR-0004](0004-artifacts-runtime.md) · **Extends:** [ADR-0006](0006-tools-mcp-capabilities.md), [ADR-0013](0013-plugin-api.md), [ADR-0015](0015-encrypted-sharing-and-forms.md), [ADR-0017](0017-licence-polyform-shield.md), [ADR-0020](0020-agent-runtime.md), [ADR-0021](0021-skill-scripts.md) (Amendment A), [ADR-0022](0022-data-origin-and-retention.md) · **Threat model:** [artifact-sandbox.md](../security/artifact-sandbox.md) · **Issue:** #515 (egress proxy), this PR

The owner decided the five points below in chat ("All five artifacts as you recommended", 2026-11-30). This ADR writes them down with what they need: the library set and its licences, the bridge protocol, installed apps, the threat-model changes and a rollout order. Every library, and the one new crate it names, needed the owner's OK here; the answers are at the end.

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

**Compiler: A, sucrase in the frame** (owner, 2026-11-30). The options, as they were weighed:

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
   - **One dialog in flight per artifact,** and a pause after a cancel, so an artifact can't stack dialogs.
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
| Files | Reading files the person didn't mean to share; writing over files; a wall of dialogs. | Only through the host's dialogs (a frame click can't be verified, so the dialog is the control); one dialog at a time with a pause after a cancel; the artifact never sees paths; size caps. |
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

The lead runs an independent review of the PR as well.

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
| **A. This ADR:** fixed offline libraries, a declared-and-granted bridge, installed apps in the same sandbox | Chosen by the owner. |
| B. Allow any npm import, fetched from a CDN at render time | No: the network for every artifact, no pinning, and a CDN outage or compromise reaches every artifact. |
| C. Give artifacts the app's IPC behind a filter | No: one filter bug is a full local compromise (threat model, assets). |
| D. Installed apps as real desktop apps (own process, file access) | No: that's a different trust level from a model-written page, and it would look like Almend's own windows. |

## Consequences

- **Easier:** most of what people ask artifacts to do (charts, spreadsheets, small tools that remember things) works offline, with no setup.
- **Harder:** the library set is ours to update and vet; every capability adds host code, UI and tests; the per-artifact grants need careful design so they stay readable.
- **Revisit:** the compiler choice, if very large artifacts are slow; the library list each half year (a library nobody uses goes).

## The owner's answers (2026-11-30, "All as you recommended")

1. **Libraries:** an OK to every row of §3's table (react and react-dom, Tailwind, recharts, lucide-react, d3, three, papaparse, SheetJS Community Edition, mathjs, date-fns, `@almend/ui`), and the 5–10 MB budget. They're listed in `docs/dependencies.md` as approved, and pinned when rollout step 1 adds them.
2. **Compiler:** **A**, sucrase in the frame, for single and multi-file artifacts. oxc isn't added.
3. **Limits as proposed:**
   - storage: 5 MB per artifact;
   - files: 20 MB;
   - a multi-file version: 64 files and 5 MB;
   - the model budget: 50 calls or 50,000 tokens a day per artifact, whichever comes first.
4. **The all-`https:` toggle** is removed when per-host network lands, with no transition period.

Also decided: the `.deb` depends on `pkexec` (ADR-0021 Amendment B's consent flow).
