---
name: artifact-design
description: "How to design any interactive page you write as an artifact: layout, states, keyboard use, contrast, safe text."
allowed-tools: []
license: Apache-2.0
---
Rules for every `react` or `html` artifact:
- It works like it looks: a list has real checkboxes. Ask for `capabilities: ["storage"]`, load from `window.almend.storage` on start, save (JSON text) on every change. Every storage call returns a promise: `await` it, or you get a Promise, not the value. Never `localStorage`, `sessionStorage`, `indexedDB` or `document.cookie`: they fail in the sandbox and the page is refused.
- Show an empty state, a loading state and an error state. A failed save is shown, and the list stays on screen. Announce changes in a `role="status"` region.
- Real `<button>`, `<input>` with a `<label>`, `<a>`. No click handlers on a `<div>`. Icon-only buttons get an `aria-label`. Targets at least 24 px.
- Light and dark: `color-scheme: light dark`, system colours (`Canvas`, `CanvasText`) for text and backgrounds; no `var(--dn-…)` tokens (they don't exist in artifacts). Colour is never the only signal.
- `<form onSubmit>` never fires in the sandbox: use `<button type="button" onClick>` and Enter on the input. No `alert`, `confirm` or `prompt`.
- Body text 16 px or more. It reflows at 320 px wide.
- Show stored and model text as text (`{value}`). Never `dangerouslySetInnerHTML` or `innerHTML`. If stored JSON is missing or wrong, start empty.
- No network. Say so on the page if a feature needs it.
