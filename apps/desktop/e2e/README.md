# Desktop e2e (T-SHELL-05)

Real-app tests: WebdriverIO drives the built app through
[tauri-driver](https://v2.tauri.app/develop/tests/webdriver/), which runs the platform's
WebDriver (WebKitWebDriver on Linux, msedgedriver on Windows).

- CI job **`e2e`** (required): `ubuntu-latest`, WebKitGTK.
- CI job **`e2e-windows`** (required): `windows-latest`, WebView2. Its e2e build turns on WebView2 remote debugging through
  the window config; see [Windows WebView2 session](#t-shell-06-windows-webview2-session).
  Its msedgedriver log is uploaded as the `msedgedriver-log` artifact.

## Scenario (`specs/chat.e2e.mjs`)
1. Launch, new chat, send. Assert the answer streams (`data-status="streaming"`), completes and quotes the prompt.
2. Send a second message and press **Ctrl+.** mid-answer. Assert it ends `cancelled` with "Stopped".
3. axe-core on the chat screen: no `serious` or `critical` violations.
4. Quit and relaunch on the **same data dir**. Assert one conversation, both user messages, and both answers with their final status.

## Scenario (`specs/artifacts.e2e.mjs`, T-ART-06)
1. "Make an HTML artifact" → the dev fake model calls `artifact_create`. Assert the answer has an artifact card (title, `v1`) and the pane renders v1 in the sandboxed frame. The version label reads `v1 · model` and the pane says "Made by …".
2. "Please update the artifact" → `artifact_update` (exact match). Assert the frame shows v2.
3. Go back to v1 and press **Restore v1**. Assert `v3 — restored from v1 · you` and v1's content.
4. **In-app escape cases** (threat model S6). Run as artifact code inside the frame, judged from outside it:
   - the frame is on `artifact://localhost/frame/` with `sandbox="allow-scripts"` and origin `null`;
   - no `__TAURI_INTERNALS__` or `ipc` in the frame;
   - no access to the parent's DOM or IPC;
   - `fetch` to the network, `ipc://` and `tauri://` is blocked, and a local spy server gets no request (fetch or image);
   - a raw `webkit.messageHandlers.ipc` message with a guessed key creates no conversation;
   - `RTCPeerConnection` is absent.

## Scenario (`specs/layout.e2e.mjs`, #1537)
With the artifact pane open, ask for a "wide reply" (the dev fake model: a 300-character code line, a table of twelve columns, a long link). At 1280 and 1024 CSS pixels wide, assert the message list's `scrollWidth` is at most its `clientWidth`, the code block and the table scroll inside their own boxes, and the link stays inside the list.

The app is a **debug** build with `--features dev-fake-model,custom-protocol`: the canned streaming model plus the UI embedded from `dist/`. `ALMEND_DATA_DIR` points at a temp dir for the run, and `ALMEND_FAKE_DELAY_MS=80` slows the stream so Stop lands mid-answer, and `ALMEND_FAKE_LOAD_MS` makes the fake "load" for that long before each answer, as a local model does (the config sets 1200 for `working.e2e.mjs` only, 0 for the others). In the fake, a message containing "take your time" holds the first word back for 3 seconds and one containing "drop the stream" ends the stream with an error after a few words (`specs/working.e2e.mjs`). Selectors are `data-testid` only.

## Run locally (Linux or Windows)
```sh
cargo install tauri-driver --version 2.0.6 --locked
npm --prefix apps/desktop ci && npm --prefix apps/desktop run build
cargo build -p almend-desktop --features dev-fake-model,custom-protocol
cd apps/desktop/e2e && npm ci && npm test        # Linux headless: xvfb-run -a npm test
```
- Linux needs `webkitgtk-webdriver` (Ubuntu 24.04+; `webkit2gtk-driver` on older releases).
- Windows needs an msedgedriver whose major version matches the installed WebView2 runtime; set `MSEDGEDRIVER=<path>`.

## T-SHELL-06: Windows WebView2 session
**Symptom (fixed).** Every `POST /session` failed with `session not created:
DevToolsActivePort file doesn't exist` (60 s per try).

**Cause.** msedgedriver turns on WebView2 remote debugging only through the
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` environment variable (`--remote-debugging-port=0
--enable-automation …`). wry always sets `AdditionalBrowserArguments` through the WebView2
API (at least `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`), and on this
runtime the API value wins: the environment variable's switches never arrive, no DevTools
port opens, and no `DevToolsActivePort` file is written.

Evidence from CI:
- Launched by hand with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`,
  nothing listens on 9333.
- `WEBVIEW2_USER_DATA_FOLDER` *is* honoured: the profile lands there, not in
  `%LOCALAPPDATA%\ai.almend.app\EBWebView`. So it was never a user-data-folder mismatch.
- `ms:edgeOptions.args` (`tauri:options.args`) are passed to the app's command line, not to
  WebView2, so they can't carry the switches either.

**Fix.** The e2e-windows job builds the app with the debugging switches in the window's
`additionalBrowserArgs`. It generates `TAURI_CONFIG` from `tauri.conf.json` at build time:
each window gets its own value (or wry's default) plus `--remote-debugging-port=0
--enable-automation`. WebView2 then writes `DevToolsActivePort` into the profile folder
msedgedriver chose, and the session starts. Only the CI e2e build is affected; the app's
config and release builds are unchanged.

To reproduce locally on Windows, build the same way:
```powershell
$env:TAURI_CONFIG = '{"app":{"windows":[{"label":"main","title":"Almend","width":1280,"height":820,"minWidth":900,"minHeight":560,"additionalBrowserArgs":"--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port=0 --enable-automation"}]}}'
cargo build -p almend-desktop --features dev-fake-model,custom-protocol
```
(The CI step derives this from `tauri.conf.json`, so keep the two in step if you copy it.)

Done: `e2e-windows` was green three runs in a row on the fix, and no longer has
`continue-on-error`.

## macOS: manual release checklist
macOS has no WebDriver for WKWebView, so run this before every release, on a signed build where possible.

- [ ] `npm run dev:app` (or the release build plus a provider key): the app launches; the title bar shows traffic lights over the overlay title bar, and the window can be dragged by the title bar.
- [ ] New chat → send → the answer streams; markdown and code highlighting render; Copy on a code block works.
- [ ] Second send → **⌘.** stops it → "Stopped" with Retry; Retry streams a new answer.
- [ ] Quit (⌘Q) → relaunch → the conversation and all messages are listed; a stopped answer keeps its partial text.
- [ ] Delete a chat → Undo restores it; delete again, quit within 10 s, relaunch → it stays deleted.
- [ ] Settings → Models: save a provider key → macOS asks for keychain access the first time; "Key saved". Remove key → Undo restores it.
- [ ] ⌘N, ⌘,, ⌘\, ⌘⇧C work; Tab reaches every control with a visible focus ring; VoiceOver announces "Answer complete" once per answer.
- [ ] Light and dark appearance (System Settings) both follow the design tokens.
- [ ] **Artifacts:** "Make an HTML artifact" opens the pane with v1. "Please update the artifact" shows v2. Restoring v1 makes v3. Light and dark both read correctly.
- [ ] **WKWebView sub-frame IPC** (artifact review, S1): open an artifact, choose the artifact frame in Web Inspector, and run the checks below in its console.
  - `typeof window.__TAURI_INTERNALS__` is `"undefined"`.
  - `window.webkit.messageHandlers.ipc.postMessage(JSON.stringify({cmd:"create_conversation",callback:1,error:2,payload:{},options:{},__TAURI_INVOKE_KEY__:"guess"}))` creates **no** chat (check the chat list). Don't copy app logs into issues: Tauri's rejection message includes the live invoke key.
  - wry's WKWebView handler does **not** filter sub-frames, and it reports the frame's URL (`artifact://localhost/frame/`), which Tauri counts as a local origin. The invoke key, injected only into the main frame, is what stops this.
- [ ] WebRTC is not exposed to artifact frames: in the frame console, `typeof RTCPeerConnection` is `"undefined"`. WKWebView can't turn WebRTC off without a private API, so the in-frame bridge is the control there.
- [ ] Network stays off: in the frame console, `fetch("https://example.com")` is blocked by CSP. **Allow network for this artifact** asks a second time before it turns on.
- [ ] Links in answers don't navigate the window (the navigation guard logs "blocked navigation").

## Preview builds (unsigned)
For testing real models before releases are signed (#51). The `preview` workflow (`.github/workflows/preview.yml`) makes a release build for Apple silicon: `tauri build`, with local inference (llama.cpp + Metal) on, no dev fake model and no e2e flags. A step checks that the binary contains no dev-only strings. The build is **not signed or notarized** and **not published**: it's a workflow artifact, kept 14 days and visible to repo collaborators only.

- **Run it:** Actions › preview › Run workflow (on any branch), or push a tag `preview-*`. From a terminal: `gh workflow run preview --ref <branch>`.
- **Get it:** the run's Artifacts list has `Almend-Desktop-<version>-preview-<sha>-macos-arm64` (a `.dmg` and an `.app.zip`), or use `gh run download <run-id>`. The run summary lists the commit, version and sizes. Settings › About shows "Preview build (unsigned), commit <sha>".
- **Open it:** macOS blocks unsigned apps the first time. Right-click (Control-click) the app › **Open** › **Open**. On macOS 15 and later, if there is no Open button, try to open the app once, then use **System Settings › Privacy & Security › Open Anyway**. Or run `xattr -dr com.apple.quarantine "/Applications/Almend Desktop.app"`.
- **Expected:** `codesign -dv` reports an ad-hoc signature (or none), and `spctl -a -vv` reports *rejected*. Keychain prompts name the app as unsigned, and you'll be asked again after each new build.

### Preview installers for all OSes (`release-preview`)
`.github/workflows/release-preview.yml` builds unsigned release installers:
- macOS `.dmg` for arm64 and x64, each built natively and ad-hoc signed with `codesign -s -`;
- Windows NSIS `-setup.exe` (no `.msi` in previews);
- Linux AppImage, `.deb` and `.rpm`, built on Ubuntu 22.04 for an older glibc.

The `updater` feature is off. Each installer is smoke-tested on its own OS:
- **macOS:** mount the dmg, copy the app to Applications, launch it, and check that the process is alive and has a window.
- **Windows:** install silently. UI Automation must find the "New chat" button. tauri-driver can't attach to a build without WebView2 remote debugging, which must not ship.
- **Linux:** install the deb, then run `npm run smoke` (`specs/smoke.e2e.mjs`, tauri-driver) against both the installed binary and the AppImage. The `.rpm` is installed with dnf in a `fedora:latest` container and must start under Xvfb.
- **Every OS:** reinstalling must leave the local data folder unchanged.

The workflow artifact holds every installer, `SHA256SUMS.txt` and the smoke logs.

- **Dry run:** start the workflow with `publish` off, or push a `release-preview-check-*` tag; neither ever publishes.
- **Publishing:** the `publish` job runs only from `main` with `publish: true`. It creates a GitHub pre-release, "Almend Desktop <version> (Preview, unsigned)", with notes from `.github/release-preview/notes.md`.

Real-model checklist (#51), on the preview build:
- [ ] Models › download a small model from the built-in list. Pause and resume three times: it resumes from where it stopped and ends **Ready** (checksum verified).
- [ ] Start a download, quit (⌘Q) mid-download, relaunch: the row is **Paused** at its size, and Resume finishes it.
- [ ] Chat with it: the answer streams and the model badge says **On this device**.
- [ ] Switch models while a reply is streaming: the reply finishes on the old model, and memory (Activity Monitor) drops once it ends, with no second copy of the weights.
- [ ] With nothing streaming, switch models five times: memory stays at one model's footprint.
- [ ] Two chats on one local model: sending in the second while the first streams says the model is **busy**, without a crash or a mixed-up answer.
- [ ] Hugging Face: Add from Hugging Face › search a GGUF repo › pull a quant. It downloads, verifies and chats. A gated repo asks for access or a token. An `almend://models/add` link opens the add screen.

## almend:// links: manual checks per OS (T-INF-12)

These need an installed build, so CI can't run them. On every OS, open these from a browser or terminal:
- a valid link: `almend://models/add?repo=Qwen/Qwen2.5-0.5B-Instruct-GGUF&quant=Q4_K_M`;
- an invalid link: `almend://models/add?repo=x&download=1`.

Expect:
- The valid link opens Settings › Models on the confirmation, with the Q4_K_M version first and "Chosen by the link". **Nothing downloads until you click Download.**
- The invalid link is ignored; the app logs "ignored an almend:// link".
- A second valid link while the confirmation is open is ignored. After "Not now", a new link opens again.
- A composer draft you were typing is still there when you go back to the chat.

**macOS (.app / DMG)**
- `Contents/Info.plist` › `CFBundleURLTypes` lists **only** the `almend` scheme.
- With the app running, a link brings the same window forward. No second window or Dock icon appears.
- Cold start: quit the app, then open a link. The app starts and shows the confirmation, not the last chat.

**Windows (MSI and NSIS)**
- The installer registers **only** `HKCU\Software\Classes\almend`, with no other keys or file associations. Check with `reg query HKCU\Software\Classes\almend /s`.
- Uninstalling removes that key.
- With the app running, a link focuses it, and no second process stays in Task Manager.
- Cold start shows the confirmation.

**Linux (.deb / .rpm / AppImage / Flatpak)**
- The `.desktop` file's `MimeType=` is **only** `x-scheme-handler/almend;`. `xdg-mime query default x-scheme-handler/almend` names Almend.
- A packaged release doesn't rewrite `~/.local/share/applications` at launch. Only dev builds and the AppImage register the scheme at run time.
- Single instance works over D-Bus: a link while the app runs focuses the existing window, and `pgrep -c almend-desktop` stays 1.
- Flatpak: a link from the host browser reaches the sandboxed app through the portal and opens the confirmation.

## Windows: the artifact webview (threat model R8, ADR-0012)
WebView2 runs the app's init scripts in sub-frames too, and Tauri defines its IPC object there so that it can't be removed. So on Windows artifacts render in a separate child webview labelled `artifact`. No capability names that webview, and Tauri's ACL refuses every call from it. The child is out of WebDriver's reach, so:

- `artifacts.e2e.mjs` checks the Windows flow through the pane and the e2e-only `artifact_child_state` command (dev fake-model builds only).
- `artifact-child.e2e.mjs` runs the isolation checks:
  - from the child's host page (`artifact_child_probe`);
  - from artifact code in its frame (the fake model's "probe artifact", which reports in the pane's issue list).

  It also checks that an app dialog over the pane hides the child, and that the child follows window resizes. Whole-screen captures go to the `e2e-screenshots-windows` CI artifact.

**Tauri upgrades.** Multiwebview is Tauri's `unstable` API, and Tauri is pinned to `~2.11`. Any change to the Tauri version must pass `e2e-windows`, with `artifact-child.e2e.mjs`, before it merges, plus the manual window checks below on macOS.

## Manual window checks (every Tauri upgrade)
`unstable` makes every window's own webview an auto-resized child. `window.e2e.mjs` covers resizing on all three OSes. Check these by hand:
- [ ] macOS: the overlay title bar and the traffic lights are where they were; dragging the title bar moves the window; double-clicking it zooms.
- [ ] Windows and Linux: dragging the title bar moves the window; resizing from every edge keeps the app filling the window.
- [ ] Windows: with an artifact open, open the model menu, a tooltip and the Delete-all dialog over the pane. The artifact area goes blank while each is open and comes back after.
- [ ] Windows: click into an artifact and press Esc: the pane closes. Press Ctrl+N inside an artifact: a new chat starts. Tab through an artifact: focus comes back to the app.

## Release checklist: artifacts
Run these on the signed release build of each platform, in addition to the lists above.

**macOS (WKWebView)**
- [ ] Create, update and restore an artifact (HTML, SVG, Markdown, Mermaid, React, code): each renders, and the version label and "AI-generated · Made by <model>" are right.
- [ ] In the artifact frame's Web Inspector console:
  - `typeof __TAURI_INTERNALS__`, `typeof ipc` and `typeof RTCPeerConnection` are `"undefined"`;
  - `fetch("https://example.com")` is blocked by CSP;
  - `parent.document` throws;
  - `Object.isFrozen(Object.prototype)` is `false` (and `true` in the main window's Web Inspector).
- [ ] "Make a chart artifact" (dev fake model) or a model's TSX artifact with recharts, lucide-react and `import "tailwindcss"` renders the chart, the icon and the Tailwind styles.
- [ ] The raw `webkit.messageHandlers.ipc` message above creates no chat.
- [ ] **Ask to fix** sends a message whose report is inside the `ARTIFACT_REPORT` block.
- [ ] **Allow network for this artifact** needs the second confirm. After the model makes a new version, network is off again.
- [ ] Delete all local data → the confirm lists the artifact count → afterwards no artifact is listed.

**Windows (WebView2)**
- [ ] The same artifact flow as macOS: create, update, restore, the "AI-generated" line, "Ask to fix", network consent per version.
- [ ] In the artifact webview's DevTools (right-click › Inspect inside the artifact, debug builds): `__TAURI_INTERNALS__.invoke("list_conversations")` in the host page and in the frame rejects with "not allowed".
- [ ] `http://artifact.localhost/frame/` opened in the **main** window's DevTools serves the inert page (no script).
- [ ] The manual window checks above.

**Linux (WebKitGTK, release build)**
- [ ] The same artifact flow as macOS, on the release `.deb`/AppImage, not just the debug e2e build.
- [ ] The artifact frame loads, so the navigation guard allows `artifact://localhost/frame/` in a release build too.
- [ ] `typeof RTCPeerConnection` is `"undefined"` in the main window too (WebKitGTK `enable-webrtc` is off).
