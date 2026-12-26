# ADR-0004: Claude-style artifacts runtime

**Status:** Accepted (owner, 2026-11-30), as amended by [ADR-0024](0024-artifacts-target-architecture.md) · **Date:** 2026-11-24 · **Deciders:** project owner

## Context
Almend artifacts are proprietary JSON (PenDocument, Excalidraw elements) rendered by bespoke editors, keep only the latest snapshot, and have no artifact identity across messages. The user wants them to behave like Claude artifacts: the model writes a self-contained thing, it renders next to the chat, it is versioned, and the model can edit it.

## Decision
- **Artifact** = `{id, conversation_id, type, title, versions[]}`; **version** = `{n, content, created_by: model|user, parent_n, message_id, created_at}`. Stored in SQLite; content as text blob. Append-only: every change is a new version; rollback = new version copying an old one.
- **Types (v1):** `html`, `react` (single-file JSX, bundled in-app with a pinned esbuild-wasm/sucrase + import map of an allow-listed CDN set or vendored libs), `svg`, `mermaid`, `markdown`, `code` (with language). Later: `slides`, `sheet`, `board`, `form` — Almend designers return as artifact types with templates.
- **Model protocol:** the model calls tools `artifact_create {type,title,content}`, `artifact_update {id, old_str, new_str}` (exact-match patch, like Claude), `artifact_rewrite {id, content}`. Tools are exposed to every model that supports tool calling. A model without tool calling can't make artifacts, and the artifact pane says so (see the amendment below).
- **Rendering:** a separate webview/iframe on a unique custom origin (`artifact://<id>`), `sandbox="allow-scripts"` without `allow-same-origin`, strict CSP (no network by default; per-artifact "allow network" toggle), no Tauri IPC exposed. Communication via `postMessage` only (size, errors, "ask the model to fix" button that sends console errors back).
- **Export:** save to file, copy, open in browser.
- **Inline blocks** (Almend A2UI: chart, kpi, table, status, action) stay as lightweight in-message blocks — not artifacts.

## Options considered

| Option | Fidelity to Claude | Security | Effort |
|---|---|---|---|
| **A. Text artifacts + sandboxed webview + patch tools** | High | Good (origin isolation, CSP) | Medium |
| B. Port PenDocument/Excalidraw editors | Low | Good | High, proprietary formats |
| C. Render in main webview | High | **Bad** — artifact JS can reach app IPC | Low |

## Consequences
- Easier: any model that writes HTML can produce artifacts; versions make "undo the model's change" trivial.
- Harder: React artifacts need an in-app bundler and a vetted library set; small local models struggle with exact-match patches → fall back to rewrite.
- Revisit: the Almend design-QA loop (validate → critique) as an optional "polish" skill.

## Action items
T-ART-01 store + versions, T-ART-02 sandbox renderer per OS, T-ART-03 tool protocol, T-ART-04 React bundling, T-ART-05 security review of sandbox (escape tests).

## Amendment (2026-11-25): no fenced-text fallback
The fenced-block fallback for models without tool calling is removed. This follows the owner rule that a replaced path goes away instead of staying as a silent fallback.

- **No model in the app used it.** BYOK providers and the llama.cpp backend both report tool calling. Models on OpenAI-compatible servers get their real per-model tool support from the server or a user setting (#113).
- **Artifacts come only from tool calls.** A model without tool calling gets no artifact tools. The artifact pane says "This model can't make artifacts: it doesn't support tool calls." `<artifact>` text in an answer or a tool result never creates anything.
- **What was removed:**
  - the streaming parser (`dn_artifacts::fenced`);
  - the fenced system-prompt text and `apply_fenced`;
  - the app's fenced run and "not saved" event;
  - the UI helper that hid saved blocks;
  - the fenced wording of "Ask to fix".
- **What stays:** the `artifact_artifacts.alias` column is kept, always NULL, so existing databases need no migration.


## Amendment (2026-11-30): the target architecture is ADR-0024
The owner accepted this ADR as amended by [ADR-0024](0024-artifacts-target-architecture.md). That ADR replaces parts of the decision above:
- React with TypeScript is the default format;
- multi-file artifacts;
- a fixed, offline library set resolved through an import map, which replaces "an allow-listed CDN set" above: no CDN, ever;
- the `window.almend` permission bridge (storage, model, files, network through the egress proxy);
- installed apps.
The per-artifact "allow network" toggle above is replaced by per-host network through the egress proxy (ADR-0024 §4), which closes residual R6 in the [threat model](../security/artifact-sandbox.md).

## Amendment (accepted, 2026-12-25): changing an artifact that exists is read, then patch
The owner accepted this change after a chat with a local model showed the cost of the original protocol: on "the arrows don't work" the model wrote the whole artifact again every time, which was slow and sometimes ended the run on three identical calls. The full rules are [ADR-0024 Amendment F](0024-artifacts-target-architecture.md). In this ADR's terms:

- **A fourth tool, `artifact_view {id, path?, start?, end?}`,** returns the latest version with line numbers. It is read-only and has its own capability, `artifact.view`, which the default assistant's manifest lists.
- **`artifact_update` is no longer exact-match only.** Exact text first; then whole lines ignoring indentation and trailing spaces; then curly quotes, long dashes and no-break spaces written plainly. A rung is accepted only when it finds exactly one place, and the model is told which rung matched. No similarity matching. A failure lists the nearest real lines. An update that changes nothing is an error. This replaces "small local models struggle with exact-match patches → fall back to rewrite" in the consequences above: the fallback was the problem, and it is now limited (below).
- **A rewrite of a large artifact is refused** (more than 150 lines) until two updates of it have failed in the run. The executor refuses it with an error that names `artifact_view` and `artifact_update`; the tool description says the same, but the rule does not rest on the description.
- **The model reads the source of an artifact's latest write only.** Earlier create, rewrite and update calls in the replayed history carry a pointer to `artifact_view` instead of their source. The stored chat is unchanged and the person sees everything.

