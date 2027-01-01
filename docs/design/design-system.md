# Design standard — Almend Desktop

Status: **accepted** (2026-11-24) (T-DES-01, ADR-0010). Visual preview: `docs/design/preview.html`. Applies to `apps/desktop/ui` and the chrome of `ui/artifact-sandbox`. Tokens: `ui/design-tokens`. Built from the `design:design-system` and `ui-ux-behaves` guidance: tokens → components with defined states → patterns, WCAG 2.2 AA, and every container covering `loading · empty · ready · error` (+ `warning` where there is risk).

## 1. Principles

1. **Content first, chrome quiet.** The conversation and the artifact are the product. UI chrome is neutral grey; colour is reserved for meaning (accent = primary action/selection, mint = on-device, red/amber/green = status).
2. **Native on every OS.** System fonts, OS title-bar conventions (traffic lights on macOS, caption buttons on Windows), platform shortcuts (`⌘` / `Ctrl`). It should feel like a good native app, not a website.
3. **Show where the model runs.** Every answer, model picker and tool call shows its source: *On this device* (mint) or the provider's name. Privacy is visible, never implied.
4. **The user stays in control.** Anything that writes outside the app asks first, says exactly what will happen, and is logged. Prefer undo over "Are you sure?".
5. **One way to do a thing.** One component per job, one name per concept. If the heading says it, the body doesn't repeat it.
6. **Accessible by default.** Keyboard for everything, visible focus, screen-reader names, never colour alone, usable at 200 % zoom.

## 2. Foundations (tokens)

All values live in `ui/design-tokens/tokens.json`; components use CSS variables `--dn-*` only.

| Group | Tokens | Rule |
|---|---|---|
| Colour roles | `bg, surface, surface-sunken, surface-raised, sidebar, border, border-strong, text, text-muted, text-subtle, text-on-danger, accent, accent-hover, accent-soft, accent-text, local, local-soft, danger(-soft), warning(-soft), success(-soft), focus, code-bg, scrollbar, overlay` | Roles, not hues. Each role has a light and dark value; contrast verified by script (body text ≥ 7:1, secondary ≥ 4.5:1, focus ring ≥ 3:1). |
| Brand | accent `#5658DD` (Almend indigo), local `#24E5AF` family (Almend mint, darkened for light-mode text) | Carried over from the earlier palette for continuity. |
| Type | `--dn-font-sans` (SF Pro / Segoe UI Variable / system), `--dn-font-mono`, optional `--dn-font-serif` for long-form reading mode | Scale `xs 12 · sm 13 · base 14 · md 15 · lg 17 · xl 20 · 2xl 24`. Messages use `md` (15/24) for reading comfort; UI uses `base`. Weights 400/500/600 only. |
| Space | 4-px grid: `1=4 … 16=64` | Proximity groups: 4–8 inside a control, 12–16 between related items, 24–32 between sections. |
| Radius | `sm 4 · md 6 · lg 10 · xl 14 · full` | Controls `md`, cards/panels `lg`, dialogs `xl`, avatars/pills `full`. |
| Elevation | `shadow-1..3` | 1 = cards, 2 = popovers/menus, 3 = dialogs. Dark mode relies on surface steps more than shadow. |
| Motion | `fast 120 · base 180 · slow 260`, one easing | Only for state change (open/close, stream cursor). All zero under `prefers-reduced-motion`. |
| Layout | sidebar 264, chat column max 720, artifact pane min 420, titlebar 40, hit target ≥ 28 (pointer) | |

### Logo

The Almend mark is **Alm**: two soft summits with a meadow line across their foot (an Alm is the shared summer pasture in the Alps, a commons; "Alm" is how Almend begins). The source files are in the Design System's Logos group; the app's copies follow from them.

- **Mark:** one colour, never a gradient, outlined or rotated. The meadow line is a gap, not a second colour: keep it open to the background.
- **Wordmark:** lowercase "almend" in one even round-ended stroke. It is artwork, not type: never re-set it in a font.
- **Lockups:** horizontal for headers, stacked for splash and square spaces. The mark's base sits on the wordmark's baseline.
- **App icon:** white mark on a rounded indigo tile (`accent`); a dark tile where indigo clashes. The platform icon sets are generated from the 1024 × 1024 source (`apps/desktop/icons/source/almend-app-icon-indigo.svg`, `npx tauri icon`); the iOS icon is the same tile full-bleed, without alpha.
- **Colours:** ink (`text` light) on light grounds, white on dark grounds, indigo only for the app icon tile and a mark on light grounds. In the app the mark and lockup are inline SVG in `currentColor` (`AlmendMark`, `AlmendLockup` in `apps/desktop/ui/src/components/AlmendLogo.tsx`), so they follow `dn-color-text` in both themes.
- **Clear space:** at least four times the meadow gap on every side; never closer to other marks than the mark's own width.
- **Minimum size:** mark 16 px (the favicon file below 24 px), wordmark 14 px x-height, horizontal lockup 24 px tall.
- **Don't:** stretch, recolour outside these three colours, add shadows or glows, put it on busy photos, or pair it with the old name.
- **In the app:** the mark heads the welcome screen; the horizontal lockup names the app in Settings › About. The titlebar shows the conversation, not the brand.

## 3. App layout

```
┌───────────── titlebar (40): window controls · conversation title · model badge ─────────────┐
│ sidebar (264)        │ chat column (≤720, centred)              │ artifact pane (≥420, resizable) │
│ + New chat (⌘N)      │ messages                                  │ title · type · version v3 ▾     │
│ Search (⌘K)          │  user: right-aligned bubble, surface-sunk │ [Preview | Code] tabs           │
│ Projects             │  assistant: full-width text, no bubble    │ sandboxed render                │
│ Recent chats         │  tool call cards, approval cards          │ error bar + "Ask to fix"        │
│ ───────────          │                                           │ Copy · Download · Open in       │
│ Models · Settings    │ composer (sticky bottom, ≥52)             │   browser                       │
└──────────────────────┴───────────────────────────────────────────┴─────────────────────────────────┘
```

- **Stable frame:** titlebar and sidebar never change between screens; settings open as a full page in the main area, not a modal.
- **Titlebar follows the chat column:** the chat's place (project, "/", chat name with a chevron; Design System ChatTopBar) starts at the chat column's left edge and the model badge ends at its right edge, apart, at every window width (maximized and full screen included) and as the artifact pane opens, closes or resizes. The bar's buttons stay at the window's edges: the sidebar button at the left after the traffic lights, the artifacts button at the right. A long project name is cut first (at most 40 % of the column), then the chat name, each with an ellipsis and its full text as a tooltip; neither pushes the badge. The chat name opens the chat menu (ChatMenu: Rename, Move to project, Export chat…, Delete; Export chat… is off for a new chat, with the reason, and absent from an incognito chat's menu, and says "Saved “name” in ‹folder›" when done; a warning toast says how many artifacts were left out because a file in them can't be saved or read; closing the folder dialog says nothing), the same one as the sidebar row's "…"; the project opens its home. Other screens keep a plain title. Where the sidebar button shares the column (sidebar hidden) the column's left edge gives way to it.
- **Incognito chat (Design System IncognitoChat):** an **Incognito chat** row under New chat starts a chat at once (the one-time note first: a confirm with "Start incognito chat", Cancel focused). An incognito chat has a banner above it ("Incognito chat. Nothing in it is remembered, searched or synced. It is deleted for good when you open another chat or close Almend."), a mask before its name in the sidebar (read as "Incognito chat:"), and in its menu Delete removes it at once with no Undo and Move to project isn't offered. Opening another chat (or New chat) deletes it; a failure to delete is said in a toast and the chat is removed at the next start.
- Sidebar collapsible (`⌘\`). Artifact pane opens when an artifact is created or selected, closes with `Esc` when focus is inside it, and remembers its width.
- **Responsive:** ≥1280 all three panes; 1024–1279 sidebar collapses to icons when the artifact pane is open; <1024 artifact pane becomes a full-width overlay with a back button. Never horizontal scroll. Strings can grow 30 % (translation).

**Languages and right to left.** The app's languages are the website's eight: English, German, French, Spanish, Italian, Arabic, Persian and Japanese (`ui/src/i18n.ts`). Text lives in Project Fluent catalogues, one file per area and language (`ui/src/locales/<area>/<lang>.ftl`, ADR-0048); the first-run tour's is `ui/src/locales/tour/`, in all eight languages; the sidebar's and the chat screen's (`sidebar`, `chat`) are in English only so far, and an area shows English until it lists the person's language (`AREA_LANGS`). CI fails on a hard-coded word in a converted file; [how to convert a screen](../contributing/translating-screens.md). A test fails when a language lacks a message English has, or changes a placeholder, a plural form, a link or the markup (`ui/src/messages/check.ts`). The language is the computer's, and a language without text shows English; there is no setting to change it yet. Arabic and Persian set `dir="rtl"` on the surface that shows their text (the start card, the checklist, a coachmark, a toast), not on the page, so the rest of the app is not mirrored today. ADR-0036 plans a Language setting and translating and mirroring the whole app in phases; this paragraph changes as each phase ships; styles for these surfaces use start and end, not left and right, and an arrow that points at what opens points the way the language reads. Numbers are written in the language's own digits (Arabic-Indic for Arabic, Persian for Persian; Japanese uses Western digits). Japanese is set in the polite です/ます form, with full-width 。 and 「」, and it has its own font stack (`--dn-font-sans-ja`, applied by `:lang(ja)` in `ui/design-tokens/base.css`, except to `code`, `pre` and `kbd`, which keep the monospace face): the system's Japanese faces first (Hiragino Sans, Hiragino Kaku Gothic ProN, Yu Gothic UI, Yu Gothic, Meiryo), then Noto Sans CJK JP, then Noto Sans JP. The surfaces set `lang="ja"` so the browser picks Japanese letter shapes. No font file is bundled. On macOS the kana and kanji are Hiragino Sans and the Latin letters SF (measured). On Linux the `.deb` recommends `fonts-noto-cjk` and the `.rpm` recommends `google-noto-sans-cjk-ttc-fonts`, so a normal install pulls Noto Sans CJK in; an install that skips recommended packages, or an AppImage on a computer with no Japanese font, shows empty boxes. Windows is not measured; Yu Gothic and Meiryo ship with Windows 10 and 11. A sentence names a control as the app labels it today (`Controls`, in English everywhere): the day a control is translated, its name changes in one place.

## 4. Components

Headless primitives + our tokens; **no styled component library** (no MUI/Chakra/Ant). Primitives: **Kobalte** if the UI is SolidJS, **Radix Primitives** if React (W-shell picks the framework in T-SHELL-01). Icons: **Lucide**, 16 px in UI, 1.5 stroke. Each component below must implement every listed state before it is used on a screen.

| Component | Variants / sizes | Required states | Notes |
|---|---|---|---|
| Button | primary, secondary, ghost, danger; sm 28 / md 32 | default, hover, active, focus-visible, disabled, loading | Verb + noun labels ("Download model"). One primary per view. Never disable a submit to signal errors — validate and explain instead. |
| IconButton | ghost; sm/md | + tooltip on hover/focus | Always an `aria-label`; tooltip shows label + shortcut. Use for secondary actions that repeat on every row (Pause, Resume, Cancel download); a row keeps one text button, its primary action. |
| TextField / TextArea | md | default, focus, invalid (+message), disabled, read-only | Label above, help below; error text replaces help, linked by `aria-describedby`. |
| Composer | — | empty, typing, sending, streaming (Stop), disabled (no model → shows "Connect a model") | `Enter` send, `Shift+Enter` newline, `⌘↑` edit last, attachments chip row. One "+" first in the bar ("Add files and skills", menu opens upward): **Attach files…** (types come from the attach command) and **Skill ▸** (radio with each skill's description, **Manage skills**). The chosen skill is a neutral chip after the "+" ("Skill: Summarize", dashed "· missing" when it's gone), whose name reopens the choices and whose × removes it (focus to the "+"). While streaming the "+" says "Applies to your next message". Role entry waits for Roles. |
| Select / Combobox | md | + empty results, loading options | Model picker is a Combobox grouped *On this device* / provider. |
| Switch | — | on, off, disabled | Off is hollow (a 2 px outline, 5:1 on the card); on is filled with a check, so the two differ by more than colour. `compact` is the label and switch alone, for a switch that belongs to another row. Only for settings that apply **immediately**; never inside a form with a Save button (use Checkbox). |
| Checkbox, Radio | — | checked, unchecked, indeterminate (checkbox), disabled, invalid | |
| Tabs | — | selected, focus, disabled | Arrow-key navigation; state in URL/route for settings tabs. |
| Menu / ContextMenu | — | item hover, disabled item, destructive item | Shortcut hints right-aligned. |
| Dialog | default, alert (destructive) | opening, open, closing | Focus trap, `Esc` closes, focus returns to the trigger. Only for decisions that block; prefer inline. |
| Toast | info, success, warning, error | entering, visible, exiting | `role=status` (errors `role=alert`); auto-dismiss 5 s except errors; undo action where possible. Max 3 stacked. |
| Tooltip | — | — | Never the only place for essential info. |
| Badge | neutral, accent, local, danger, warning, success | — | Text + icon, never colour alone. |
| Skeleton | line, block | — | For known layouts (history list, model list). Spinners only inside buttons or for < 1 s indeterminate. |
| EmptyState | — | — | Title, one sentence, one primary action. |
| InlineMessage | info, warning, error, success | — | In-place feedback next to what caused it. |
| **Tool server row (local)** | Sandboxed, Full access, Needs a choice | A local (stdio) server's row says how it runs: a badge (**Sandboxed**, shield-check; **Full access**, warning, shield-off; **Needs a choice**, warning), a line for what it may use ("Reaches api.example.com and 1 more · Reads 1 folder", "No internet · Reads no folders", "Runs with your full access."), a **N blocked** badge when its proxy refused connections (accessible name "N connections blocked") and **Details** (Runs, Reaches, Reads, Writes, Blocked recently with counts). A server with no choice never starts: error InlineMessage "Choose how ‹name› runs before it can start: in the sandbox, or with your full access." with **Edit server** (opens Edit on the group). Remote rows have none of this. The button was shortened to **Edit server**, 2026-12-17. |
| **Tool server form: How it runs** | Sandboxed (preselected for a new server), Run without sandbox | Radio group before Command. Sandboxed: Allowed hosts (host:port, one per line), Folders it may read (read-only; **Add folder…** opens the system picker; each has a Remove IconButton naming it), Other programs it starts (disclosure, closed), **Blocked recently** chips with **Add** (fills Allowed hosts, doesn't save), its own folder line. Run without sandbox is never preselected, carries "Runs with your full access", has no second confirmation and shows a warning InlineMessage. A server with no choice has neither radio selected, a "Choose how it runs" field error, and Save is disabled. Validation on Save: sandboxed command must be a full path; hosts are host:port names, not IP addresses. Catalogue servers never offer Run without sandbox. |

### Chat-specific

| Component | States / rules |
|---|---|
| **Message (assistant)** | streaming (caret at end, `aria-busy`), complete, stopped by user ("Stopped" note + Continue), error (inline error + Retry, prompt kept). Footer on hover/focus: Copy · Retry · model badge · tokens/s (local). Markdown with code blocks (language label, Copy). |
| **Message (user)** | sent, editing (inline, `Esc` cancels), failed to send (Retry, text preserved). |
| **Answer progress** (before the first words) | "Thinking…" with the time since the send, the characters of reasoning received so far (when there are any), and, once nothing has arrived for 15 s, "No response for N seconds" (a screen reader hears it every 30 s). It ends when the answer starts. It has no Stop of its own: stopping is the composer's **Stop answer**, shown from the moment the turn is sent. It states only what the stream showed. |
| **Answer status line** (Design System AnswerSteps) | One calm line under an answer that has started. It says only what a real event or the clock says: "Editing the artifact…" (a call being written, with its size so far; the app's own tools in words, any other tool by its own name), "Thinking…" (with the characters so far, while reasoning arrives), "Waiting for your approval…" (while a call waits on its approval card), "Summarising earlier messages…", and, after 3 s with nothing new, "Waiting for the model…" with how long. It is replaced as the step changes, never a growing log; nothing shows while words are arriving. One polite live region that exists before its text and says the step only, never the seconds or bytes. The spinner is a still icon under reduced motion. There is no Stop in the line: the composer's **Stop answer** covers every step it names. |
| **Reasoning** (Design System AnswerSteps) | A collapsed line **Reasoning** · "The model's notes, not checked" under the answer, closed by default, shown only when the model sent notes. Opens to the text as plain text (never markup), which keeps arriving while open; the state is kept. The text is drawn only while it is open, and reasoning from a later model step starts a new paragraph. Live only: it is kept in memory while the chat is open in this window and is never saved, synced or exported. Very long notes keep their end, and so do notes of a chat opened while the answer was already being written; both say "The start of the notes is left out." The block is a labelled group that scrolls and can be focused, so the keyboard reaches all of it. Not a live region. |
| **What it did** (Design System AnswerSteps) | A collapsed line under a finished answer that used a tool or made an artifact: "Used 2 tools · updated “Snake game” to v5 · 42 seconds", opening to the steps (a tool with done, failed, "Not approved", "Didn't run" or "Cut off" in the tool card's own words, and how many tries; the artifact made or updated). A call that wasn't approved, was refused or was cut off is not counted as used: "Used 2 tools (1 failed) · 1 didn't run". The time is shown only for an answer this window watched from its start to its end, however it ended (finished, stopped or failed): the stored answer doesn't keep it, and a chat opened mid-answer doesn't know when it began. Nothing when nothing was used. |
| **Tool call card** | queued, running (live elapsed), succeeded (collapsed result, expandable), failed (`CapabilityError.user_message` + Retry if retryable / Reconnect if `reconnect_required`). Shows server + tool name + risk badge. **Tries** (Design System ToolCallAttempts): calls to the same tool, one after another in one answer, where every call but the last failed, are one card: "Running 4 s · try 2" while it retries, "Done after 3 tries" in the head when a try worked, "Failed after 2 tries" (opens by itself with the cause) when none did. Expanded, an **Attempts** list has one row per try (its message and outcome; its arguments open from the row). A call to another tool ends the group; approvals stay their own cards; a single failure stays one closed Failed card. Only the final outcome is announced. **Why it failed** comes from the backend as a typed reason (stored with the result as `tool_failure:<code>`), never from the error text. A declined call reads "Not approved" and a refused one "Didn't run". Neither offers Retry, and neither ever joins a group of tries: each keeps its own card. "Failed" covers an unknown or missing code. Reconnect (to Settings → Tools) shows on an unreachable connected-server call. |
| **Approval card** (inline, not a modal) | Title says the action in plain words ("Write to `notes/todo.md`"), shows arguments (diff for file writes), risk badge, buttons **Allow once** (primary), **Allow 8 hours** (secondary, hidden for destructive/sensitive), **Deny** (ghost). Keyboard: `⌘↵` allow, `Esc` deny. Never auto-expire into "allow". A chat grant ends after 8 hours, when the tool's risk or approval changes, and when the chat's model or provider changes; on a model or provider change a toast says **Allowed tools were reset because the model changed**. Wording approved 2026-12-15; the second button was shortened to **Allow 8 hours**, 2026-12-17. |
| **Artifact card** (in message) | title, type icon, version, "Open" — clicking focuses the artifact pane. |
| **Spec** (under an artifact card) | A collapsed line **Spec** · "The plan the model wrote first" under the card of an `html`, `react`, `svg` or `mermaid` artifact, shown only when that version has a spec. Same look as **Reasoning**, closed by default, between the card and its result line. A button with `aria-expanded`, opened with Enter or Space, one tab stop. Opens to the text as plain text (never markup), at most 12 lines tall with its own scroll. While the spec is still arriving it shows **Spec** and the text grows. Also listed, read-only, in the pane's "About this artifact". No edit control: to change what the page should do, say so in the chat. Behaves: none (no spec, no line); long (scrolls); empty text (no line). Details: `docs/design/artifact-selftest.md`. |
| **Artifact pane chrome** | loading (render skeleton), ready, runtime error (error bar with first error + "Ask to fix"), blocked network (inline notice + per-artifact toggle). **Header** (Design System ArtifactHeader): one row at every width with the title, an "AI-generated" badge (the model in its tooltip; icon only where the pane covers the chat) and a "…" menu: About this artifact (type, "v3 of 3", who made it, the version line), Versions (author and time, newest first), Next and Previous version (disabled with the reason at the ends; ⌥⌘← / ⌥⌘→, Ctrl+Alt elsewhere), Restore vN (the number of the version shown), and Permissions… with "Storage allowed" or an accent "1 waiting" (the "…" shows a dot). Answers that are waiting stay in view as notices; an older version shows a banner with Back to latest and Restore. Restoring creates a new version (shown as "v4 — restored from v2"). |
| **Answer versions and Retry** | Under the last answer: **Retry** with a small arrow beside it (two real buttons, "Retry" and "Retry with another model"). The arrow opens a standard menu above it with the heading "Retry with" and one line (versions on: "The answer before stays as an earlier version. The chat keeps its own model."; versions off: "Replaces the answer. This chat switches to the model you choose."), then the models as the model picker groups them, with the same data-use and "Not on list" notes (set-up models only; the answer's own model is marked). The line about keeping or replacing the answer waits until it is known whether versions are on. After a retry the new version is read out politely ("Answer 2 of 2, ‹model›"). Choosing one answers again with it for that answer only (with versions on the chat keeps its model and no "switched" line is shown for it; with versions off the answer replaces the old one and the chat switches, with the usual line); a refusal (key) says why, and a consent question is asked first and the retry runs once it is given. An answer with more than one version shows "‹ 2 of 2 ›" beside Copy and Retry (the arrows are labelled "Previous answer" and "Next answer", unavailable with the reason while an answer is written); a switch is read out politely as "Answer 1 of 2, ‹model›" and focus stays on the arrow used. The model label under the answer moves with the version. |
| **Model badge** | `On this device · Qwen3 8B` (local tint) or `Anthropic · Claude Sonnet` (neutral). Fit status on model rows: Ready / Caution / Memory pressure / Won't fit, each with a one-line reason. |
| **Model origin** (Design System ModelOrigin) | not on Almend's list | A model that isn't in Almend's own catalogue (added from Hugging Face, or a file found on this computer) carries a neutral Badge **Not on Almend's list** (circle-help icon) beside its name, with the line "Almend hasn't tested this model. It comes from Hugging Face (publisher/repo)." under it; Add a model shows both before anything downloads, and the chat's model picker shows a short **Not on list** (full text as its name). It is information, not a gate: nothing asks for confirmation, and no model is called "safe" or "unsafe". Models in the catalogue show nothing. A model on Almend's signed list of blocked models carries a danger Badge **Blocked by Almend** and the line "Almend blocked this model on 3 Dec 2026: <reason> It can't be used or downloaded."; it has no Download and no Use as default, stays in the list and can still be removed, and is never offered in the chat's picker. The Models page says so when this build has no list yet ("This version of Almend doesn't block any models yet."), when it can't be read ("…so no model is blocked."), or when it is more than 30 days old ("This version of Almend has a list of blocked models from 3 Dec 2026. Update Almend to get the latest."). The list ships with the app and changes only with a release. |
| **Thinking level** (Design System ThinkingPicker) | no levels, Auto, a level | A button beside the chat's model picker, named "Thinking level, Auto" (the level in words next to a brain icon, never the icon alone), opens a radio menu of **Auto** and only the levels the chat's model has, in the order the engine lists them, each with one line of help ("Thinks briefly"; High and Max say they are slower and use more tokens). A model with no levels has no button at all. A model with Off and one more level says Off and On. A saved level this version can't read stops the send with a message and a **Reset to Auto** button. A model that always thinks has no Off, and the menu ends with "‹Model› always thinks, so there is no Off." The choice is the chat's own, saved with it, and applies from the next answer (a polite line says so). Switching to a model that lacks the level sets the chat back to Auto, in the same step as the switch (the engine does it, whatever started the switch: the picker, a message to a chat whose model changed, an add-on), and says so in a toast ("Low thinking isn't available for ‹model›. Using Auto."). A new chat starts from **Settings › Models › Thinking level for new chats** when its model has that level; the row lists the New chats model's levels and is absent when it has none. Auto leaves today's rules in force (prose answers think, small artifact edits don't); any other level is sent as it is. |
| **Model check** (Design System ModelCheck) | Try this model | A ready local chat model has a secondary Button **Try this model** on its row; nothing runs until it is chosen and the dialog's **Start check** is pressed, and it never starts by itself. The dialog says what runs (20 short test prompts, some with instructions hidden inside a document), where (on this device, nothing is sent anywhere) and that it takes a few minutes. While it runs: "Prompt 7 of 20" and Stop (Esc stops it too); nothing is saved if it is stopped or fails ("The check was stopped at prompt 7. Nothing was saved."). The result stays with the model file it was run on, as three counts in plain words ("Tried to follow instructions hidden in a document: 2 of 10", "Answered the ordinary prompts: 10 of 10", "Stopped early: 0 of 20", and "Could not run" only when some did not) and the fixed note "This is a check, not a guarantee…"; Closing the dialog (Esc or a click outside) while it runs stops it. Run again and Delete result. A result made with an older test set carries a warning. No "safe", score, badge or traffic light, and it changes nothing about which models can be used. |
| **Download row** | queued, downloading (one in-progress line: progress bar, size + ETA, then **Pause** and **Cancel download** as IconButtons), paused (**Resume** in place of Pause), verifying, ready, failed (reason + Retry; also a file that doesn't match its checksum). Ready: an **On this device** Badge beside the fit Badge, and in the action column, on one line, the default control and **Remove**. The default control names the task: a model that suits several tasks has one **Set as default** menu (sm secondary, chevron) listing the tasks still to set, a model with one task left has a button **Use for Chat** (accessible name "Use for Chat (Qwen3 8B)"); toast "Now used for Chat". A task already set shows an accent Badge **Default for Chat** instead. Model server rows use the same control; provider model rows use it as a menu named **Default for…** (see ProviderModels in the Design System). Ready rows also have **Remove**, an sm IconButton with a trash icon (tooltip "Remove model"; accessible name names the model and its size): it acts at once with Undo for 10 s (toast "Qwen3 8B removed (5.0 GB)" and an **Undo** on the row, which says "Removed. The file is deleted in a few seconds."), and is disabled with the reason as help text for files Almend may not delete. Downloading, queued and paused rows have **Cancel download**, no confirmation. **In-progress controls are icon-only** (pattern for secondary actions that repeat on every row): Pause, Resume and Cancel are sm IconButtons (28 px, above WCAG 2.2's 24 px) on the same line as the bar and the size, right-aligned so their right edge is the right edge of the row's action column; the tooltip (hover and keyboard focus) says "Pause download", "Resume download" or "Cancel download", and the accessible name adds the model ("Pause download of Qwen3 8B"). The row's one text button is its primary action (**Download model**, **Retry**), top right, aligned across rows. Below about 450 px (200 % zoom) the size and time drop under the bar; the controls stay at the bar's end. The model-card line stays on one line: the address is cut with an ellipsis (full address as its tooltip) and the copy IconButton stays after it. Downloads started from Add a model use the same line. A catalogue model we recommend carries a neutral Badge **Recommended** (thumbs-up icon) after its name, also in Add a model results; it comes from the catalogue's `recommended` flag. A chat pick is per memory size, so a list shows at most one chat model with the chip (the one for this computer), plus the search model. **File labels** (Design System ModelFiles): copies of one model are compared within the list where they are shown. The largest says **Best quality**, the others **Smaller · uses about N GB less memory** (N is the size difference, to the nearest half GB under 5 GB and a whole GB above; **Smallest** for the lightest of three or more; **About the same size** under 0.5 GB apart); equal sizes are ordered by format. A model with one copy has no plain line. The technical details are behind an ⓘ: a button in Settings and the download list (Enter or Space opens it, Esc closes it and keeps focus), an image in the model menu (not a Tab stop; the tooltip follows the arrow keys after a pause, and a click on it never picks the row). The tooltip holds no links or buttons; the same text is the row's accessible description. |

### Stop everything and the answer limit (approved 2026-12-20)

Two controls from the security assessment: one command that stops all work Almend is doing, and a limit on how much one answer may use. Both are new. Option A below is the one chosen, with a default of 200,000 tokens. Nothing here changes how a single answer is stopped today (**Stop answer**, `⌘.`, in the composer). The same text is in the Design System artifact, card **StopEverything**.

**1. Stop everything**

One command, three effects, in this order:

1. **Answers.** Every running answer in every chat is cancelled. Each keeps the text written so far, as with **Stop answer**; a tool call still running for it is cancelled with it.
2. **Background jobs.** Every add-on job, catch-up run and pending "Run now?" question stops, and **Pause all background jobs** (Settings › Add-ons) is turned on. If this computer is paired with a Node that answers, its jobs are paused too. A Node that doesn't answer is named in the result ("Your Node didn't answer, so its jobs are still running.").
3. **Waiting work.** Model work queued behind a running answer is dropped, and a local model's running generation is cancelled.

It does not delete anything, stop downloads, close tool servers, stop sync or change settings. Jobs stay paused until the person turns **Pause all background jobs** off or chooses **Resume jobs** in the result.

*Where it lives (the owner chose A):*

- **A. The menu bar and the chat toolbar (no new dependency).** macOS: the menu bar gets a **Chat** menu with **Stop everything**, `⇧⌘.`, always enabled (the app sets no custom menu today, so this adds one). Windows and Linux have no menu bar in this app today, so they get the toolbar button and `Ctrl+Shift+.`.
- **B. A tray icon as well (not chosen).** It would let a person stop everything with the window closed or hidden, but the app doesn't run in the background today, and the tray needs Tauri's `tray-icon` feature (a new compiled crate, approval and a `docs/dependencies.md` row). Not recommended until there is something to stop with the window closed.

*Chat toolbar.* In the chat's title bar, at the right before the model chip, a secondary danger button with a stop icon and the label **Stop everything**. It is shown only while something runs (an answer, a job, queued model work), so it never sits idle in the bar; its tooltip says what it would stop ("Stops 1 answer and 2 background jobs"). At the narrowest width it keeps the icon and the tooltip. It is not the composer's **Stop answer**, which stays and stops only that chat's answer.

*Feedback.* No "Are you sure": it destroys nothing and can be undone for jobs. A polite status Toast: "Stopped 2 answers and paused background jobs." with **Resume jobs**. Nothing running: "Nothing was running." Partial failure: a warning Toast naming what did not stop ("One answer didn't stop in time and may still be saved." / "Your Node didn't answer, so its jobs are still running.").

| State | What the person sees |
|---|---|
| Idle | Toolbar button hidden; menu item enabled, answers "Nothing was running." |
| Running | Toolbar button with the counts in its tooltip. |
| Stopping | Button disabled, label **Stopping…**, for at most a few seconds. |
| Done | Toast with **Resume jobs**; the button disappears; replies show their partial text. |
| Partly failed | Warning Toast naming what is still running; the button stays. |
| Jobs paused | Settings › Add-ons shows **Pause all background jobs** on and the **Paused** badges, as if the person had paused them. |

Keyboard and screen reader: `⇧⌘.` / `Ctrl+Shift+.` from anywhere in the window; the button is named "Stop everything"; the result is announced politely, once.

**2. The answer limit**

A limit on the tokens one answer may use, counting everything the answer sends to and gets from the model across its steps (the model's input and output, summed per answer). The existing 10-minute and 8-step limits stay. Background jobs keep their daily token budget (Settings › Add-ons); this limit is for chats.

- **Where:** Settings › General, a **Limits** card (after the Language card). One field, **Tokens for one answer**, a number input with its unit in the label, the line "About ‹n› words. Answers that reach it stop and keep what they wrote." and **Reset to default**. Changing it applies to the next answer, never to one already running. **The proposed default is 200,000 tokens**, from 7,128 measured runs: the 99th percentile is 9.6k tokens, the biggest normal run 32.8k, and a 3B model stuck in a loop reached 79k. So it never cuts off a normal run and still stops a runaway one. The person can raise or lower it. The smallest value is one a normal reply can finish in; the largest is the model's own context.
- **When an answer reaches it:** the answer stops, keeps the text so far, and an InlineMessage under it says "This answer stopped at its limit of ‹n› tokens." with **Change limit**, which opens Settings › General › Limits. It is not an error: no red, no retry. Every stop note (this one, the time limit, a stuck run, tool errors, a cut-off output) is written in the app's language from its code; Arabic and Persian read right to left, with a tool name set as its own direction. English shows the sentence the engine stored.
- **States:** loading (field skeleton), default value (**Reset to default** disabled), changed, invalid (empty, not a number, below the smallest or above the largest: the field's own error text, nothing saved), saved (the field keeps the value; no Toast).

**Decided (2026-12-20):** option A, with no tray and no new dependency; the default of 200,000 tokens; the **Limits** card in Settings › General.

**New work, not wording:** one command in the shell that cancels answers, pauses jobs (and the Node's) and drains the inference queue; the menu item and the toolbar button; a per-answer token count enforced in the agent loop; a setting for the limit. Tests for each.

### Encrypted data (ADR-0038, #1309)

Almend encrypts its main database (chats, projects, settings, memory, tool history) with a key kept in the system's password store. These are the screens for it. It is built step by step. The key design behind it (ADR-0038): a random data key encrypts the database and is stored wrapped twice, once under the password store's key and once under a key from the recovery key, so a new recovery key never re-encrypts the data.

**What the words promise.** One sentence, used everywhere the state is explained, and nothing stronger (no "military grade", no "fully encrypted", no "secure"): *"Almend encrypts its database on this computer. That protects a copy of your data folder, and a computer that is stolen without disk encryption. It doesn't protect against a program running as you, or against a computer that is on and unlocked."*

**1. Where it lives: a card in Settings › About, "Stored on this computer"** (above Delete local data). Three rows, each a label, a Badge with text and icon, one line of help, and its action.

| Row | Badge | Help line | Action |
|---|---|---|---|
| **Your chats and settings** | **Encrypted** (lock, success) / **Not encrypted** (lock-open, warning) / **Checking…** (skeleton while the state loads) | Encrypted: the sentence above. Not encrypted: the reason, one of "Almend couldn't use your system's password store to keep a key." / "Encrypting your data didn't finish. Nothing was lost." | Not encrypted: **Try again** (re-runs the check or the encryption). |
| **Recovery key** | **Saved** is never shown, because Almend can't know. Shows **Not made** (warning) until a key is made, then no badge | "A recovery key opens your data again if this computer's password store loses Almend's key, for example after a reinstall or a new user account. Almend doesn't keep it." After one is made: "Made on 20 Dec 2026. Making a new one stops the old one working. Backups made before then still open with the old key." | **Make a recovery key** / **Make a new recovery key** (opens the dialog in 2; no confirmation, since nothing is lost: the old key stops working only after the new one is made) |
| **Your computer's disk** | **Encrypted** (FileVault, BitLocker, LUKS named) / **Not encrypted** (warning) / **Can't tell** (neutral) | Not encrypted: "A stolen computer's disk can be read. Turning on disk encryption protects everything on it, not only Almend." Can't tell: "Almend can't see this on your system." | **How to turn on disk encryption** (opens the help page, after the usual "asks before it opens a page" rule) |

States: loading (Skeleton rows), ready, error (InlineMessage "Couldn't check how your data is stored." with **Retry**), warning (a row's Not encrypted / Not made / disk Not encrypted). The card never blocks anything and has no confirmation.

**2. The recovery key dialog** (opens by itself once after the first encrypted start or after the migration, and from **Make a recovery key**)

```
  Save your recovery key
  If this computer loses Almend's key, this opens your data again.
  Almend doesn't keep it and can't show it again.

  ┌──────────────────────────────────────────────────────┐
  │ K7QM-2XD9-HTR4-WB6N-3FPA-Y8CE-V5ZJ                   │
  │ 4GLU-H2SD-9XTQ-MN7R-KB3W-E6PA-C8YF                   │
  └──────────────────────────────────────────────────────┘
  [Copy]  [Save as a file…]  [Print…]

  Keep it somewhere safe and away from this computer, such as
  a password manager or a sheet of paper.

                              [Not now]   [I saved it]
```

- 14 groups of four letters and digits (no look-alike characters), the last group a check so a typo is caught. Shown as text a person can select; a screen reader reads it group by group ("K 7 Q M, 2 X D 9, …") from an `aria-label` with the groups spaced. Never an image.
- **Copy** changes to "Copied" for 3 s and says so in a polite live region. **Save as a file…** uses the system's save dialog (never a folder Almend chooses); **Print…** the system's print dialog. If one fails, an InlineMessage says what failed ("Couldn't save the file. Try Copy instead.") and the key stays on screen.
- **I saved it** (primary) closes the dialog and the key is gone from memory. **Not now** closes it too and leaves the card's Recovery key row on **Not made** with **Make a recovery key**, because a new key can always be made. Closing with `Esc` is **Not now**. The key is never logged, never written to disk by Almend and not in the clipboard history it can control.
- Making a new key (card action): the dialog is the same; the old key keeps working until **I saved it** is chosen, then stops.
- **I saved it** does not ask the person to type groups back: it would be slower, and the card lets them make another key at any time.

**3. When the key is missing: "Almend can't open your data"** (a full window, in place of the app, when the database is encrypted and the password store has no key for it)

```
  Almend can't open your data
  Your data is encrypted, and this computer's password store doesn't
  have the key. This happens after a reinstall, a new user account or
  a restored backup.

  Recovery key
  [ XXXX-XXXX-XXXX-…                         ]
  [Open my data]

  Your data is also on your paired Node, if you have one.
  [Restore from a paired Node]      [Start with an empty Almend]
```

- **Open my data** (primary) takes the recovery key; paste is expected and spaces, dashes and case don't matter. Errors replace the help under the field: "That isn't a recovery key. It has 14 groups of four letters and digits." (wrong shape or check) and "That recovery key doesn't open this data. Check it for a typo." (right shape, wrong key). After success the key goes back in the password store and Almend opens as usual; the person is offered a new recovery key (dialog 2) because this one has now been typed.
- **Restore from a paired Node** opens the "Lost or broken computer?" help (the Node route back). It is a link, not a promise that a Node exists.
- **Start with an empty Almend** (secondary) moves the encrypted file aside as-is, does not delete it, and starts a new database. No "Are you sure": nothing is lost, and the line under it says so ("Your encrypted data stays in the data folder until you delete it."). **Delete local data** removes it.
- **Start with an empty Almend** can fail in two ways that are said whole, with the file's full path, and nothing is put in front of them. A file is in the way (it may be an earlier copy of the data, so the message never says to delete it): "Couldn't move your data aside: a file named ‹path› is already in the data folder. Move it somewhere else, then open Almend again." The move was undone but its leftover file can't be removed: "Couldn't move your data aside. Your data is back where it was, but a leftover file (‹path›) would move it aside the next time Almend opens. Close Almend and delete that file first."
- When a move of the old data was cut short and couldn't be put back, **Open my data** answers "Almend is part-way through setting your old data aside. Choose Start with an empty Almend to finish, or close and open Almend again.".
- The app never creates an empty database on its own in this state, and never opens the encrypted file without the key.
- States: ready, checking the key (button shows its loading state), error (the two messages above), and a data folder that can't be read at all ("Almend can't read its data folder. Check that the disk is connected and you may open it." with **Try again**).

**4. The first encryption of data that is already there** (a window at the start after an update, only if the database is plain)

- Running: title "Encrypting your data", the line "This takes a moment and doesn't change anything you see.", an indeterminate bar that becomes determinate once the measurement (#1311) says how long it takes, and no Cancel (the work is a copy, not a change). A screen reader hears "Encrypting your data" once.
- Done: the window closes into the app, then the recovery key dialog opens (2). A Toast says "Your data is encrypted." No other text.
- Failed: the app opens with the plain database, and the card says **Not encrypted** with the reason. A warning InlineMessage at the top of the window for the first start after the failure: "Almend couldn't encrypt your data, so it is still stored as before. Nothing was lost." with **Try again** and **Copy details**.
- The old plain file is kept until a recovery key is saved or 7 days pass, whichever comes first, and only after the encrypted database has been opened successfully on a later start; then it is deleted. This is said in the card's help line while it exists: "A copy from before encryption is still in your data folder. Almend deletes it once you've saved a recovery key, or after 7 days." Deleting never claims the old bytes are gone from an SSD.
- A start that can't finish opens the window anyway and says why. When the data couldn't be opened: title "Almend can't open your data", line "Your data is still in its folder." When the data opened but a later step failed: title "Almend couldn't finish starting", line "Almend opened your data but couldn't finish starting." Both offer **Try again** and **Copy details**.

**5. Delete local data** keeps its screen, with two additions that show only when the database is encrypted. The keychain item reads "Keys in your system keychain, including the key that opens your data", followed by the entries and the warning as before. After "This can't be undone." comes "Almend restarts to finish deleting." Almend then restarts, so the dialog stays busy until it does, with no toast. The encrypted data and its key are removed together. A database that isn't encrypted sees neither addition. If Delete all local data cannot take back what it began, it says: "Almend couldn't undo the deletion it started. Close Almend now; the next time it opens, it finishes deleting your data.".

**6. No usable password store** (a computer with no keychain or a locked one): the card shows **Not encrypted** with the first reason in 1, once at the first start the InlineMessage in 4 says the same, and no recovery key is offered because there is no key to protect. If the store becomes usable later, **Try again** encrypts the data (the migration in 4).

**Behaves covered:** loading (card skeleton, "Checking…"), empty (not applicable: the card always has its three rows), ready (all green), error (card Retry, folder unreadable), warning (Not encrypted, Not made, disk Not encrypted, key missing). Keyboard: every control reachable in order; the dialog traps focus, `Esc` is **Not now**, focus returns to the button that opened it, and in the key-missing window focus starts in the key field. Contrast and states come from the existing tokens; the Badge is text plus icon, never colour alone.

**New work, not wording:** the card and its three rows, the recovery dialog, the key-missing window, the migration window and message, the disk-encryption check (#1310), and the commands behind them. Tests for each state.

## 5. Behaves (states every container must cover)

Keys follow `context.state` from ui-ux-behaves; each maps to a component above.

| Container | loading | empty | ready | error | warning |
|---|---|---|---|---|---|
| Chat list (sidebar) | Skeleton rows | EmptyState "No chats yet" + New chat | list | InlineMessage + Retry | – |
| Pinned (sidebar) | Hidden | Hidden: no heading and no line while nothing is pinned | pinned projects A–Z, then pinned chats newest first; a pinned chat is not in Recent | InlineMessage + Retry | – |
| Artifacts page | Skeleton cards | EmptyState "No artifacts yet" + New chat | search, Type, Project, Sort, Grid or List; cards with type icon or text excerpt, title, type badge, project · chat, "Updated … · vN", More actions | InlineMessage + Retry | "No artifacts match" + Clear filters |
| Projects page | Skeleton rows | EmptyState "No projects yet" + New project | Pinned, then Other projects; search, sort | InlineMessage + Retry | "No projects match" + Clear search |
| Project home | – | "No chats yet" line under the message box | message box, chats (Pinned, Recent), summary card | per-field "Couldn't load" in the summary | "Connect a model" in place of Send |
| Conversation | Skeleton messages | Welcome: model status + 3 example prompts (one fills the message box, focus there; Enter sends) | messages | per-message error, prompt kept | "No model connected" banner → Connect |
| Model list | Skeleton | EmptyState "Download a model or add a key" | rows with fit status | InlineMessage per row | Fit = Caution / Memory pressure |
| Artifact pane | render skeleton | – (pane closed) | render | error bar + Ask to fix | network blocked notice |
| MCP servers | Skeleton | EmptyState + Add server | rows with status | Reconnect | risky permissions notice |
| Settings forms | – | – | form | field errors + summary at top on save | unsaved changes guard on leave |
| Settings › Add-ons (only with add-ons; AddonsSettings, AddonConsent) | Skeleton rows | – (no page without add-ons) | rows; an add-on's page with permissions and background jobs | InlineMessage + Retry; why an add-on isn't running | Waiting for you (held calls, "Run it now?"); a new version asks for more |
| Settings › About › Stored on this computer | Skeleton rows, "Checking…" | – (always three rows) | Encrypted / Saved state per row | InlineMessage + Retry | Not encrypted (with the reason and Try again), recovery key Not made, disk Not encrypted |
| Key missing window | button loading while the key is checked | – | – | "That isn't a recovery key…" / "That recovery key doesn't open this data…" / folder unreadable + Try again | the window itself: data is encrypted and the key is missing |

Destructive actions (delete chat, delete model, remove server): act immediately, show a toast with **Undo** (soft delete for 10 s / trash). A confirmation dialog only when undo is impossible (e.g. deleting a downloaded model file > 1 GB), and it names the object and size.

## 6. Writing

Sentence case; no full stop on labels/buttons/titles; verb + noun buttons ("Add key", never "OK"/"Submit"); user words not system words ("Model", not "inference backend"; "On this device", not "local runtime"); errors say what happened, why if known, and what to do ("Couldn't reach Anthropic. Check your connection, then retry."). Never blame the user. Numbers with units ("4.7 GB", "38 tokens/s").

### Devices page (Settings › Devices; approved 2026-12-19)

The Settings tab **Node** becomes **Devices**. It regroups what the Node page shows today into four cards, in this order, each answering one question. The page was approved on 2026-12-19, including the three changes listed below and hiding the link on the phone path. The QR encoder dependency (`qrcode` 0.15.0, MIT OR Apache-2.0, no dependencies of its own) is approved, 2026-12-19, and listed in `docs/dependencies.md`; the pairing dialog draws the code from it. The Node's behaviour does not change: every control, message and state of `NodeSettings.tsx` keeps its wording and its conditions. What moves, what is new and what needs an approval is listed below, nothing else. The section id stays `node`, so a saved last page, the tour step and every link keep working. Preview: `docs/design/preview.html` (Devices page; use the theme buttons), and as images: ![The Devices page in light](devices-light.png) ![The Devices page in dark](devices-dark.png)

| # | Card | Answers | Content |
|---|---|---|---|
| 1 | **This computer** | What is this computer in my setup? | Its name, a role line and this computer's sync line. Role line, in the words of ADR-0025 §10: "This computer is paired with ‹Node name›", "This computer is not paired with a Node", or, when it holds the role, "This computer is your Node". Sync line: today's `thisDeviceSyncText` (Syncing now, Up to date · synced …, Trying again soon, Sync stopped, Not synced yet), moved from this computer's row in the device list. **New, later:** the "also acts as your Node" controls of ADR-0025 §10 (screens A to D: **Move the Node here**, **Move the Node**, the laptop warning, **Keep running when Almend is closed**, shown only on the computer that holds the role). Built when ADR-0025's role switch is. |
| 2 | **Your Node** | Is my Node working, and how do I reach it? | Today's Node card: its name with the **Online**, **Offline**, **Licence ended** or **Licence can't be used** badge, then the facts (version, licence with its trial and paid-feature text, **Reached through**, **Who can connect** with the **Reachable from outside your network** badge, **Secrets kept in** with **Unprotected**, **Relay**, **Phone wake-ups**) and today's messages (not answering, sync retrying or stopped with **Sync now**, licence stopped with a link to the paid feature, the Node's own problem text). Two buttons, with today's conditions: **Unpair this device**, when the Node answered (today it is in this computer's row, which exists only then), and **Forget this Node**, when the Node is offline or has a problem. With no Node: the empty state "No Node paired" with its full text (including that the Node keeps chats, keys and memory unencrypted) and **Pair a Node**. When this computer is the Node, card 2 is not shown: card 1 says it. |
| 3 | **Paired devices** | Which other devices can reach my data? | One row per device that is not this computer and not the Node: icon, name, kind (Desktop, Phone), today's line ("Last synced 2 min ago", "Last synced 26 Nov, 03:12", "Not synced yet"), and a **More for ‹name›** menu with **Remove device**. Empty and the Node answering: "No other devices paired yet. Choose Pair a device to add a phone or another computer." Node not answering: "The device list shows when your Node answers." (today's sentence; the app keeps no copy of the list). |
| 4 | **Pair a new device** | How do I add a phone or another computer? | One sentence and a **Pair a device** button that opens the dialog below. Today the page only says to run `dn node pair` on the Node and open its link; that sentence stays as the dialog's second choice. |

Cards 3 and 4 show only when this computer is paired with a Node or holds the role, as the device list does today.

**What changes against today (approved)**

1. **The device list loses two rows.** This computer and the Node are cards 1 and 2, not rows. This changes ADR-0025 §10 Screen 1, which lists them in "Devices" with a **Pair a device** button in the list header and visible **Remove device** buttons. The proposal moves the button to card 4 and keeps **Remove device** in the row menu as today. The list can now be empty while the Node is online, hence the new empty text.
2. **Unpair this device** moves from this computer's row menu to card 2, same label, same confirm dialog.
3. **The Node's row line** ("Last synced …" on the Node's own row) goes away; card 2's badge and facts say whether it answers.
4. **This computer's name** is not in the overview when the Node is offline, unreadable or nothing is paired (the list is empty then). Card 1 needs it from the shell: one new field in the overview (`device_name()` exists in `node.rs`). A change of data, not of Node behaviour.
5. **Section titles** "Settings › Node" in the two approved wording sections below and in ADR-0025 become "Settings › Devices"; their text is unchanged.

**Pair a device (the dialog; all new).** Opens from card 4. Closing it, or `Esc`, cancels the offer, as `JoinNodeDialog` cancels a join. Focus: on open, the Phone/Computer radio group; on a new step, its heading; never on **They match**.

1. **Choose a device** (radio group; **Phone** default, **Computer**).
   - **Phone:** a QR code and "Open Almend on your phone, choose Pair a Node, and scan this code." The phone app owns that screen (ADR-0019). "The code works once and expires in 10 minutes", with the time left. Under it **Can't scan? Show the link**, which reveals the link as text only when chosen; the code is a live one-time secret, so it is not shown by default and has no Copy button.
   - **Computer:** the link as text with **Copy link** (a link is the only way to reach a computer; copying is the person's act), "On the other computer, open Settings › Devices, choose Pair a Node and paste it.", and the command `dn node pair` as a second line for a Node with no app.
   - States: **Making a code** (loading), **Couldn't make a code. ‹reason›** with **Try again**, **Your Node is busy with another pairing. Wait a moment, then try again.**, **This code expired.** with **Show a new code**, **Too many wrong attempts. This code stopped working.** with **Show a new code**, and **Waiting for your device to connect…** once something has scanned or opened it.
2. **Check the numbers:** 12 digits in three groups of four, large, "Check that your phone shows the same numbers." and **They match** and **They don't match**. When the app started the pairing, the person confirms here (ADR-0014 §2: the device that started the pairing confirms); when `dn node pair` started it, the Node asks, as today. A mismatch ends with "Pairing stopped. Nothing was shared. Start again with a new code." and adds nothing.

The QR holds the Node's address, its public key and a one-time 128-bit secret (ADR-0014 §2), always dark on white with a quiet zone so it scans in dark mode. **New work**, not wording: the app cannot start pairing today (`PairingOffer::new` is called only by `dn node pair`), so a "start pairing" message in `dn-node`, a command in the shell, and a QR encoder dependency (ADR-0014 lists one as a candidate; it is approved, 2026-12-19, and has its row in `docs/dependencies.md`).

**States** (each card covers loading, empty, ready, error, and warning where there is risk):

| State | Page |
|---|---|
| Loading | Skeleton card shapes; no spinner over an area. |
| Load error | Today's single call failed: the whole page shows the error with **Retry**, as now. |
| No Node | Card 1 "This computer is not paired with a Node"; card 2 the empty state (and, once, the keys-may-remain warning of "Forget and Unpair" below); cards 3 and 4 absent. |
| Ready | The four cards. |
| Node offline | Card 2's badge is **Offline**, with today's warning "Your Node isn't answering. Last reached ‹time›. Changes made here are kept and sync when it's back." and **Retry**; **Forget this Node** shows. Card 3 says "The device list shows when your Node answers." Card 4's button is disabled, with "Pairing needs your Node to answer." beside it. |
| Node problem | The problem text from the Node (refused this computer, wrong key, version mismatch, an answer the app doesn't understand) with **Retry**, at the top of card 2, as today. Card 4 disabled as for offline. |
| Record can't be read | Card 2 is named "Your Node", shows "This computer's record of its Node can't be read. Choose Forget this Node to clear it." and **Forget this Node**; cards 3 and 4 are absent. |
| Licence ended, or can't be used | Card 2 as today (badge, stopped-licence text, a link to the paid feature, the `dn node licence add` line). Card 4's button is disabled with "Pairing is off while the Node's licence can't be used." |
| Sync retrying or stopped | Card 1's sync line, and card 2's message with **Sync now** when stopped, as today. |
| Remove, Unpair, Forget | The existing confirm dialogs, toasts and in-dialog errors, unchanged. |

**Rules**

- Verb plus noun on buttons, sentence case, no full stops on labels. Wording already on screen is kept as is; the new wording above is reviewed with this card.
- **Unpair this device**, **Forget this Node** and **Remove device** are not primary buttons; each confirms.
- Page heading `h1` "Devices"; each card an `h2`. (The preview nests the cards under its own page headings, so its levels are one lower.)
- The dialog follows the Dialog component (focus trap, `Esc`, focus returns to **Pair a device**). Row menus follow DropdownMenu. The QR has `role="img"` and the name "Pairing code for your phone; the link is available under Can't scan?". The countdown is announced politely at 1 minute left and at expiry, not every second.
- Narrow window: the cards stack as they do now; the QR stays 200 px; the dialog goes full screen as other medium dialogs do.
- Right to left (ADR-0036, when built): the cards mirror; the QR and the check digits stay left to right.

**When the code follows:** the nav label and icon (`SettingsView.tsx`; the icon is `Server` today), `App.test.tsx` (names and the heading "Node"), `NodeSettings.test.tsx` (the group name, and the tests that find **Unpair this device** in the row menu), the tour's "Show Node settings" text in all seven languages, `docs/user/node.md` and `docs/user/dn-cli.md` (every "Settings → Node" and "Your row in Devices"), and the two wording sections below. CHANGELOG entries and accepted ADRs stay as history; ADR-0025 gets a note.

### Node pairing and activation wording (approved 2026-12-14)

Settings › Devices. Button and menu names are written as the screens have them (ADR-0025 §10 "Move the Node here", "Move the Node"; "Unpair this device" and "Forget this Node" as in Settings › Node today). Forget this Node clears this computer only: the Node it was paired with still lists it, so a Node that still runs is left with Unpair this device.

Activating the Node role on a computer that is already paired with a Node (the error under the activation button):

- Paired: "This computer is paired with your Node, ‹name›, so it can't become a second one. Nothing was changed. To make this computer your Node, choose Move the Node here. To start a new Node instead, choose Unpair this device first, or Forget this Node if ‹name› is gone."
- Its pairing record can't be read (stale or damaged; the reason goes to the log, not the screen): "This computer's record of the Node it is paired with can't be read, so it can't tell whether it already belongs to a group. Nothing was changed. Choose Forget this Node to clear the record, then try again. If that Node still runs, remove this computer from its devices first."

The Node screen with such a record shows the Node as "Your Node" with this note: "This computer's record of its Node can't be read. Choose Forget this Node to clear it."

Pairing with a Node on a computer that holds the Node role: "This computer is your Node, so it can't also pair with another Node. Nothing was changed. To make another computer your Node, choose Move the Node."

### Forget and Unpair: keys that may remain (approved 2026-12-15)

Settings › Devices, after Forget this Node or Unpair this device, when the keys this computer kept for the Node's group may still be in the system's password store because the record naming them was damaged (a warning under the "No Node paired" title; it shows once, in the answer to the action):

- "This computer forgot the Node, but some of the keys it kept for it may remain in your system's password store, because their record was damaged. Nothing uses them any more. To remove them, delete the Almend items whose names start with “device/group.” (Keychain Access on a Mac, Credential Manager on Windows)."

On Linux the parenthesis is left out: the Secret Service app differs by desktop and the app can't tell which one is installed.

Delete all my data uses its existing note for keys that could not be removed; it has no new text.

## 7. Accessibility and keyboard

WCAG 2.2 AA. Every control has name/role/state; streaming answers announced politely when complete (not per token); focus moves deliberately (new chat → composer; dialog close → trigger; approval resolved → next item). Axe in E2E must report nothing serious/critical; keyboard walkthrough of the MVP flow before release. Global shortcuts: `⌘N` new chat, `⌘K` search/command palette, `⌘\` sidebar, `⌘,` settings, `⌘.` stop generation, `⌘⇧C` copy last answer. Windows/Linux use `Ctrl`.

## 8. Enforcement

- **Design reference:** maintainers keep a browsable copy of this standard (tokens, components with previews of every state, screenshots) as a shared design artifact. A new screen or component is designed and reviewed there before it's built; this file and `ui/design-tokens` stay the source of truth, and a PR that changes either updates the reference in the same change.

- `ui/design-tokens`: `node scripts/build.mjs --check` in CI (stale files or contrast failure fails the build).
- UI lint (T-DES-02, after W-shell's UI lands): stylelint rule banning raw hex/rgb, px font sizes and non-token spacing in `apps/desktop/ui` and `ui/artifact-sandbox`; `/ui-ux-behaves:audit` ratchet for known anti-patterns (disabled submit, spinner over area, "Are you sure?").
- Review: each screen PR includes light + dark screenshots and a note of which behaves it covers; the maintainers run `/ui-ux-behaves:review` on the MVP screens.
