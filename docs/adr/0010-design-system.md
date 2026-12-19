# ADR-0010: One design system — tokens + headless primitives

**Status:** Accepted (2026-11-24) · **Date:** 2026-11-24 · **Deciders:** project owner

## Context
The app shell (W-shell) and the artifact sandbox chrome (W-artifacts) are built in parallel by different sessions. Demios had a design-system folder but hard-coded values and three overlapping UI libraries crept in. The owner asked for one standard design based on best practice before UI work starts.

## Decision
- A framework-neutral token package `ui/design-tokens` (JSON source → generated CSS variables + TS helpers) with light/dark themes and a contrast check in CI.
- Headless accessible primitives (Kobalte for Solid / Radix for React) styled only with tokens; Lucide icons; no styled component library.
- The written standard `docs/design/design-system.md` (principles, layout, component states, behaves, writing, a11y, enforcement) is the review checklist for every UI PR.

## Options considered

| Option | Consistency | A11y | Bundle | Fit for "native" feel |
|---|---|---|---|---|
| **Tokens + headless primitives** | High (one source) | High (primitives handle ARIA) | Small | High — we control the look |
| Styled library (MUI, Chakra, shadcn copy-in) | Medium (drifts with overrides) | High | Medium–large | Low (looks like a web app) / medium (shadcn) |
| Hand-rolled everything | Low | Low–medium | Small | High but costly |

## Consequences
Easier: two workers produce one look; theme and brand changes are one file. Harder: we build our own component layer (~15 components) — budgeted inside T-SHELL-01/02. Revisit if a Tauri-native widget set matures.

## Action items
T-DES-01 tokens + standard (this ADR); T-DES-02 stylelint + behaves audit in CI once UI exists; W-shell and W-artifacts adopt in their UI tasks.


## Amendment A (proposed, 2026-12-19): a starter set of tokens inside free-form artifacts

**Status:** Proposed, for the owner's review. Follows the owner's decision of 2026-12-19 (D-232) that artifacts start from a small set of the app's own styles, exposed safely to the sandbox. No code until this is approved. **Card:** `docs/design/artifact-starter.html` (a starter page, light and dark).

### Why
Artifacts of type `html` and `react` get no app CSS (ADR-0010's "Decision", ADR-0024 §3); the only defaults are `color-scheme: light dark`, the system colours and `system-ui`. The skill tells the model that `var(--dn-…)` tokens "don't exist in artifacts". So a model that writes a timer from a one-line request draws black on white with the browser's default buttons: this is what the owner saw (a gpt-oss 20B pomodoro, 2026-12-19). A small local model cannot invent a design system from a paragraph, but it copies a starter. Typed documents already get the light tokens (ADR-0024 Amendment A, `PAPER_CSS`); free-form pages get none.

### Decision
1. The sandbox adds one generated `<style>` to the head of every `html` and `react` artifact document, before any artifact code. It defines custom properties on `:root` and nothing else: **no element rules, no classes.** A page that ignores the tokens looks exactly as it does today. `svg`, `mermaid`, `markdown`, `code` and typed documents are unchanged.
2. **The set (63 names, the same names as the app's):**
   - Colour (22): `bg`, `surface`, `surface-sunken`, `surface-raised`, `border`, `border-strong`, `text`, `text-muted`, `text-subtle`, `text-on-accent`, `accent`, `accent-hover`, `accent-soft`, `accent-text`, `danger`, `danger-soft`, `warning`, `warning-soft`, `success`, `success-soft`, `focus`, `code-bg`.
   - Space: `--dn-space-1` to `-8`, `-10`, `-12`, `-16`. Radius: `sm`, `md`, `lg`, `xl`, `full`. Type: `--dn-font-sans`, `--dn-font-mono`, `--dn-text-xs` to `-2xl` with their `--dn-leading-*`, `--dn-weight-*`. Shadow: `--dn-shadow-1` to `-3`. Motion: `--dn-motion-fast`, `-base`, `-slow`, `--dn-motion-ease`.
   - **Not exposed:** layout tokens (`sidebar-width`, `chat-max-width`, `titlebar-height`, …), z-index, `--dn-color-overlay`, `--dn-color-local*` (it marks a local model, which is app state), `--dn-color-sidebar`, and anything added to the token package later until it is listed.
3. **Light and dark:** both value sets are in the style, switched by `prefers-color-scheme` and `color-scheme: light dark`, as the sandbox does today. Open question for the owner: when the person has forced a theme in the app, the frame should follow the app, not the operating system. That needs the host to tell the frame one fact, `light` or `dark`; it is the only app setting the artifact would learn.
4. **Read-only and no leak:** the values are constants compiled from `tokens.json` at build time into the sandbox runtime. They are the same for every person and every chat. Nothing is read at run time: no user accent or font choice, no locale, model, chat or file, and no JavaScript API. The artifact can override them in its own CSS (they are only variables) but cannot change the app's: the frame stays sandboxed without `allow-same-origin` (ADR-0004, ADR-0024). A page can already learn light or dark from `prefers-color-scheme`, so the set adds nothing to fingerprint.
5. **One source:** `tokens.json` gets an `artifact: true` flag per token; `build.mjs` emits `artifact-tokens.css` from the flagged ones; a CI check fails if a name outside the allowed prefixes is flagged or if the card's list and the flag set differ. Contrast is checked as for the app (the existing token check covers both themes).
6. **Guidance changes with it:** the artifact-design skills stop saying the tokens do not exist and say "use these names". Starter pages for a timer, a list, a form and a dashboard (via `artifact_guide`, each with a separate style file) are the next step and a separate PR.

### Options considered
| Option | Effect | Why not |
|---|---|---|
| System colours only (today) | safe, but plain: default buttons, no spacing or type scale | the owner's complaint |
| Expose the whole token package | one source, nothing to maintain | leaks layout and state names (`local`), and every new token becomes artifact API |
| Tailwind classes as the default | familiar to models | a second design system whose colours are not ours; needs the library in every page |
| **A flagged subset of the app's tokens (chosen)** | the app's look, a fixed API, one source | a list to keep (the CI check) |

### Consequences
Easier: a restyle is one style file; a page looks like the app in both themes with no model skill. Harder: the 63 names become API an artifact may depend on, so renaming one is a breaking change (add, don't rename). Open for the owner: the theme source (item 3), and whether the starter look should match the app exactly (this draft: yes) or stay neutral.

### Security note
The style is generated by the host, not the model, and holds only constant text; it adds no script and no network. The CSP is unchanged. Threat model: no new capability; recorded in `docs/security/artifact-sandbox.md` with the code PR.
