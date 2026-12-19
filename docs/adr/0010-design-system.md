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

**Status:** Proposed, for the owner's review. Follows the owner's decision of 2026-12-19 that artifacts start from a small set of the app's own styles, exposed safely to the sandbox. No code until this is approved (docs only). **Card:** `docs/design/artifact-starter.html` (a starter page, light and dark). **Relates to:** [ADR-0024](0024-artifacts-target-architecture.md) §3 and its Amendment A.

### Why
Artifacts of type `html` and `react` get no app CSS. That is stated in ADR-0024 (§3 and Amendment A's "no app CSS" rule) and in the comment above `PAPER_CSS` in `ui/artifact-sandbox/src/document.ts`, not in this ADR. The only defaults are `color-scheme: light dark`, the system colours and `system-ui`, and the artifact-design skill tells the model that `var(--dn-…)` tokens "don't exist in artifacts". So a model that writes a timer from a one-line request draws black on white with the browser's default buttons: this is what the owner saw (a gpt-oss 20B pomodoro, 2026-12-19). A small local model cannot invent a design system from a paragraph, but it can copy a starter. Typed documents already get light tokens (`PAPER_CSS`); free-form pages get none.

### Decision
1. **What is added.** The host adds one generated `<style>` to the head of every `html` and `react` artifact document, before any artifact code. It defines custom properties on `:root` and nothing else: no element rules, no classes. A page that ignores the tokens looks as it does today. `svg`, `mermaid`, `markdown`, `code` and typed documents are unchanged.
2. **The allowlist: 64 names.** A committed file, `ui/design-tokens/artifact-tokens.allowlist`, lists them one per line; it is the only definition of the set.
   - Colour (23): `bg`, `surface`, `surface-sunken`, `surface-raised`, `border`, `border-strong`, `text`, `text-muted`, `text-subtle`, `text-on-accent`, `accent`, `accent-hover`, `accent-soft`, `accent-text`, `danger`, `danger-soft`, `warning`, `warning-soft`, `success`, `success-soft`, `focus`, `code-bg`, `text-on-danger`.
   - Space (10): `--dn-space-1`, `-2`, `-3`, `-4`, `-5`, `-6`, `-8`, `-10`, `-12`, `-16`. Radius (5): `--dn-radius-sm`, `-md`, `-lg`, `-xl`, `-full`.
   - Type: `--dn-font-sans`, `--dn-font-mono`; `--dn-text-xs`, `-sm`, `-base`, `-md`, `-lg`, `-xl`, `-2xl` with the matching `--dn-leading-*`; `--dn-weight-regular`, `-medium`, `-semibold`. **`--dn-font-serif` is left out on purpose** (one family fewer to choose from; add it later if a starter needs it).
   - Shadow: `--dn-shadow-1`, `-2`, `-3`. Motion: `--dn-motion-fast`, `-base`, `-slow`, `--dn-motion-ease`.
   - **Not exposed:** layout tokens (`sidebar-width`, `chat-max-width`, `titlebar-height`, …), z-index, `--dn-color-overlay`, `--dn-color-local*` (it marks a local model: app state), `--dn-color-sidebar`, `--dn-space-0`, and every token added later until it is added to the allowlist.
3. **Built from JSON, not scraped.** The style is generated from `tokens.json` and the allowlist by `build.mjs`, which writes `ui/design-tokens/artifact-tokens.css`. It does **not** use the `runtime:tokens` loader the typed documents use: that loader takes the whole `:root` block, which includes `local`, `sidebar` and `overlay`. Schema: `tokens.json` itself is unchanged; the allowlist is a parallel file, so no token gains a flag and the app's own output cannot change by accident.
4. **Theme: the host resolves it when it builds the document, with no new message** (proposed; this is the lead's recommendation to the owner).
   - The person follows the operating system: the style carries both value sets, switched by `prefers-color-scheme`, with `color-scheme: light dark`.
   - The person forced light or dark in the app: the style carries that one set, with `color-scheme` set to it.
   - A change of the app's theme re-renders the artifact into a new frame; nothing is sent into a running one.
   - The artifact's own `@media (prefers-color-scheme)` rules still report the operating system, whatever the app forces. Starter pages therefore use the tokens only and no such rules.
5. **Reduced motion:** the style zeroes `--dn-motion-fast`, `-base` and `-slow` under `prefers-reduced-motion: reduce`, as `tokens.css` does.
6. **Read-only and no leak.** The values are constants compiled at build time. They are the same for every person and every chat. Nothing is read at run time: no user choice, locale, model, chat or file, and no JavaScript API. The one app fact that can reach the style is the theme (item 4), which the page can already learn from `prefers-color-scheme` when the app follows the OS. The artifact can override the variables in its own CSS but cannot change the app's: the frame stays sandboxed without `allow-same-origin` (ADR-0004, ADR-0024).
7. **Guards against drift (all in the code PR; each fails CI):**
   - `build.mjs --check` covers `artifact-tokens.css` as it covers `tokens.css`: stale output fails.
   - It fails if the allowlist names a token that does not exist, or lists a name outside the allowed prefixes, and the allowlist file is under CODEOWNERS (so a new name needs the owner's review; adding `.github/CODEOWNERS` needs the owner's OK).
   - A test parses the emitted `artifact-tokens.css` and asserts the exact set of names, in both themes, equals the allowlist, and that `--dn-color-local*`, `sidebar`, `overlay`, `z-` and layout names are absent.
   - A document test asserts that only `html` and `react` documents receive the style, and `svg`, `mermaid`, `markdown`, `code` and typed documents do not.
   - A golden test asserts the style text is byte-identical whatever the app settings (accent, density, language, model, chat): the only input that may change it is the theme, and each theme's text is a fixed golden.
   - **The card's token blocks are generated by the same build**, and the check compares their values with `tokens.json`, not only the names.
8. **`@almend/ui` (ADR-0024 §3).** The starter tokens are the layer beneath the kit: `@almend/ui`'s Button, Card and Field are styled with these same variables, so a page that uses the kit and a page that uses the tokens by hand match. Nothing in this amendment changes the kit's approval or size budget.
9. **Guidance changes with it.** The artifact-design skills stop saying the tokens do not exist and say "use these names". Starter pages for a timer, a list, a form and a dashboard (through `artifact_guide`, each with a separate style file) are a separate PR after approval. **They contain no dialog, toast or settings-style pattern**: those belong to the host (see the security note).

### Accessibility trade-off
The type and space tokens are fixed pixel values (`--dn-text-base: 14px`), so a page that uses them does not grow with the browser's default font size the way `rem` would. The app's own UI accepts the same trade-off. The artifact-design skills keep their floors (body text at least 16 px, targets at least 24 px), which the starter pages must meet. Recorded, not solved here.

### Options considered
| Option | Effect | Why not |
|---|---|---|
| System colours only (today) | safe, but plain: default buttons, no spacing or type scale | the owner's complaint |
| Expose the whole token package | one source, nothing to maintain | leaks layout and state names (`local`), and every new token becomes artifact API |
| Tailwind classes as the default | familiar to models | a second design system whose colours are not ours |
| **An allowlisted subset of the app's tokens (chosen)** | the app's look, a fixed API, one source | a list to keep (the guards above) |

### Consequences
Easier: a restyle is one style file; a page looks like the app in both themes with no model skill. Harder: the 64 names become API an artifact may depend on, so renaming one is a breaking change (add, don't rename). Open for the owner: the theme source (item 4, proposed as above), and whether the starter look should match the app exactly (this draft: yes) or stay neutral.

### Security note
The style is generated by the host, not the model, and holds only constant text; it adds no script and no network. The CSP is unchanged. **R5 of `docs/security/artifact-sandbox.md` (UI spoofing inside the frame)** gains one accepted line: an artifact that uses the app's own colours and radii can look more like the app, so an AI-generated page can look closer to a host dialog than today. We accept that, because the host's own dialogs (permission prompts, file pickers) are drawn outside the frame by the app's chrome and cannot be drawn from inside it, and the starter pages carry no dialog, toast or settings pattern. The code PR adds that line to R5.
