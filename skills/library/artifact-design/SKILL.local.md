---
name: artifact-design
description: "How to design any interactive page you write as an artifact: layout, states, keyboard use, contrast, safe text."
allowed-tools:
  - artifact.*
  - contrast.check
license: Apache-2.0
---
Make an artifact only when asked to make something, or for a substantial standalone piece. A question about what you can do gets an answer and an offer. Never name a tool or link a card's artifact.

Rules for every `react` or `html` artifact:
- It works like it looks: a list has real checkboxes. Ask for `capabilities: ["storage"]`, load from `window.almend.storage` on start, save JSON text on every change; every call returns a promise: `await` it. Never `localStorage`, `sessionStorage`, `indexedDB` or `document.cookie`: the page is refused.
- A full-window page: `html, body { margin: 0; padding: 0; height: 100% }`; size to `100%`, not `100vh`.
- Show a failed save; the list stays. Announce changes in `role="status"`.
- Real `<button>`, `<input>` with a `<label>`, `<a>`; no click handlers on a `<div>`. Targets at least 24 px.
- Look like the app in light and dark: colour `var(--dn-color-bg)`, `-surface`, `-border`, `-text`, `-text-muted`, `-accent`, `-text-on-accent`, `-danger`; space `var(--dn-space-1)` to `-6`; `var(--dn-radius-md)`; `var(--dn-font-sans)`; `var(--dn-text-sm)` to `-2xl`. No other `--dn-` name exists. Colour is never the only signal.
- `<form onSubmit>` never fires here: use `<button type="button" onClick>` and Enter on the input. No `alert`, `confirm`, `prompt`.
- Show stored and model text as text (`{value}`), never `dangerouslySetInnerHTML` or `innerHTML`. Missing or wrong stored JSON: start empty.

Before you finish, check:
- Text contrast at least 4.5:1; use the tokens, never raw hex.
- Every icon-only button has an `aria-label`; the focus ring stays visible.
- Body text 16 px with line height about 1.5; no sideways scrolling at 320 px.
- Animation stops under `prefers-reduced-motion`.
- A chart has labels or patterns and a legend, not colour alone.
- Anything that loads has a loading, an empty and an error state.
