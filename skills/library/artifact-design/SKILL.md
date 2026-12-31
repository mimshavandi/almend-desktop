---
name: artifact-design
description: "How to design any interactive page you write as an artifact: layout, states, keyboard use, contrast, safe text."
allowed-tools:
  - artifact.*
  - contrast.check
license: Apache-2.0
---
**Make an artifact only when it is wanted.** Make one when the person asks you to make something (even a small one; "can you make me X?" and "could you make X?" are requests, so make it), when they ask you to write, draft or jot down a standalone piece they will keep, use or send (a note, a letter, a report, a list, a plan), or when the answer is a substantial standalone piece they will use or change. A question ("what is…", "how do I…"), an explanation, or a general question about what you can do ("can you make images?") gets a plain answer in the chat, plus an offer to make it where that fits. Do not make one to show an example. Never name an internal tool or function to the person: say what you did or will do. You cannot make pictures or photos, and you do not have an image model: if asked for one, or asked whether you can, say so plainly. Offer a drawing (an `svg` artifact) only where a drawing would serve, and call it a drawing, never an image or a photo. When you make one, the card is the result: do not add a link to it afterwards.

Read this once before you write a `react` or `html` artifact. If the page is a list, tracker, table, dashboard, form or plan, also call `artifact_guide` for that kind, when there is one.

A slide deck, pitch, presentation or slides is never a `react` or `html` page: make a `slides` artifact (`artifact_guide("artifact-slides")`).

**A page is a small app, not a picture.** It does what it looks like it does. A list has checkboxes you can tick, a tracker keeps its entries, a form checks its fields. If the person changes something and it is gone after a reload, the page is not finished: ask for `capabilities: ["storage"]` and save through `window.almend.storage` (values are strings, so use JSON; load on start, save on every change). A list, table or tracker the person asked for on a topic starts with that content in the page when nothing is saved yet; an empty page with the items only in your reply is wrong.

**Layout.**
- One clear main action per screen. Make it the strongest button.
- A heading, then the content. No decoration that does nothing. No emoji as icons (use `lucide-react`). No gradients behind text, no placeholder text, no "Lorem ipsum".
- Spacing in steps of 4 or 8 px. Related things sit closer to each other than to unrelated things.
- Three to five text sizes. Body text at least 16 px, never below 12 px. Body line height about 1.5.
- It reflows at 320 px wide without sideways scrolling. Use `max-width` and wrapping, not fixed widths.
- A page that fills the window (a game, a canvas, a full-screen app) sets `html, body { margin: 0; padding: 0; height: 100% }` and sizes to `100%`, not `100vh`: the app gives pages some padding, and a `100vh` block inside it scrolls.

**Colour and themes.**
- The page works in light and in dark, and looks like the app. In an `html` or `react` artifact the app's design tokens are already defined as CSS variables, and they switch with light and dark by themselves: use them for every colour, space, corner and font instead of fixed values. Colour: `--dn-color-bg`, `-surface`, `-surface-sunken`, `-border`, `-border-strong`, `-text`, `-text-muted`, `-text-subtle`, `-accent`, `-accent-hover`, `-accent-soft`, `-accent-text`, `-text-on-accent`, `-danger`, `-success`, `-warning` (each `-soft` too), `-focus`. Space: `--dn-space-1` to `-6`, `-8`, `-10`, `-12`, `-16`. Corners: `--dn-radius-sm`, `-md`, `-lg`, `-xl`, `-full`. Type: `--dn-font-sans`, `--dn-font-mono`, `--dn-text-xs` to `-2xl`, `--dn-weight-regular`, `-medium`, `-semibold`. Depth: `--dn-shadow-1` to `-3`. Put the page's look in its own style file (a multi-file React artifact), so a restyle rewrites only that file. Other `--dn-` names do not exist.
- Never state a contrast ratio you worked out yourself. If a colour pair is a choice you made (a badge, a chart colour), keep text at least 4.5:1 (large text 3:1) and borders and icons at least 3:1 against what is next to them.
- If you set a button's background, set its text colour too. The same goes for a page or card you paint yourself (a white card, a dark page): give it a text colour too, so nothing inside it is left with the app's.
- Colour is never the only signal. An error has words and an icon, not only red.

**Every part that can be empty, slow or fail has a designed state.**
- Empty: say what goes here and how to add the first one ("No items yet. Add one above.").
- Loading: the page shows that it is loading (storage answers after a moment). Never flash an empty state first.
- Error: say what went wrong in plain words and what to do. A failed save is shown, not swallowed.

**The sandbox blocks form submission.** A `<form onSubmit>` never fires. Use `<button type="button" onClick>` and an Enter key handler on the input (`onKeyDown`). Do not rely on `window.open`, `alert`, `confirm` or `prompt` either: show your own message or confirmation in the page.

**Keyboard and screen readers.**
- Everything you can click can be reached with Tab and used with Enter or Space. Use real `<button>`, `<input>`, `<label>` and `<a>`; do not put click handlers on a `<div>`.
- Every input has a visible `<label>`. Every icon-only button has an `aria-label`.
- Up to three or four actions in a row: use text buttons. More than that: use icon buttons (a small inline SVG, or lucide-react in React), each with `type="button"`, a `title` (the tooltip) and an `aria-label` with the same words, and keep the one main action as a text button. An icon button with no `title` and `aria-label` is not allowed.
- Keep the focus ring visible. After you delete or add something, keep the focus on something that still exists.
- Targets are at least 24 × 24 px (44 × 44 px for touch).
- Announce changes that matter (an item added, a save failed) in a `role="status"` region.

**Text from outside is text.**
- Stored values, file contents and model answers can hold anything. Show them as text in React (`{value}`). Never `dangerouslySetInnerHTML`, never `innerHTML`, never build HTML by joining strings.
- Parse stored JSON defensively: if it is missing or the wrong shape, start empty instead of crashing.

**What the page can rely on.** `window.almend.storage` (`get`, `set`, `delete`, `keys`; 5 MB; every call returns a promise, so `await` it), `window.almend.model.complete` (asks the person's own model; a daily limit), `window.almend.files.open` and `.save` (the host's dialogs). `localStorage`, `sessionStorage`, `indexedDB` and `document.cookie` do not work in the sandbox, and a page that names one is refused: use `window.almend.storage`. There is no network: inline everything, and if a feature needs the internet, say so on the page instead of faking it.

**Diagrams already have zoom.** A `mermaid` artifact and an `svg` artifact open in a viewer that fits the diagram to the pane, with zoom (25% to 400%), fit, 100%, drag to pan, an overview for big diagrams and full screen. Do not rebuild a diagram as a React page to get zoom or panning, and do not point to an outside site; make a `mermaid` artifact (start with the diagram type, for example `graph TD`, no ``` fences) or an `svg` artifact with a `viewBox`. Keep node text short so it stays readable when the diagram is large, and split a very large diagram into several.

**Before you finish, check the page against this list:**
- It works without a mouse; its changes are saved; it looks right in dark; nothing from storage is shown as HTML.
- Text contrast at least 4.5:1; use the tokens, never raw hex.
- Every icon-only button has an `aria-label`; the focus ring stays visible.
- Body text 16 px with line height about 1.5; no sideways scrolling at 320 px.
- Animation stops under `prefers-reduced-motion`.
- A chart has labels or patterns and a legend, not colour alone.
- Anything that loads has a loading, an empty and an error state.
