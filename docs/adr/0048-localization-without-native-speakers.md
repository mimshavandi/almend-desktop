# ADR-0048: Localization without in-house native speakers

**Status:** Proposed · **Date:** 2026-12-29 · **Extends:** [ADR-0036](0036-app-language.md) (app language; this record amends its decision 2 on the message format, its decision 5 and §4 on native review), [ADR-0029](0029-setup-helper.md) (the seven languages)

The maintainers have few native speakers of the seven languages. This record sets how the app and the website get translations that people can trust anyway. It is a plan; no code changes with it. Each step is an issue (see Action items).

## Context

- `i18n.ts` lists seven languages (`en`, `de`, `fr`, `es`, `it`, `ar`, `fa`). Only the first-run tour is translated. Nothing else is, and there is no Language setting yet.
- ADR-0036 plans a typed object per area and language, with no library, and a model draft reviewed by a native speaker per language. We cannot staff that review for six languages.
- Machine translation alone is fast but wrong in ways nobody in the team can see: formality, product terms, Persian and Arabic typography, and text that overflows.

## Decision

### a. One message format for the app and the website: Project Fluent

Fluent keeps grammar in the translation, not in code: a translator can add the case, gender or plural forms a language needs without a code change. One syntax has maintained implementations in JavaScript and Rust, which matters because ADR-0036 phase 5 moves Rust-built text into the same catalogue.

| | Project Fluent (`.ftl`) | ICU MessageFormat in JSON |
|---|---|---|
| Plurals, selectors | Yes, per message | Yes, in the message string |
| Grammar a language needs (case, gender) | Translator adds variants | Code has to pass the right argument |
| JavaScript and Rust | `@fluent/bundle`; `fluent-bundle` crate, same project | `intl-messageformat` or `messageformat`; Rust support is thinner |
| Licence of the libraries | Apache-2.0 (npm); Apache-2.0 OR MIT (crate) | `intl-messageformat` BSD-3-Clause; `messageformat` 4 shows MIT in some listings and Apache-2.0 in others |
| Tooling | Linters, Weblate support | Widest tool support; MessageFormat 2 is the newer standard and still settling |

Recommendation: Fluent. ICU MessageFormat remains the fallback if a step finds a blocking gap, for example in Weblate's Fluent handling. Licences are from package listings; step 1 checks each LICENSE file before a dependency is added, and records it in `docs/dependencies.md`.

This replaces ADR-0036's "typed objects, no library" for the file format only. Its phases, the Language setting, right to left and the hard-coded-text count stay. English stays the source. The type check "a missing string is a type error" becomes a CI check that every complete locale has every message (c).

### b. Machine translation with guardrails

A model drafts; four inputs keep it on the rails. All are files in the repository, reviewed like code.

1. **Glossary per locale.** For each product term (Node, Space, artifact, approval, tool server, and so on) the agreed word, or "keep in English". Drawn first from the website's wording.
2. **Style guide per locale.** Formality (for example du or Sie), digits (Arabic-Indic for Arabic, Persian digits for Persian), quotation marks, and Persian ZWNJ (the zero-width non-joiner) rules.
3. **Platform terminology.** Where the vendors of the operating systems we ship on publish UI terminology, use it for system words (Settings, Cancel, Keychain). The step checks each source's licence and uses only terms we may reuse. Terms from sources that do not allow it are left out, not paraphrased.
4. **Context per string.** Each message carries a comment: kind (button, title, error), maximum length, and the screen. It goes to the model with the string.

The glossaries, style guides, terminology list and string context are issue [#1853](https://github.com/mimshavandi/almend-desktop/issues/1853).

### c. Automatic QA in CI

- **Placeholder, plural and link checks.** Same variables as English, the plural categories each language needs, same link targets, no stray markup. Plain scripts, no model.
- **Back-translation.** A second, different model translates each changed string back to English; a large drift from the source is flagged on the PR for a person to look at. It flags and never blocks alone. It runs on changed strings only, and not on pull requests from forks, because it needs a key.
- **Screenshots per locale** at 375 and 1280 px width, from the existing end-to-end tooling, to catch overflow, truncation and mirroring in Arabic and Persian. Attached to the PR; a reviewer compares them to English.

### d. Community corrections

A "Suggest a better translation" link in the app and on the website opens the string in a translation workspace. Hosted Weblate is the candidate: its Libre plan is free for public projects with an OSI- or FSF-approved licence. Our licence is PolyForm Shield (ADR-0017), which is source-available and not on either list, so the plan may not apply. Step 5 asks Weblate before anything else is done. If it does not apply, self-hosting Weblate (libre software, copyleft) or a plain pull-request flow are the alternatives. Corrections go through the checks in c and a maintainer's merge.

**Approval needed:** creating the Weblate account and accepting its terms need the maintainers' approval and are done by a person, not by automation.

### e. Paid human review only where a mistake costs most

Legal pages, pricing and store listings. Whether to buy it, from whom and when is a purchase that needs the maintainers' approval. This record gives no prices and makes no purchase.

### f. Ship only complete locales

A locale is listed in `LANGS` and offered in the Language setting only when all its messages exist, the checks in c pass, and its glossary and style guide are in. Today that is English, plus the tour in the other six. The Language card says which screens are still in English (ADR-0036 §1) until a locale is complete.

## Options considered

| Option | Why not |
|---|---|
| Wait for native reviewers for every language | Blocks all six languages on people we do not have |
| Machine translation only, ship everything | Errors nobody can see; consent and approval text most at risk |
| Typed objects, no library (ADR-0036 as written) | Grammar stays in code; no tool a volunteer can use without a developer |
| ICU MessageFormat in JSON | Sound; kept as the fallback (a) |

Native review (ADR-0036 decision 5 and §4) becomes community review and paid review for the listed pages: the maintainers do not review each language themselves.

## Trade-offs

- One new dependency per side (JavaScript, Rust), with an extra parse step. In return the website and app share files, and volunteers can use a translation tool.
- Back-translation is a second model call per changed string. It is cheap against a wrong approval text, and it flags rather than blocks.
- Fewer locales ship at first than the seven listed.

## Consequences

- ADR-0036's catalogue files change shape (`.ftl` per area and locale). Its Language setting, phases and right-to-left work do not.
- CI gains a locale-completeness check, a back-translation job and a screenshot job.
- Approval, consent and delete-confirmation text still waits for a person who reads the language before it ships (ADR-0036 phase 3), found through the community channel or bought (e).

## Action items

Filed as issues, one per step.

1. [#1852](https://github.com/mimshavandi/almend-desktop/issues/1852) Shared format and CI checks for the app: Fluent catalogue, placeholder, plural and link checks, a complete-locale gate (a, c, f).
2. [#1853](https://github.com/mimshavandi/almend-desktop/issues/1853) Glossary, style guide and string context per locale; platform terminology licences (b).
3. [#1854](https://github.com/mimshavandi/almend-desktop/issues/1854) Machine-translation draft step and back-translation in CI (b, c).
4. [#1855](https://github.com/mimshavandi/almend-desktop/issues/1855) Per-locale screenshots at 375 and 1280 px (c).
5. [#1857](https://github.com/mimshavandi/almend-desktop/issues/1857) Community corrections: Weblate eligibility and the links in the app and the site (d). Needs approval.
6. [#1856](https://github.com/mimshavandi/almend-desktop/issues/1856) Website on the same format (a).
7. [#1858](https://github.com/mimshavandi/almend-desktop/issues/1858) Paid human review of legal pages, pricing and store listings (e). Needs approval.
