# Artifact self-test: the model checks its page before handing it over

Design card for #2048. It changes no code. Words in quotes are the exact interface text.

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

- **The details are not muted.** The test frame is the same sandboxed frame, but its errors reach the app through the frame's own error hook before WebKit hides them, so the message and line are kept. (Spike needed on WKWebView; see Questions.)
- **It tests what the person would see**, with the same base stylesheet, tokens and bridge, but the bridge answers every request ("ask the model", storage, files) with a fixed "not available while testing" and the page's permission asks are not shown. A page that waits for a permission is reported `needs` with the capability, not as an error.
- **It is the same code that draws the pane**, in a hidden webview of the kind Windows already uses for artifacts (no capability, token-checked routes). No new sandbox, no network, no new dependency.
- **Types:** `html`, `react`, `svg`, `mermaid` (a diagram that does not parse is an error). `markdown`, `doc`, `sheet` and `slides` are checked when written and have nothing to run: the tool says "nothing to run".
- A test is cheap and not counted against any limit except the loop's own (below).

## The loop inside the turn

- After `artifact_create`, `artifact_rewrite` or `artifact_update` on a page that runs code, the tool result adds: "Not tested yet. Call artifact_test before you say it works."
- The guide tells the model: test, read `errors`, fix with `artifact_update`, test again. **At most 3 fix rounds per artifact in a turn.** A round that leaves the same first error and the same text is not repeated: the loop stops there.
- A test that passes ends the loop. A test that cannot finish (the frame does not start) says so and counts as failed.
- The 3 rounds are inside one model turn. The pane's own repair messages (the "Artifact … reported problems" message the app sends for HTML and Mermaid) are **removed**; React's line-based repair stays as the first try while a page is in view, because it saves only a page that compiles.

## What is claimed, and by whom

The app, not the model, says whether the page was tested. Under the reply, for each artifact the turn changed:

| Result of the last test of the latest version | Line under the reply |
|---|---|
| passed | "Tested: runs without errors." (a check icon) |
| failed after the rounds | "Not working yet: ‹first error, one line›." with **Show details** and **Ask to fix** |
| never tested | "Not tested." |
| nothing to run | no line |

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
- **Size:** a fix that drops more than 60% of the old text is refused with the line counts: "This would remove 140 of 180 lines. A fix changes the part that is wrong; to start over, say so and write a new version."

These refusals follow the existing retry rule: one retry, with the message above.

## Amendment E to ADR-0024 (proposed)

Adds `artifact_test` to the model's tools (§3), a hidden test webview on every platform (the Windows child webview's design, §6), the three-round bound, the app-written status line and the four validator refusals. It changes nothing in the sandbox's isolation: the test frame has the same CSP, no capability, no network and a bridge that answers "not available while testing". Threat model: a page can now run once without anyone looking, so a page that does something only when unwatched (a timer that loads a payload) runs in the same frame as before and gets the same refusals; the report it returns is untrusted text and goes to the model inside the existing ARTIFACT_REPORT block.

## Checks before it ships

1. The Snake game's v1 and v2 (kept as fixtures) are tested: v1 reports its error with a line, v2 is refused by the validator before it is saved.
2. A page that renders but throws in a timer after 1 s is caught.
3. A React page that does not mount, a Mermaid diagram that does not parse and an SVG with no shape each report their own failure.
4. A reply that says "works" with a failed test shows "Not working yet" under it.
5. The same eval cases as the artifact eval run with the tool on and off; the share of pages that run must rise and the share of replies that claim success over a failed test must be 0.

## Questions for the decision

1. **Remove the pane's automatic repair for HTML and Mermaid** (the in-turn loop replaces it)? The card says yes.
2. **3 fix rounds** per artifact per turn: enough, or 2 to match today?
3. **Hidden webview on macOS:** WKWebView may not run a page that is not in a window. The first step is a spike: if it cannot run hidden, the test frame is drawn off-screen at 1×1 px behind the pane. Say if that is acceptable.
4. **Reply under the answer:** is the app-written line wanted on every artifact turn, or only when the test failed or never ran?
