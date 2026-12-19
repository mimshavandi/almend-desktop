# Design standard — demios-desktop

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
| Colour roles | `bg, surface, surface-sunken, surface-raised, sidebar, border, border-strong, text, text-muted, text-subtle, text-on-danger, accent, accent-hover, accent-soft, accent-text, local, local-soft, danger(-soft), warning(-soft), success(-soft), focus, code-bg, overlay` | Roles, not hues. Each role has a light and dark value; contrast verified by script (body text ≥ 7:1, secondary ≥ 4.5:1, focus ring ≥ 3:1). |
| Brand | accent `#5658DD` (Demios indigo), local `#24E5AF` family (Demios mint, darkened for light-mode text) | Carried from the Demios palette for continuity. |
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
- **Don't:** stretch, recolour outside these three colours, add shadows or glows, put it on busy photos, or pair it with the old Demios name.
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
- **Titlebar follows the chat column:** the conversation title is centred over the chat column and the model badge ends at its right edge, at every window width (maximized and full screen included) and as the artifact pane opens, closes or resizes. The bar's buttons stay at the window's edges: the sidebar button at the left after the traffic lights, the artifacts button at the right. The title stays centred while it fits beside the badge; a longer one is cut with an ellipsis and moves left, never pushing the badge. Where the sidebar button shares the column (sidebar hidden) the column's left edge gives way to it.
- Sidebar collapsible (`⌘\`). Artifact pane opens when an artifact is created or selected, closes with `Esc` when focus is inside it, and remembers its width.
- **Responsive:** ≥1280 all three panes; 1024–1279 sidebar collapses to icons when the artifact pane is open; <1024 artifact pane becomes a full-width overlay with a back button. Never horizontal scroll. Strings can grow 30 % (translation).

**Languages and right to left.** The app's languages are the seven of the website: English, German, French, Spanish, Italian, Arabic and Persian (`ui/src/i18n.ts`). Text lives in one typed object per language next to the part that shows it, so a missing string is a type error; the first-run tour's is in `ui/src/tour/text/`. The language is the computer's, and a language without text shows English. Arabic and Persian set `dir="rtl"` on the surface that shows their text (the start card, the checklist, a coachmark, a toast), not on the page, so the rest of the app is not mirrored; styles for these surfaces use start and end, not left and right, and an arrow that points at what opens points the way the language reads. Numbers are written in the language's own digits (Arabic-Indic for Arabic, Persian for Persian). A sentence names a control as the app labels it today (`Controls`, in English everywhere): the day a control is translated, its name changes in one place.

## 4. Components

Headless primitives + our tokens; **no styled component library** (no MUI/Chakra/Ant). Primitives: **Kobalte** if the UI is SolidJS, **Radix Primitives** if React (W-shell picks the framework in T-SHELL-01). Icons: **Lucide**, 16 px in UI, 1.5 stroke. Each component below must implement every listed state before it is used on a screen.

| Component | Variants / sizes | Required states | Notes |
|---|---|---|---|
| Button | primary, secondary, ghost, danger; sm 28 / md 32 | default, hover, active, focus-visible, disabled, loading | Verb + noun labels ("Download model"). One primary per view. Never disable a submit to signal errors — validate and explain instead. |
| IconButton | ghost; sm/md | + tooltip on hover/focus | Always an `aria-label`; tooltip shows label + shortcut. Use for secondary actions that repeat on every row (Pause, Resume, Cancel download); a row keeps one text button, its primary action. |
| TextField / TextArea | md | default, focus, invalid (+message), disabled, read-only | Label above, help below; error text replaces help, linked by `aria-describedby`. |
| Composer | — | empty, typing, sending, streaming (Stop), disabled (no model → shows "Connect a model") | `Enter` send, `Shift+Enter` newline, `⌘↑` edit last, attachments chip row, model + skill chips. |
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
| **Tool server row (local)** | Sandboxed, Full access, Needs a choice | A local (stdio) server's row says how it runs: a badge (**Sandboxed**, shield-check; **Full access**, warning, shield-off; **Needs a choice**, warning), a line for what it may use ("Reaches api.example.com and 1 more · Reads 1 folder", "No internet · Reads no folders", "Runs with your full access."), a **N blocked** badge when its proxy refused connections (accessible name "N connections blocked") and **Details** (Runs, Reaches, Reads, Writes, Blocked recently with counts). A server with no choice never starts: error InlineMessage "Choose how ‹name› runs before it can start: in the sandbox, or with your full access." with **Edit server** (opens Edit on the group). Remote rows have none of this. The button was shortened to **Edit server** by the owner, 2026-12-17. |
| **Tool server form: How it runs** | Sandboxed (preselected for a new server), Run without sandbox | Radio group before Command. Sandboxed: Allowed hosts (host:port, one per line), Folders it may read (read-only; **Add folder…** opens the system picker; each has a Remove IconButton naming it), Other programs it starts (disclosure, closed), **Blocked recently** chips with **Add** (fills Allowed hosts, doesn't save), its own folder line. Run without sandbox is never preselected, carries "Runs with your full access", has no second confirmation and shows a warning InlineMessage. A server with no choice has neither radio selected, a "Choose how it runs" field error, and Save is disabled. Validation on Save: sandboxed command must be a full path; hosts are host:port names, not IP addresses. Catalogue servers never offer Run without sandbox. |

### Chat-specific

| Component | States / rules |
|---|---|
| **Message (assistant)** | streaming (caret at end, `aria-busy`), complete, stopped by user ("Stopped" note + Continue), error (inline error + Retry, prompt kept). Footer on hover/focus: Copy · Retry · model badge · tokens/s (local). Markdown with code blocks (language label, Copy). |
| **Message (user)** | sent, editing (inline, `Esc` cancels), failed to send (Retry, text preserved). |
| **Answer progress** (before the first words) | "Thinking…" with the time since the send, the characters of reasoning received so far (when there are any), and, once nothing has arrived for 15 s, "No response for N seconds" (a screen reader hears it every 30 s). It ends when the answer starts; Stop answer stays in the composer. It states only what the stream showed. |
| **Thinking block** | collapsed by default with duration ("Thought for 12 s"); expandable; never mixed into the answer text. |
| **Tool call card** | queued, running (live elapsed), succeeded (collapsed result, expandable), failed (`CapabilityError.user_message` + Retry if retryable / Reconnect if `reconnect_required`). Shows server + tool name + risk badge. |
| **Approval card** (inline, not a modal) | Title says the action in plain words ("Write to `notes/todo.md`"), shows arguments (diff for file writes), risk badge, buttons **Allow once** (primary), **Allow 8 hours** (secondary, hidden for destructive/sensitive), **Deny** (ghost). Keyboard: `⌘↵` allow, `Esc` deny. Never auto-expire into "allow". A chat grant ends after 8 hours, when the tool's risk or approval changes, and when the chat's model or provider changes; on a model or provider change a toast says **Allowed tools were reset because the model changed**. Wording approved by the lead under the owner's delegation, 2026-12-15; the second button was shortened to **Allow 8 hours** by the owner, 2026-12-17. |
| **Artifact card** (in message) | title, type icon, version, "Open" — clicking focuses the artifact pane. |
| **Artifact pane chrome** | loading (render skeleton), ready, runtime error (error bar with first error + "Ask to fix"), blocked network (inline notice + per-artifact toggle). Version switcher: `v3 ▾` list with author (model/you) and time; restoring creates a new version (shown as "v4 — restored from v2"). |
| **Model badge** | `On this device · Qwen3 8B` (local tint) or `Anthropic · Claude Sonnet` (neutral). Fit status on model rows: Ready / Caution / Memory pressure / Won't fit, each with a one-line reason. |
| **Download row** | queued, downloading (one in-progress line: progress bar, size + ETA, then **Pause** and **Cancel download** as IconButtons), paused (**Resume** in place of Pause), verifying, ready, failed (reason + Retry; also a file that doesn't match its checksum). Ready: an **On this device** Badge beside the fit Badge, and in the action column, on one line, the default control and **Remove**. The default control names the task: a model that suits several tasks has one **Set as default** menu (sm secondary, chevron) listing the tasks still to set, a model with one task left has a button **Use for Chat** (accessible name "Use for Chat (Qwen3 8B)"); toast "Now used for Chat". A task already set shows an accent Badge **Default for Chat** instead. Model server rows use the same control; provider model rows use it as a menu named **Default for…** (see ProviderModels in the Design System). Ready rows also have **Remove**, an sm IconButton with a trash icon (tooltip "Remove model"; accessible name names the model and its size): it acts at once with Undo for 10 s (toast "Qwen3 8B removed (5.0 GB)" and an **Undo** on the row, which says "Removed. The file is deleted in a few seconds."), and is disabled with the reason as help text for files Demios may not delete. Downloading, queued and paused rows have **Cancel download**, no confirmation. **In-progress controls are icon-only** (pattern for secondary actions that repeat on every row): Pause, Resume and Cancel are sm IconButtons (28 px, above WCAG 2.2's 24 px) on the same line as the bar and the size, right-aligned so their right edge is the right edge of the row's action column; the tooltip (hover and keyboard focus) says "Pause download", "Resume download" or "Cancel download", and the accessible name adds the model ("Pause download of Qwen3 8B"). The row's one text button is its primary action (**Download model**, **Retry**), top right, aligned across rows. Below about 450 px (200 % zoom) the size and time drop under the bar; the controls stay at the bar's end. The model-card line stays on one line: the address is cut with an ellipsis (full address as its tooltip) and the copy IconButton stays after it. Downloads started from Add a model use the same line. A catalogue model we recommend carries a neutral Badge **Recommended** (thumbs-up icon) after its name, also in Add a model results; it comes from the catalogue's `recommended` flag. A chat pick is per memory size, so a list shows at most one chat model with the chip (the one for this computer), plus the search model. |

## 5. Behaves (states every container must cover)

Keys follow `context.state` from ui-ux-behaves; each maps to a component above.

| Container | loading | empty | ready | error | warning |
|---|---|---|---|---|---|
| Chat list (sidebar) | Skeleton rows | EmptyState "No chats yet" + New chat | list | InlineMessage + Retry | – |
| Pinned projects (sidebar) | Skeleton rows | Hint "Nothing pinned. Pin a project on the Projects page to keep it here." | pinned projects, A–Z; the open one marked "not pinned" | InlineMessage + Retry | – |
| Projects page | Skeleton rows | EmptyState "No projects yet" + New project | Pinned, then Other projects; search, sort | InlineMessage + Retry | "No projects match" + Clear search |
| Project home | – | "No chats yet" line under the message box | message box, chats (Pinned, Recent), summary card | per-field "Couldn't load" in the summary | "Connect a model" in place of Send |
| Conversation | Skeleton messages | Welcome: model status + 3 example prompts (one fills the message box, focus there; Enter sends) | messages | per-message error, prompt kept | "No model connected" banner → Connect |
| Model list | Skeleton | EmptyState "Download a model or add a key" | rows with fit status | InlineMessage per row | Fit = Caution / Memory pressure |
| Artifact pane | render skeleton | – (pane closed) | render | error bar + Ask to fix | network blocked notice |
| MCP servers | Skeleton | EmptyState + Add server | rows with status | Reconnect | risky permissions notice |
| Settings forms | – | – | form | field errors + summary at top on save | unsaved changes guard on leave |
| Settings › Add-ons (only with add-ons; AddonsSettings, AddonConsent) | Skeleton rows | – (no page without add-ons) | rows; an add-on's page with permissions and background jobs | InlineMessage + Retry; why an add-on isn't running | Waiting for you (held calls, "Run it now?"); a new version asks for more |

Destructive actions (delete chat, delete model, remove server): act immediately, show a toast with **Undo** (soft delete for 10 s / trash). A confirmation dialog only when undo is impossible (e.g. deleting a downloaded model file > 1 GB), and it names the object and size.

## 6. Writing

Sentence case; no full stop on labels/buttons/titles; verb + noun buttons ("Add key", never "OK"/"Submit"); user words not system words ("Model", not "inference backend"; "On this device", not "local runtime"); errors say what happened, why if known, and what to do ("Couldn't reach Anthropic. Check your connection, then retry."). Never blame the user. Numbers with units ("4.7 GB", "38 tokens/s").

### Devices page (Settings › Devices; proposed 2026-12-19, for the owner's review)

The Settings tab **Node** becomes **Devices**. It regroups what the Node page shows today into four cards, in this order, each answering one question. No Node behaviour changes: every control, message and state below exists today unless it is marked **new** or belongs to the new cards 1 and 4. The section id stays `node`, so a saved last page and every link to it keep working. Preview: `docs/design/preview.html` (Devices page; use the theme buttons), and as images: ![The Devices page in light](devices-light.png) ![The Devices page in dark](devices-dark.png)

| # | Card | Answers | Content |
|---|---|---|---|
| 1 | **This computer** | What is this computer in my setup? | Its name and a role line: "Paired with ‹Node name›", "Not paired with a Node", or "Your Node" (ADR-0025). **New, later:** the "also acts as your Node" row, drawn as ADR-0025 §10 screens (A) to (F): **Move the Node here** or **Move the Node**, the laptop warning, and the **Keep running when Almend is closed** switch. A computer that does not hold the role shows no switch. The row is built only when ADR-0025's role switch is. |
| 2 | **Your Node** | Is my Node working, and how do I reach it? | Today's Node card: name with the **Online**, **Offline** or **Licence ended** badge, version, licence, **Reached through**, **Who can connect**, **Secrets kept in**, **Relay**, **Phone wake-ups**, the messages (not answering, sync retrying or stopped with **Sync now**, licence stopped with **See Pro**), **Unpair this device** and **Forget this Node**. With no Node: the empty state "No Node paired" and **Pair a Node** (the dialog is unchanged). |
| 3 | **Paired devices** | Which other devices can reach my data? | One row per phone or other computer: icon, name, kind, "Last synced 2 min ago" (today's wording), and a **More for ‹name›** menu with **Remove device**. This computer and the Node are not in the list; they are cards 1 and 2. Empty: "No devices listed." when the Node answers, "The device list shows when your Node answers." when it does not. |
| 4 | **Pair a new device** | How do I add a phone or another computer? | A **Pair a device** button that opens a dialog (below). Today this is a sentence: run `dn node pair` on the Node and open its link on the device. The command stays as the second choice in the dialog. |

Cards 3 and 4 show only when this computer is paired with a Node or is the Node.

**Pair a device (the dialog; the QR code is new).** Two steps, as the check digits already work in `JoinNodeDialog`:

1. **Choose a device:** radio group **Phone** (default) and **Computer**.
   - Phone: a QR code, "Open Almend on your phone, choose Pair a Node, and scan this code." and, under it, **Copy link** and "The code works once and expires in 10 minutes" with the time left. A code that has expired is replaced by "This code expired." and **Show a new code**.
   - Computer: the link as text with **Copy link**, and "On the other computer, open Settings › Devices, choose Pair a Node and paste it." and the command `dn node pair` as a second line for a Node with no app.
2. **Check the numbers:** the 12 check digits in three groups of four, large, with "Check that your phone shows the same numbers." **They match** (primary) and **They don't match**. Nothing is added until the person confirms on the Node side as today; "Pairing stopped. Nothing was shared. Start again with a new code." after a mismatch.

The QR holds the Node's address, its public key and a one-time secret (ADR-0014 §2). It is drawn at 200 px with a quiet zone, always dark on white so it scans in dark mode, with the link as text next to it for a person who cannot scan. A new code needs the Node (or a paired device) to start pairing, which the app does not offer today: **new work in `dn-node` and the shell**, not a change to existing behaviour.

**States** (every card covers loading, empty, ready, error, and warning where there is risk):

| State | Page |
|---|---|
| Loading | Skeleton: four card shapes; no spinner over an area. |
| No Node | Card 1 says "Not paired with a Node"; card 2 shows the empty state; cards 3 and 4 are absent. |
| Ready | The four cards. |
| Node offline | Card 2's badge is **Offline** and a warning says "Your Node isn't answering. Last reached ‹time›. Changes made here are kept and sync when it's back." with **Retry**; card 3 shows the last list it had, marked "Shown from the last time your Node answered"; card 4's button is disabled with the reason beside it (pairing needs the Node). |
| Error | An error message with **Retry** at the top of the card that failed; the other cards stay. |
| Licence ended | As today (card 2): "Licence ended" badge, the stopped-licence message and **See Pro**; card 4's button is disabled, "Pairing is off while the licence has ended." |
| Removing a device, unpairing, forgetting | The existing confirm dialogs, unchanged: "Remove ‹name›?", "Unpair this device?", and the Forget confirmation. |

**Rules**

- Verb plus noun on buttons, sentence case, no full stops on labels; the wording of every existing message is kept as the screens have it. New wording above goes to the owner with this card.
- **Unpair this device** moves from this computer's row in the device list to card 2, next to the Node it undoes. **Remove device** stays on each other device's row, in the menu. Neither is a primary button; destructive actions confirm.
- The Node row and this computer's row are not repeated in card 3, so every device appears once on the page.
- Keyboard: the dialog follows the Dialog component (focus trap, `Esc` closes, focus returns to **Pair a device**). The row menus follow DropdownMenu. Headings are `h2`, one per card, so the page can be read by heading. The QR has `role="img"` and an accessible name "Pairing code for your phone; the same link is shown as text"; the countdown is not announced every second, only at 1 minute and at expiry (polite live region).
- Narrow window: the four cards stack as they do now; the QR stays 200 px; the dialog goes full screen as other medium dialogs do.
- Right to left (ADR-0036, when built): the cards mirror; the QR and the check digits stay left to right.

### Node pairing and activation wording (approved by the project owner on 2026-12-14)

Settings › Node. Button and menu names are written as the screens have them (ADR-0025 §10 "Move the Node here", "Move the Node"; "Unpair this device" and "Forget this Node" as in Settings › Node today). Forget this Node clears this computer only: the Node it was paired with still lists it, so a Node that still runs is left with Unpair this device.

Activating the Node role on a computer that is already paired with a Node (the error under the activation button):

- Paired: "This computer is paired with your Node, ‹name›, so it can't become a second one. Nothing was changed. To make this computer your Node, choose Move the Node here. To start a new Node instead, choose Unpair this device first, or Forget this Node if ‹name› is gone."
- Its pairing record can't be read (stale or damaged; the reason goes to the log, not the screen): "This computer's record of the Node it is paired with can't be read, so it can't tell whether it already belongs to a group. Nothing was changed. Choose Forget this Node to clear the record, then try again. If that Node still runs, remove this computer from its devices first."

The Node screen with such a record shows the Node as "Your Node" with this note: "This computer's record of its Node can't be read. Choose Forget this Node to clear it."

Pairing with a Node on a computer that holds the Node role: "This computer is your Node, so it can't also pair with another Node. Nothing was changed. To make another computer your Node, choose Move the Node."

### Forget and Unpair: keys that may remain (approved by the lead under the owner's delegation on 2026-12-15)

Settings › Node, after Forget this Node or Unpair this device, when the keys this computer kept for the Node's group may still be in the system's password store because the record naming them was damaged (a warning under the "No Node paired" title; it shows once, in the answer to the action):

- "This computer forgot the Node, but some of the keys it kept for it may remain in your system's password store, because their record was damaged. Nothing uses them any more. To remove them, delete the Almend items whose names start with “device/group.” (Keychain Access on a Mac, Credential Manager on Windows)."

On Linux the parenthesis is left out: the Secret Service app differs by desktop and the app can't tell which one is installed.

Delete all my data uses its existing note for keys that could not be removed; it has no new text.

## 7. Accessibility and keyboard

WCAG 2.2 AA. Every control has name/role/state; streaming answers announced politely when complete (not per token); focus moves deliberately (new chat → composer; dialog close → trigger; approval resolved → next item). Axe in E2E must report nothing serious/critical; keyboard walkthrough of the MVP flow before release. Global shortcuts: `⌘N` new chat, `⌘K` search/command palette, `⌘\` sidebar, `⌘,` settings, `⌘.` stop generation, `⌘⇧C` copy last answer. Windows/Linux use `Ctrl`.

## 8. Enforcement

- **Design reference:** maintainers keep a browsable copy of this standard (tokens, components with previews of every state, screenshots) as a shared design artifact. A new screen or component is designed and reviewed there before it's built; this file and `ui/design-tokens` stay the source of truth, and a PR that changes either updates the reference in the same change.

- `ui/design-tokens`: `node scripts/build.mjs --check` in CI (stale files or contrast failure fails the build).
- UI lint (T-DES-02, after W-shell's UI lands): stylelint rule banning raw hex/rgb, px font sizes and non-token spacing in `apps/desktop/ui` and `ui/artifact-sandbox`; `/ui-ux-behaves:audit` ratchet for known anti-patterns (disabled submit, spinner over area, "Are you sure?").
- Review: each screen PR includes light + dark screenshots and a note of which behaves it covers; the lead runs `/ui-ux-behaves:review` on the MVP screens.
