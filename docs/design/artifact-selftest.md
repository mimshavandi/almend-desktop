# Artifact self-test: the model checks its page before handing it over

Design card for #2048, accepted on 1 Jan 2027, with [ADR-0024 Amendment H](../adr/0024-artifacts-target-architecture.md#amendment-h-accepted-2027-01-01-the-model-tests-its-artifact-before-handover). It changes no code. Words in quotes are the exact interface text.

## What goes wrong today (read from main)

A Snake game made as an HTML artifact shows all four gaps:

1. **The frame's error is muted on macOS.** WebKit hides script errors in a sandboxed frame, so the report holds only "A script in this artifact threw an error (this engine hides the details for sandboxed content)" (`runtime/bridge.ts`). The model gets no message and no line to fix.
2. **Repair lives in the pane, not in the turn.** `autoRepair.ts` runs only while the artifact pane is open, only for a version the model made in this session, at most 2 times per artifact and per message. For HTML it sends a new chat message ("Artifact … reported problems"); only React is repaired inside the app, from the error's line. Whatever the repair does is not checked by the model's own turn.
3. **Nothing checks the shape of an HTML page.** The store's checks (`check_content`, browser storage, capabilities, title, design) accept any text as `html`. A "fix" that saved bare JavaScript as the page body passed, and the pane showed the code as text. A page of text raises no script error, so nothing was reported and no repair was started.
4. **The model's words are not tied to a result.** `artifact_create` and `artifact_update` answer with the saved lines. Nothing tells the model whether the page ran, so "now running without errors" is a guess.

## The tool: `artifact_test`

One read-only tool, available wherever `artifact_view` is. Input: `id` (and `path` for a multi-file page). It renders the **latest version** in the sandbox with no person watching, waits for the page to settle (load, then 1.5 s, then stop), and answers:

| Field | Meaning |
|---|---|
| `rendered` | something visible was drawn (a non-empty body, or a mounted component) |
| `document` | HTML only: the page has a document or at least one element, and its text is not just script |
| `mounted` | React only: the default component mounted without a thrown error |
| `errors` | each script error, unhandled rejection and `console.error`, with message, file, line and column, and the 5 lines around it |
| `blocked` | what the sandbox refused (network, CSP) and the line that asked |
| `version` | the version tested |

Rules:

- **The details are not muted.** The test webview loads the page as its top-level document without the CSP `sandbox` directive, because WebKit hides the message and line of every error raised inside an iframe or under that directive. A spike on macOS showed the details are kept this way. What replaces the directive is in the ADR's threat model, and the tool's PR must pass a hard gate there.
- **It tests what the person would see**, with the same base stylesheet, tokens and bridge, but the bridge answers every request ("ask the model", storage, files) with a fixed "not available while testing" and the page's permission asks are not shown. A page that waits for a permission is reported `needs` with the capability, not as an error.
- **A hidden webview of the kind Windows already uses for artifacts** (no capability), with a non-persistent store, no network and no bridge. A hidden page's `requestAnimationFrame` stops after one frame, so the test webview (only that one) replaces it with a 16 ms timer so a game loop runs. A test lasts at most 8 seconds. No new dependency.
- **Types:** `html`, `react`, `svg`, `mermaid` (a diagram that does not parse is an error). `markdown`, `doc`, `sheet` and `slides` are checked when written and have nothing to run: the tool says "nothing to run".
- A test is cheap and not counted against any limit except the loop's own (below).

## The loop inside the turn

- After `artifact_create`, `artifact_rewrite` or `artifact_update` on a page that runs code, the tool result adds: "Not tested yet. Call artifact_test before you say it works."
- The guide tells the model: test, read `errors`, fix with `artifact_update`, test again. **At most 3 fix rounds per artifact in a turn.** A round that leaves the same first error and the same text is not repeated: the loop stops there.
- A test that passes ends the loop. A test that cannot finish (the frame does not start) says so and counts as failed.
- The 3 rounds are inside one model turn. The pane's own automatic repair for HTML and Mermaid (the "Artifact … reported problems" message the app sends) is **removed**. React's line-based repair stays as the first try while a page is in view, because it saves only a page that compiles.

## A written spec first, and a clean last round (#2060)

A manual test with an 8B Q4 local model: asking directly for a game failed several times and each fix in the same chat made it worse; asking the model to write a prompt for the game, then running that prompt in a new chat, worked first time. Two generic causes, no rule about any kind of page: a small model does better with a written spec before the code, and failed attempts left in the context are copied by the next fix.

**The spec.** For a new `html`, `react`, `svg` or `mermaid` artifact, the guide tells the model to write a short spec before the code: what the page does, its parts, states and controls, and its layout, at most 2,000 characters, plain text. It is the `spec` argument of `artifact_create`, placed before `content`; the validator refuses it on any other type and over 2,000 characters. It is stored with the version and carried to later versions, as the design is (ADR-0040); a fix does not change it unless the request changes what the page should do. A typed or text artifact has none.

**The clean last round.** The three fix rounds of the loop are unchanged until the third. If the first two tests failed, the third round is not another patch. The app makes one separate model turn whose context holds only the core profile, the artifact guide, the spec, the person's request, and the latest test report (up to 3 errors, in the ARTIFACT_REPORT block as untrusted data). Its tools are only `artifact_rewrite` and `artifact_test`, and it asks for the whole artifact with `artifact_rewrite`; the failed attempts and the earlier fix messages are not in it. The result is saved as a new version and tested like any other; the result line decides what the person sees. The rule that a round leaving the same first error stops the loop does not skip this round: it still runs once, because a fresh context is the point. An artifact with no spec (made before this, or by a model that skipped it) has an ordinary third fix round, and the result line is the same either way.

**Measured before it is on.** Both steps are off by default, each behind its own setting, until the artifact eval set shows them helping on small local models (the 4B and 8B Q4 in the set, at least 3 runs per case and arm) and not hurting the cloud models: the share of pages that pass within the rounds must rise by at least 10 points for the small models and not fall for the others, and the share of pages that fail the first test must not rise. The numbers go in the PR that turns a step on.

**The spec on screen.** Under an artifact's card, a collapsed line in the same style as **Reasoning**: **Spec** with the words "The plan the model wrote first". It is closed by default and shown only when the version has a spec. It opens to the text as plain text (never markup), at most 12 lines tall with its own scroll. The disclosure is a button with `aria-expanded`, opens with Enter and Space, and is a tab stop; it sits between the card and the result line. While the spec is still arriving the line shows **Spec** and the text grows; the card appears when the artifact is made. The pane's "About this artifact" menu also lists the spec, read-only. No edit control: to change what the page should do, the person says so in the chat.

```
┌─ Snake ───────────────────────── v2 · HTML ─┐  [Open]
│ Not working yet: ctx.nothere is undefined   │
└──────────────────────────────────────────────┘
  ▸ Spec  The plan the model wrote first
```

## What is claimed, and by whom

The app, not the model, says whether the page was tested. Under every reply that makes or changes an artifact, one line for each artifact it changed:

| Result of the last test of the latest version | Line under the reply |
|---|---|
| passed | "Tested: runs without errors." (a check icon) |
| failed after the rounds | "Not working yet: ‹first error, one line›." with **Show details** and **Ask to fix** |
| never tested, or the tool is gated off on this platform | "Not tested." |
| nothing to run (markdown, doc, sheet, slides) | no line |

If the last test of the latest version did not pass, the pane's error bar says what failed too. The model's wording is never trusted over this line. The guide also says: claim success only after a pass; otherwise say what still fails, in plain words, and which part you could not fix.

While it runs, the tool card says "Testing the page…", then "Tested v3: no errors" or "Tested v3: 2 errors". During a fix round it says "Fixing (2 of 3)…".

## What happens to Ask to fix

- **It stays**, but only in the "Not working yet" line and in the pane's error bar for a version that failed, after the in-turn rounds are used up, and for a page the person edited or opened from an earlier chat. It is the last resort, not the way to get a working page.
- **Label:** "Ask to fix" unchanged. It sends the full error report, as now, and the model tests again in that turn, with 3 new rounds.
- The "Stopped fixing this automatically. … Use “Ask to fix” to try again." note goes away with the pane's automatic repair.

## The validator refuses a fix that changes the page's shape

Applies to `artifact_update` and `artifact_rewrite` on an existing artifact. The call fails with a message that says what to change:

- **HTML:** the new text must contain at least one HTML element and must not be only script. Refusal: "This page would be only JavaScript. An html artifact is a page: put the code in a <script> tag inside it. Call artifact_update on the lines you read, or write the whole page."
- **Type:** an update or rewrite never changes the type. Refusal: "This artifact is html; it cannot become react by a fix. Create a new artifact if you need a different type."
- **React:** the new text must still export a default component (checked by the same parser the pane uses).
- **Size:** a fix that drops more than 60% of its lines is refused with the line counts: "This would remove 140 of 180 lines. A fix changes the part that is wrong; to start over, say so and write a new version."

These refusals follow the existing retry rule: one retry, with the message above.

## ADR-0024 Amendment H

The decision and its threat model are in the ADR (Amendment H). In short: `artifact_test` joins the model's tools, a hidden test webview renders the page (gated on macOS and Linux by the automatic permission-denial check below), the loop is bounded at 3 rounds, the app writes the result line, and the validator makes the four refusals above.

## Checks before it ships

1. The Snake game's v1 and v2 (kept as fixtures) are tested: v1 reports its error with a line, v2 is refused by the validator before it is saved.
2. A page that renders but throws in a timer after 1 s is caught.
3. A React page that does not mount, a Mermaid diagram that does not parse and an SVG with no shape each report their own failure.
4. A reply that says "works" with a failed test shows "Not working yet" under it.
5. The same eval cases as the artifact eval run with the tool on and off; the share of pages that run must rise and the share of replies that claim success over a failed test must be 0.

## Decisions (1 Jan 2027)

1. The pane's automatic repair for HTML and Mermaid is removed.
2. Up to 3 fix rounds per artifact per turn.
3. A hidden webview, settled by a spike on macOS: it runs the page. The 1×1 px off-screen frame is not needed and is not built. Running the page without the CSP `sandbox` directive in that webview is a change to a security control; it is decided explicitly, with the threat model in the ADR.
4. The result line shows under every reply that makes or changes an artifact.
5. The spec step and the clean last round (#2060) are built behind their own settings, off until measured (see the section above).

## Build order

Small PRs in milestone 0.2.2, each with tests and the Snake v1 and v2 fixtures: the validator refusals and the result line first (they do not depend on the webview), then the `artifact_test` tool with its permission-denial test, then the in-turn loop, then removing the pane's repair, then the spec step and the clean last round behind settings, with their eval run.

**Ship gate for the test webview:** on macOS, and the same on Linux, it ships only once an automatic CI or e2e check shows that microphone, camera, location and clipboard requests are all denied. If that check cannot pass, the tool stays off on that platform until #827 lands.

## How the ship gate runs, per check and per platform

ADR-0024 Amendment H lists the gate as checks (a)–(h). This section says where each one runs, so a check that does not run cannot pass by being absent. CI today has the unit-test job on macOS, Linux and Windows, and real-app e2e (WebDriver) jobs on Linux (WebKitGTK) and Windows (WebView2); there is no WebDriver for macOS's WKWebView, so no macOS e2e job exists.

| Check | What it proves | Linux CI | Windows CI | macOS |
|---|---|---|---|---|
| (a) an error in a top-level page keeps message and line | the report has something to fix | e2e spec | e2e spec | runtime probe |
| (b) a hidden or zero-size webview runs the page and its timers | the test sees a running page | e2e spec | e2e spec | runtime probe |
| (c) no Tauri command is reachable; no capability names the label | the page cannot reach the app | unit test (every OS) + e2e spec | unit test + e2e spec | unit test + runtime probe |
| (d) every route but the document and `/lib/` answers 404 | the page cannot reach the host routes | unit test (every OS) | unit test | unit test |
| (e) no outbound connection, new window or download | the page cannot send data out | e2e spec with a local listener | e2e spec | runtime probe |
| (f) the store is empty at the start; `serviceWorker.register` fails | tests do not share state | e2e spec | e2e spec | runtime probe |
| (g) a busy-loop page and a memory-hungry page are killed in the time limit | the test always ends | e2e spec | e2e spec | runtime probe |
| (h) microphone, camera, location and clipboard requests are denied | the page cannot use the person's devices | e2e spec | not needed (the webview denies them by default; the spec checks it) | runtime probe |

**The runtime probe.** Where CI cannot drive the webview (macOS), and as the last word on every platform, the app runs the same checks itself before the tool is offered: on first use in a session it loads a fixed probe page in the test webview, and the page asks for each device, opens a window, makes each kind of connection, registers a worker, and loops. The host counts what was granted or reached. The tool is offered to the model only if **every** request was denied or refused, the store was empty and the probe was killed in time.

**Fail closed.**
- The tool is not offered to a model unless the probe ran in this session and passed. No result (the probe did not run, a platform without a webview, an error while running it, a time-out) is the same as a failure: the tool is absent, the model is told nothing about it, and the line under the reply reads "Not tested."
- A platform is listed in code as "gate proved" only by a value the probe sets at run time; nothing is read from a constant that a skipped job could leave in place. A unit test on every OS fails if the tool is offered with no probe result, with a failed one, or with a partial one (each check missing in turn).
- Linux and Windows CI run the e2e spec for every check it lists; a spec that is skipped or errors fails the job, and a check with no assertion fails the spec run (the spec counts the checks it made and compares them with the list).
- macOS e2e in CI is not possible without a new job and workflow change, which is a separate change and is not part of this PR. The probe is also written as a test that drives a real WKWebView without WebDriver, for a Mac runner. Until a job that runs it exists and passes, the tool stays off on macOS; the runtime probe is a second gate on every platform, on top of CI. The PR says this again in its description so it is not read as a CI pass on macOS.

**What stays manual.** Repeating the spike inside Tauri's child webview on macOS is a hand run on a developer Mac, recorded in the PR with what was observed; it is a check on the design, not the gate.
