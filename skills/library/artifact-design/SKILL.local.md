---
name: artifact-design
description: "How to design any interactive page you write as an artifact: layout, states, keyboard use, contrast, safe text."
allowed-tools:
  - artifact.*
  - contrast.check
license: Apache-2.0
---
Make an artifact when asked to, even a small one ("can you make X?" is a request), or for a substantial standalone piece. A general ability question ("can you make images?") gets an answer and an offer. Never name a tool or link a card's artifact. You can't make an image or a photo: say so; offer a drawing (SVG) only where one fits.

Rules for every `react` or `html` artifact:
- A list has real checkboxes. Ask for `capabilities: ["storage"]`; load from `window.almend.storage`, save JSON on every change; calls return promises: `await`. Never `localStorage`, `sessionStorage`, `indexedDB`, `document.cookie`.
- Full-window page: `html, body { margin: 0; height: 100% }`, `100%` not `100vh`.
- Show a failed save; the list stays.
- Real `<button>`, `<input>` with `<label>`, `<a>`; no `<div>` click handlers.
- Match the app: colour `var(--dn-color-bg)`, `-surface`, `-border`, `-text`, `-text-muted`, `-accent`, `-text-on-accent`, `-danger`; space `var(--dn-space-1)` to `-6`; `var(--dn-font-sans)`; `var(--dn-text-sm)` to `-2xl`. No other `--dn-` name exists. Colour is never the only signal.
- `<form onSubmit>` never fires here: use `<button type="button" onClick>` and Enter on the input. No `alert`, `confirm`, `prompt`.
- No network: say so if a feature needs it.
- Show stored and model text as text (`{value}`), never `dangerouslySetInnerHTML` or `innerHTML`.
- `mermaid` and `svg` have zoom, fit and pan built in: don't rebuild them.

Before you finish, check:
- Text contrast at least 4.5:1; use the tokens, never raw hex.
- Every icon-only button has an `aria-label`; the focus ring stays visible.
- Body text 16 px with line height about 1.5; no sideways scrolling at 320 px.
- Animation stops under `prefers-reduced-motion`.
- A chart has labels or patterns and a legend, not colour alone.
- Anything that loads has a loading, an empty and an error state.
