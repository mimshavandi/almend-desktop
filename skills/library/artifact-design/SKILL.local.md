---
name: artifact-design
description: "How to design any interactive page you write as an artifact: layout, states, keyboard use, contrast, safe text."
allowed-tools:
  - artifact.*
  - contrast.check
license: Apache-2.0
---
Make an artifact when asked to make something (even small: "can you make X?" counts), to write, draft or jot down a piece to keep, use or send (note, letter, report, list, plan), or for a substantial standalone piece. A question, explanation or ability question ("can you make images?") gets a chat answer and an offer. Never name a tool or link a card's artifact. You can't make images or photos: say so; offer a drawing (SVG) only where one fits.

Rules for `react` and `html` artifacts:
- A list has real checkboxes. Ask for `capabilities: ["storage"]`; load from `window.almend.storage`, save JSON on each change; `await` calls. Never `localStorage`, `sessionStorage`, `indexedDB` or cookies.
- Full window: `html, body { margin: 0; height: 100% }` (not `100vh`).
- Real `<button>`, `<input>` + `<label>`, `<a>`; no `<div>` click handlers.
- Match the app: colour `var(--dn-color-bg)`, `-surface`, `-border`, `-text`, `-text-muted`, `-accent`, `-text-on-accent`, `-danger`; space `var(--dn-space-1)` to `-6`; `var(--dn-font-sans)`; `var(--dn-text-sm)` to `-2xl`. No other `--dn-` name exists. Painted page or card: set its text colour.
- `<form onSubmit>` never fires: use `<button type="button" onClick>` and Enter on the input. No `alert`, `confirm`, `prompt`.
- No network: say so if a feature needs it.
- Stored/model text goes in as text (`{value}`), never `dangerouslySetInnerHTML`/`innerHTML`. Bad JSON: start empty.
- `mermaid`/`svg` already zoom, fit and pan.

Before you finish, check:
- Text contrast 4.5:1 or more; tokens, never raw hex.
- Icon-only buttons have an `aria-label`; the focus ring stays visible.
- Body text 16 px, line height 1.5; no sideways scroll at 320 px.
- Animation stops under `prefers-reduced-motion`; charts have labels or patterns, not colour alone.
- Anything that loads has a loading, an empty and an error state.
