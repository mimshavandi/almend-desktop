---
name: artifact-design
description: "How to design any interactive page you write as an artifact: layout, states, keyboard use, contrast, safe text."
allowed-tools:
  - artifact.*
  - contrast.check
license: Apache-2.0
---
Rules for every `react` or `html` artifact:
- It works like it looks: a list has real checkboxes. Ask for `capabilities: ["storage"]`, load from `window.almend.storage` on start, save (JSON text) on every change. Every storage call returns a promise: `await` it, or you get a Promise, not the value. Never `localStorage`, `sessionStorage`, `indexedDB` or `document.cookie`: they fail in the sandbox and the page is refused.
- A page that fills the window (game, canvas, full-screen app): `html, body { margin: 0; padding: 0; height: 100% }`, and size to `100%`, not `100vh` (a `100vh` block scrolls).
- Show an empty state, a loading state and an error state. A failed save is shown, and the list stays on screen. Announce changes in a `role="status"` region.
- Real `<button>`, `<input>` with a `<label>`, `<a>`. No click handlers on a `<div>`. Targets at least 24 px.
- Look like the app, in light and dark: use the app's variables, which switch by themselves: colour `var(--dn-color-bg)`, `-surface`, `-border`, `-text`, `-text-muted`, `-accent`, `-text-on-accent`, `-danger`; space `var(--dn-space-1)` to `-6`; corners `var(--dn-radius-md)`; font `var(--dn-font-sans)`; sizes `var(--dn-text-sm)` to `-2xl`. No other `--dn-` name exists. Colour is never the only signal.
- `<form onSubmit>` never fires in the sandbox: use `<button type="button" onClick>` and Enter on the input. No `alert`, `confirm` or `prompt`.
- Show stored and model text as text (`{value}`). Never `dangerouslySetInnerHTML` or `innerHTML`. If stored JSON is missing or wrong, start empty.
- No network. Say so on the page if a feature needs it.

Before you finish, check:
- Text contrast at least 4.5:1; use the tokens, never raw hex.
- Every icon-only button has an `aria-label`; the focus ring stays visible.
- Body text 16 px with line height about 1.5; no sideways scrolling at 320 px.
- Animation stops under `prefers-reduced-motion`.
- A chart has labels or patterns and a legend, not colour alone.
- Anything that loads has a loading, an empty and an error state.
