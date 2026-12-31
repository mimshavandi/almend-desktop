# ADR-0036: App language: a Language setting, the whole app translated in phases, right to left throughout

**Status:** Accepted (2026-12-19; questions 1 to 9 answered as recommended) · **Date:** 2026-12-19 · **Extends:** [ADR-0029](0029-setup-helper.md) (§6, §11 and action item 6: the seven languages, and how translated text is stored and chosen), [ADR-0010](0010-design-system.md) · **Relates to:** [#1033](https://github.com/mimshavandi/almend-desktop/issues/1033) (native-speaker review), [#1069](https://github.com/mimshavandi/almend-desktop/issues/1069) (the first-run tour in seven languages, closed) · **Updates:** the paragraph on languages and right to left in `docs/design/design-system.md` (§3), which says the page is not mirrored

**Amended by [ADR-0048](0048-localization-without-native-speakers.md):** the text is in Project Fluent catalogues (`ui/src/locales/<area>/<lang>.ftl`), not typed objects, and "a missing string is a type error" is a CI check that every language has every message. The first-run tour was moved first ([#1852](https://github.com/mimshavandi/almend-desktop/issues/1852)). Where this record says `{name}` filling, `en.ts` or `TourText` per area, read the catalogue: control names are `control-…` messages the sentences refer to. The phases, the Language setting and right to left are unchanged.

This is a plan. No product code changes with it. It answers the question "where do I change the app's language to the website's languages?" Today nowhere: there is no language setting, and only the first-run tour is translated. The setup screens of ADR-0029 are planned in seven languages but not built. The screens in §1 go to the Design System for review before anything is built.

## Context

**What exists.**

- `apps/desktop/ui/src/i18n.ts` knows the seven languages of the Almend website, `en`, `de`, `fr`, `es`, `it`, `ar` and `fa`. It knows that `ar` and `fa` read right to left, turns a BCP 47 tag such as `de-AT` into one of the seven (anything else is English), and offers `useLang()`. `useLang()` reads a `LangContext` that nothing in the app provides, so it always falls back to the computer's language (`navigator.language`). The file's own comment says a setting is meant to fill that context "when there is one".
- The first-run tour is the only translated part (ADR-0029's setup screens, action item 6, are not built yet): `ui/src/tour/text/{en,de,fr,es,it,ar,fa}.ts`, about 130 lines each, every language a `TourText`, so a string left out is a type error, and `text.test.ts` renders every language. It is the model for this plan, and it works.
- There is no `lang` or `dir` on the page: `index.html` says `<html lang="en">`. The tour, its toasts and one line in Settings › General set them locally around their own text, and `styles.css` has one right-to-left fix (`.tour-coachmark[dir="rtl"]`). `docs/design/design-system.md` says that Arabic and Persian set `dir` on the surface that shows their text and the rest of the app is not mirrored; this ADR replaces that sentence.
- Everything else is English text written into the components: 56 component files, about 21,000 lines. A grep for simple text literals (JSX text, `aria-label`, `title`, `placeholder`) finds about 350 in the components; the real number, with template strings, props, toasts and errors, is higher. The largest files are `App.tsx` (1,524 lines), `McpServers.tsx`, `SettingsView.tsx`, `DataDefinitions.tsx`, `Addons.tsx` and `ChatView.tsx` (all over 1,000). Phase 0 measures the number exactly (§2).
- Much user-visible text does not come from the UI: Rust builds it. The slot labels and descriptions in `settings.rs` ("Project search"); the `user_message` of `CoreError::Capability` and `CoreError::ModelUnavailable` in `dn-core`; about 400 `IpcError` call sites in 33 files of `apps/desktop/src` (51 in `commands.rs`, 38 in `node.rs`, 28 in `node_connect.rs`); and at least seven native dialogs ("Start a tool server?" in `lib.rs`, "Open link?" and file dialogs in `commands.rs`, `artifact_files.rs`, `chat_files.rs`, `memory.rs`, `projects.rs`), with bodies from `links::confirm_text` and button labels such as "Allow and start".
- The settings file is `apps/desktop/src/settings.rs::Settings`, a serde struct with `#[serde(default)]`, so adding an optional field is safe for older saved settings.

**Why it matters.** The website is in seven languages. A person who reads the site in Persian installs an app that talks to them in English everywhere except the tour. The tour is also the odd one out: it names every control "as the app labels it", in English, in all seven languages (`tour/text/types.ts` says so), and it follows the computer's language with no way to change that.

## Decision

1. **A Language setting in Settings › General.** The seven languages and "Same as this computer", which is the default. It switches live, with no restart, and is stored in `Settings` as `language: Option<String>`, checked against the seven on read (a value this version doesn't know is a typed error that shows English and says so, not a failed start; an enum would fail the whole settings file on a hand-edited or newer value). `None` means the computer's language, resolved as today. Delete all local data clears it. (§1)
2. ([#1227](https://github.com/mimshavandi/almend-desktop/issues/1227)) **One catalogue, typed, no library.** The tour's approach, generalised: each area of the app has a typed text object per language, English is the source, and a string missing in any language is a type error. A small helper handles `{name}` filling and plurals. No i18n library, unless that is agreed otherwise (§2, Q1). One small dependency is needed for right to left, and is recorded (§3, Q9).
3. ([#1228](https://github.com/mimshavandi/almend-desktop/issues/1228)) **Phases by screen.** Foundation first, then sidebar and shell, chat and composer, approvals and tool cards, Settings, errors and Rust-built text, and the rest. A phase is done when its screens have no hard-coded literal, tracked by a count that may only go down (§2).
4. **Right to left across the whole app.** Logical CSS properties, mirrored direction icons, `lang` and `dir` on the page, bidirectional isolation for model names, paths, numbers and code, and a script that stops new physical left and right CSS. The audit is in §3.
5. ([#1235](https://github.com/mimshavandi/almend-desktop/issues/1235)) **Translation by model draft and native review.** Drafts come from a model with a glossary and per-string context; a native speaker reviews each language by area, highest-risk text first. A ledger tracks what is reviewed. A new string must exist in all seven languages in the PR that adds it, and CI checks it (§4).
6. ([#1236](https://github.com/mimshavandi/almend-desktop/issues/1236)) **What stays as it is:** model output, logs, tool and server names, model names and file paths. Dates and numbers follow the chosen language, screen by screen as each phase converts it (§5). The native menus are the OS's.
7. ([#1237](https://github.com/mimshavandi/almend-desktop/issues/1237)) **While the app is only partly translated, it says so** in the Language card, with the screens still in English named. No silent mix (§1, Q2). The setting is released to people with phase 1, not before.

## 1. The Language setting

### Behaviour

- Settings › General gets a card, **Language**, as its first card.
- Choices: **Same as this computer** (the default), then the seven languages, each written in its own language: English, Deutsch, Français, Español, Italiano, العربية, فارسی. Each option carries its own `lang` and `dir`, so Arabic and Persian names read right to left inside a left-to-right list.
- Choosing one switches every translated screen at once. The select keeps focus, the page does not reload and no chat, draft or scroll position is lost. `<html lang dir>` change with it.
- "Same as this computer" shows what it resolves to: "Same as this computer (Deutsch)". If the computer's language is one the app does not have, the row says so in English-resolved text: "Your computer is set to 日本語, which Almend doesn't have yet, so it shows English." (The existing `resolveLang` rule, now visible.)
- The tour, the setup screens (when they are built they use this catalogue and provider, not a second mechanism) and the rest of the app read the same value. The tour's own language lookup goes away: `LangContext` is provided once, at the root, from the setting.
- A person who picked a language by mistake must be able to get back. When the app is not in English, the card title reads "Sprache · Language" (the language's word, then the English one), and so does the Settings list entry for General, "Allgemein · General", because the card is only found through that entry. The Design System decides the exact form.
- The first paint uses the saved language. Today the settings reach the UI inside the model catalogue (`api.listModels()`), after `main.tsx` has rendered `<App>`, so a flash of English is the default outcome. Phase 0 reads the language first: `main.tsx` fetches the settings (a small `get_settings` call) before the first render and sets `<html lang dir>`, or the first view carries no text until they arrive. A test covers a cold start in Arabic.
- The resolved language is also pushed to Rust (a `set_ui_language` command at start and on every change), because "Same as this computer" is decided in the webview (`navigator.language`) and Rust needs it for native dialogs (§2).

### Screens for the Design System (draft spec)

Card **Language**, in the General page, using the card, row, Select and help-text components that exist.

| Part | Spec |
|---|---|
| Card heading | "Language" (when the app is not in English: "<word in that language> · Language") |
| Row title | "Language for Almend's screens and messages" |
| Row help | "Answers from the model stay in the language you write in. Dates and numbers follow this setting." While phases are open: "Some screens are still in English: <list>." The list shrinks as phases ship and the sentence is removed at the end (§2). |
| Control | Select (existing), accessible name "Language". Options as above, with a check on the current one. A language that is still labelled beta shows "(beta)" after its name (Q5). |
| Resolved line | Under the select, when "Same as this computer" is chosen: the resolved language, or the English-fallback sentence above. |
| States | Default. Open. Loading the setting: select disabled with a skeleton, no layout shift. Saving: none visible, the switch is the feedback. Save failed: inline message under the select, "Couldn't save the language. It stays Deutsch.", with **Try again**, and the page reverts to the previous language. |
| Keyboard | As the Select: arrows move through the options, Enter chooses, Esc closes and keeps the old value. In right to left the list is still vertical, so arrow keys do not change. |
| Screen reader | The select is named "Language"; each option is announced in its own language; after a change the page's `lang` changes, so the reader switches voice. A polite live region says the new language's name, once. |
| Right to left | The whole card mirrors with the page (§3). The select's chevron stays at the inline end, which is the visual left. |
| Narrow window | The select goes full width under the title, as other rows do. |

The wording above is English source copy and goes through the same review as the rest.

## 2. Translating the rest of the app

### How a string moves out of a component

The tour's shape, one level up. For each area (for example `sidebar`, `chat`, `composer`, `approvals`, `settings.general`, `errors`):

```
ui/src/text/<area>/types.ts   the shape, an interface written by hand: strings are `string`, strings with a value are functions with their signature
ui/src/text/<area>/en.ts      the English source, `export const en: ChatText = {...}`
ui/src/text/<area>/de.ts …    one file per language, `export const de: ChatText = {...}`
ui/src/text/<area>/index.ts   `chatText(lang)` for plain code, `useChatText()` for components
```

This is the tour's pattern (`TourText` in `tour/text/types.ts` is also hand-written), not a type derived from the English file; a derived type would need a deep-widening helper and would make English both source and shape.

- A component calls `const t = useChatText()` and writes `t.send`. Text built outside a component (`addonText.ts`, `privacyText.ts`, `projectActivity.ts`, helpers in `ToolCards.tsx`, toast strings in `App.tsx`, `errorMessage(e)`) calls `chatText(lang)` with the language passed in. A string that needs a value is a function: `t.filesAttached(n, names)`. Nothing is built by joining pieces in the component, because word order differs per language.
- `{name}` filling (the tour's `fill`) stays for control names, so a sentence can never call a button something the button isn't. Phase by phase, the tour's `Controls` become real references to the translated controls' text, which retires the "app labels are English in every language" note in `tour/text/types.ts`.
- **Plurals** use `Intl.PluralRules` through one typed helper: `plural(lang, n, { one, other, few, many, two, zero })`. A test derives the categories each language requires from `Intl.PluralRules(lang).resolvedOptions().pluralCategories` (Node's ICU reports Arabic with all six, French, Spanish and Italian with one, many and other, English, German and Persian with one and other) and checks each text supplies them. No ICU library.
- **Numbers inside text** go through the format helper in §5, never `String(n)` or `toLocaleString()` with no language.
- **Type safety:** the shape comes from English, so adding a key to `en.ts` makes `de.ts`, `fr.ts` and the rest fail to compile until they have it. That is the rule "a missing string is a type error", unchanged from the tour.
- A runtime test per area, like `tour/text/text.test.ts`, checks in every language: no empty string, the same `{placeholders}` as English, the same function arity, no HTML except an agreed small tag set, and the plural categories.
- Text with an approval or consent meaning (§phase 3) also carries a `context` comment in `en.ts`, which goes to the translator with the string.

### Tracking how much is done

Two numbers. The ratchet is a rule in the existing lint, `ui/design-tokens/scripts/lint-ui.mjs`, which already compares counts to `lint-baseline.json` and runs in the `design-tokens` CI job; this ADR adds rules there and no second mechanism.

1. **Keys per area per language.** The count of leaf strings. All seven are equal by construction (the compiler sees to it); a small report in the area tests prints the table so the size is visible, and the sum is the translation workload.
2. **Hard-coded literals left.** A new `hardcoded-text` rule scans `components/**/*.tsx` for user-visible literals: JSX text, `aria-label`, `title`, `placeholder`, `alt`, `label=` props, string arguments to `toast`, and error-message templates. The count is per file in `lint-baseline.json`. CI fails if a file's count goes up or a new file appears with a nonzero count, and a PR that removes literals lowers the baseline in the same PR. When it reaches zero, only the rule's allowlist (technical identifiers, test files) remains.

A **pseudo-language** helps find what the script misses. A dev-only `?lang=pseudo` (the same `import.meta.env.DEV` guard as the existing `?theme=` switch) shows every translated string accented and 40 % longer, `[Ŝéñd ƒíļéš!!]`. Anything still plain English is a missed literal, and anything that overflows is a layout bug. It is not in `LANGS` and not in release builds.

### Phases

| Phase | Covers | Notes |
|---|---|---|
| 0. Foundation | The setting and its Settings field, the language read before first render, the `LangContext` provider, `<html lang dir>`, the Language card (built, not released), the catalogue pattern and its first area, the format helper, the two lint rules, the pseudo-language and `DirectionProvider` (§3) | No screen is translated except the tour. The card is released with phase 1. |
| 1. Shell and sidebar | Sidebar, title bar and chip, Projects list, search, empty and loading states, the page and window titles and the General page | The Language card is released here, with its "still in English" list. The first catalogue areas also carry the ADR-0029 setup copy and any new screen (such as ADR-0035's) from the start. |
| 2. Chat and composer | Messages, message actions and footers, the model badge, thinking and progress lines, the composer and skill picker (built-in skill names and descriptions are translated; the prompts behind them stay English), attachments, citations | The largest user-facing area. |
| 3. Approvals and tool cards | The approval card, risk badges, tool call states, "Start a tool server?" and the consent dialogs, the tool-server screens' ask-a-person text | Security text: reviewed by a native speaker before it ships in a language (Q5). Arguments are shown exactly as the model sent them, never translated. |
| 4. Settings | The Settings pages (Models, Voice, Tools, Skills, Memory, Node, Add-ons, Device, Servers, Providers), Connect, the download rows, "Delete all local data" | The longest phase by volume. |
| 5. Errors and text built in Rust | `CapabilityError.user_message`, `AppError`, slot labels and descriptions, native dialog titles and buttons, update and download statuses | A contract change; see below. |
| 6. The rest and the sweep | Projects page and project view, artifact pane chrome and cards, the first-run guide's remaining controls, Help, toasts, any literal the script still finds; remove the "still in English" sentence | Ends with the count at zero and a pass through every screen in all seven languages. |

**Text built in Rust (phase 5).** The UI cannot translate a sentence Rust has already assembled. Rules:

- Messages Almend itself writes become a stable **key and arguments** (for example `{ key: "download_disk_full", args: { needed_gb, free_gb } }`), and the UI renders the sentence from its catalogue. `IpcError { code, message }` (`apps/desktop/src/error.rs`) gains the key and arguments; `message` stays as the English developer text for logs, the CLI and the iPhone app. `CoreError` is already tagged `#[serde(tag = "code")]`, so its new field cannot be called `code`. Adding a field to `dn-core`'s error type is a contract change: it is made with this ADR as the reference, and the ts-rs bindings are regenerated (CI checks them).
- The work is large: about 400 `IpcError` call sites in 33 files. They move over in the phase of the screen that shows them, and the phase 5 estimate is for the rest and the plumbing.
- Text that comes from **outside Almend** (a tool server's error, a provider's error, an OS message) is shown as received, under our translated sentence, as a quoted detail: "The tool server answered: …". It is not translated and not hidden.
- The **native dialogs** (at least seven, with their bodies and button labels) get a small typed catalogue in Rust of the same shape, with a test that every language has every key. Rust learns the language from the UI (`set_ui_language`, §1), not from the OS locale, so no locale crate is needed.

## 3. Right to left across the whole app

ADR-0029 §11 set the rules for the setup screens: start and end instead of left and right, mirrored direction icons, text aligned to the start, bidirectional isolation, and keyboard order that follows reading order. This ADR extends them to every screen. The only mechanism so far is the tour's local `dir` and one CSS line.

### Audit of physical left and right today

`apps/desktop/ui/src/styles.css` is 1,133 lines and has about 56 physical declarations. Only one declaration is logical today (`text-align: start`, line 1066).

| Kind | Count | Lines | Change |
|---|---|---|---|
| `margin-left`, `margin-right` | 11 | 197, 265, 346, 353, 505, 719, 815, 827, 856, 908, 909 | `margin-inline-start` / `-end`. `margin-left: auto` becomes `margin-inline-start: auto`. |
| `padding-left`, `padding-right` | 16 | 53, 62, 286, 287, 328, 331, 359, 409, 477, 674, 696, 752, 811, 874, 970, 992 | `padding-inline-start` / `-end`; the title bar's `max()` pair too; line 874 (the search box's input) flips together with its icon at 873. |
| `text-align: left` or `right` | 13 | 179, 261, 280, 307, 447, 653, 728, 733, 848, 885, 972, 973, 1022 | `start` / `end`. |
| `border-left`, `border-right` | 5 | 255 (sidebar edge), 331, 359 (quotes), 530 (artifact pane edge), 1015 | `border-inline-start` / `-end`. The sidebar edge and the artifact pane edge move to the other side with their panes. |
| `left`, `right` positions | 10 | 216 (switch thumb), 231 (toast stack), 369 (code language label), 370 (code copy button), 420, 742 (dialog centring), 782 (artifact back button), 873 (search icon), 1015 (memory drawer), 1104 (the tour's existing right-to-left fix, which goes away) | `inset-inline-start` / `-end`, except the exceptions below. |
| `translateX` | 1 | 225 (switch thumb) | Mirror under `[dir="rtl"]`, or animate `inset-inline-start`. Needs a test: a switch's on position must be visible in both directions. |

**Stay physical on purpose** (each is listed in the script's allowlist with its reason):

- The macOS title bar's start padding (`.os-mac .titlebar-start`, line 53) leaves room for the traffic lights, which stay at the physical left in every language.
- Code blocks, the code language label (line 369) and inline code: always `dir="ltr"`, because code reads left to right in every language.
- The dialog centring `left: 50%` with `translate(-50%)` (line 742), which is symmetric.
- Artifact content: it is the model's page, not ours.

**Outside the stylesheet:**

- Five back buttons use a left-pointing icon: `ArrowLeft` in `Licences`, `AddFromHub`, `ProjectView` and `ArtifactPane`, and `ChevronLeft` in `Addons.tsx:497`. They become a `DirIcon` that mirrors under `[dir="rtl"]`; icons that point up or down do not flip. Disclosure and submenu chevrons mirror too (`ChevronRight` in `DropdownMenu`, `McpServers`, `Connect`, `McpTools`, `ToolCards`, `Addons`). The sidebar toggles `PanelLeft` and `PanelRight` (`App.tsx`) swap. In all there are about 26 direction icons and 48 lines with arrow glyphs; the phase that touches a screen decides each one.
- `primitives.tsx` handles `ArrowLeft` and `ArrowRight` in a roving tab list: next and previous swap in right to left.
- `toast.tsx` sets Radix `swipeDirection="right"`: it follows `dir` (swipe towards the edge the toast came from).
- Radix primitives (dialog, alert dialog, select, dropdown menu, toast, tooltip, switch) take their direction from a single `DirectionProvider` at the root, which also fixes menu and submenu opening sides. `DirectionProvider` is in `@radix-ui/react-direction` 1.2.0 (MIT), today only a transitive dependency in `package-lock.json`. Using it directly is a new dependency; it was approved (Q9) and it has its row in `docs/dependencies.md`. The alternative, a `dir` prop on each Radix root, would cost about seven props.
- The two-pane layout (sidebar, chat, artifact pane) mirrors: the sidebar sits at the inline start, the artifact pane at the inline end. Grid areas use logical order, so one rule serves both directions.
- **The title bar needs design time.** It is a grid with `max()` paddings (`styles.css:53-62`). The macOS traffic lights stay at the physical left, so in right to left the sidebar toggle and the lights end up on opposite sides; the Design System decides the layout.
- **Also:** the 7 `localeCompare` calls (`Sidebar.tsx`, `ProjectsPage.tsx`, `McpServers.tsx`) pass no language, so sorting follows the computer; Arabic and Persian need a font that has the script (`--dn-font-sans` in `tokens.css` lists none) and a check of `letter-spacing` and `text-transform`; the page `<title>` and the Tauri window title (`tauri.conf.json`) follow the language.
- Progress bars fill from the inline start. Seek bars and audio controls stay left to right (media convention).

**Bidirectional text.** Model names (`Qwen3 8B`), file paths, versions, units, keyboard shortcuts (`⌘N`) and numbers with units sit inside sentences whose direction is the other way. They are wrapped in `<bdi>` (or `unicode-bidi: isolate`) through one `Isolate` component, so "16 GB" and a path read correctly inside Arabic and Persian. Chat messages take their direction from their own text (`dir="auto"`), line by line, because a person may write English in an Arabic UI and the reverse.

**Enforcement.** A `physical-css` rule in `lint-ui.mjs` fails CI on a new physical `left`, `right`, `margin-left` and the rest in `styles.css` and inline styles in `.tsx`, except the allowlist above. It starts with today's count as the baseline and goes down with each phase. Right-to-left snapshots of the main screens in Arabic are rendered in the existing component tests (`tour/rtl.test.ts` is the pattern), and a person reviews each screen once in Arabic and Persian before its phase is called done.

## 4. Translation and review

- **Who translates.** A model drafts each language from the English source, with the per-string `context` comment and a **glossary** (one file, `text/glossary.md`: model, chat, skill, tool server, artifact, project, approval, memory, and so on, with the agreed word in each language, taken from the website's wording first). The drafts are made by the maintainers as development work, not by the app, and nothing about a person's data is sent. The tour was produced this way ("translated from the approved English, for native-speaker review").
- **Who reviews.** A native speaker, per language, per area, highest risk first: approvals, consent and delete confirmations, error messages, then everything else. [#1033](https://github.com/mimshavandi/almend-desktop/issues/1033) records that the setup-helper translations are reviewed personally by someone who reads those languages (those are also the first catalogue areas, §2). For the whole app, that is thousands of strings per language, so who else reviews is decided per language (Q4).
- **Ledger.** `text/review.json` records, per area and language, who reviewed it and against which English text (a hash of the source strings). A change to an English string makes its area "needs review" again in every language. The ledger does not block the build, because blocking would mean an English typo fix needs six reviewers; it drives the "beta" label (Q5) and a report in CI.
- **New strings stay in step.** The type system already fails the build when one language lacks a key. The area test then checks placeholders and plural forms. A new string therefore arrives in all seven languages in the same PR, drafted by the model and marked "needs review" in the ledger. No language is allowed to fall behind quietly.
- **CI checks.** The area tests run with `npm test` in the existing UI job. The two lint rules run in the existing `design-tokens` job (`node ui/design-tokens/scripts/lint-ui.mjs`). The ledger report is a short Node script added to the UI job. Together they add seconds.
- **Tests.** There are 41 component test files that assert on English text (about 770 `getByText` and `getByRole` calls). Tests pin the language to English through `LangContext.Provider` (already used in `App.test.tsx` and `languages.test.tsx`) and take strings from the catalogue where the exact wording is not the point of the test. The churn is budgeted in the phases.

## 5. What stays English, and formats

| Stays English | Why |
|---|---|
| Model output | The model answers in the language the person writes in. Almend does not instruct it by UI language (Q7). |
| Logs, crash and problem reports, `dn` CLI output | For the maintainers, and for searching. |
| Tool and tool-server names and their descriptions | They come from the server. Our sentence around them is translated; the name is not. |
| Model names, quantisations, file paths, version numbers | Identifiers. Isolated in right to left text (§3). |
| Provider and OS error text | Shown as received under our own translated sentence (§2). |
| Skill prompts | The instructions sent to the model stay English; the skill's name and description are translated (phase 2). |
| Dictation language | A separate setting (Speech model, Language) that is about what the person says, not the UI. Unchanged. |

**Menus.** Almend sets no menu of its own today, so the standard menu items follow the OS, not the setting. The Language card's help says this once its phase ships. If Almend adds its own menu entries, they come from the same catalogue (Rust side, §2).

**Dates and numbers.** Today 19 files call `toLocaleString`, `toLocaleDateString` or `toLocaleTimeString` with no language, so they follow the computer. Four force a language: `ContextSize.tsx` and `ArtifactPermissions.tsx` use `en-US`, `NodeSettings.tsx` and `FreePlans.tsx` use `en-GB`; `VoiceSettings.tsx` builds language names with `Intl.DisplayNames(["en"])`. One `useFormat()` (dates, times, numbers, byte sizes, percentages, relative time) built on `Intl` with the chosen language replaces them, screen by screen as each phase passes. Until a screen is converted, its dates follow the computer while its text follows the setting; the Language card's "still in English" list names "dates and numbers" until the last screen is done. Digits for Arabic and Persian: Q3.

## Options considered

| Option | Verdict |
|---|---|
| Typed catalogue per area, as the tour does (chosen) | No dependency, a missing string is a compile error, plurals via `Intl.PluralRules`. Costs: strings are functions, a plain-text export for outside translators needs a small script. |
| i18next or FormatJS (ICU messages, JSON catalogues) | Best tooling for outside translators and plurals, but a dependency, strings that fail at run time instead of build time, and a new JSON format beside the tour's. Revisit if the typed approach hurts (§Trade-offs). Needs agreement first (Q1). |
| Translate only the high-traffic screens and leave Settings in English | Cheapest, and exactly the "mix" this plan is meant to avoid. Rejected as an end state; accepted as an order of work. |
| Machine-translate at run time inside the app | Sends the person's screens to a model, shows unreviewed text in approvals, and fails offline. Rejected. |
| A language setting per window or per chat | Nobody asked for it; one app-wide value keeps the state small. |

## Trade-offs

- **A string is now a PR cost.** Every new English string needs six drafts and a ledger entry. The model draft makes it minutes, not days, but it is the price of "no language quietly falls behind". The alternative, English with an explicit marker, is what the no-silent-fallback rule forbids.
- **Typed text is harder for outside translators** than a JSON file. A plain export (`text-export.mjs`, a CSV or XLIFF per language, and an import back that regenerates the `.ts`) is cheap and is added only if a translator asks for it.
- **Right to left across the whole app is a layout change, not a text change.** It touches about 56 CSS declarations and a handful of components, but it needs a person to look at every screen. That time is in the estimate.
- **Longer text.** German and French run about 30 % longer than English. The pseudo-language and a German pass catch overflow; fixed-width controls in the stylesheet are reviewed in phases 1 to 4.

## Consequences

- One setting, one provider, and `<html lang dir>` set properly; the tour stops carrying its own language logic.
- A visible count of what is left, and a ratchet that stops it growing.
- The Design System gets the Language card (§1), its Select gains a per-option `lang` and `dir`, and its paragraph on languages and right to left (§3 of `design-system.md`) is rewritten: the page is mirrored, and `Controls` stop being English everywhere.
- `IpcError` and the `dn-core` error type gain a key and arguments in phase 5; that PR is announced first.
- One new dependency, `@radix-ui/react-direction` (approved, Q9).
- Documentation: `docs/user/getting-started.md` says "the rest of the app is in English for now" and is updated as phases ship; a user page "Language" is added with phase 0.
- The iPhone app and the CLI are not translated by this ADR. The catalogue's shape makes an export possible later.

## Effort

Effort is in working days for one person, including the review round trips on the code side but not the translators' time.

| Phase | Days | Notes |
|---|---|---|
| 0. Foundation | 5 | Setting and its validation, language read before first render, provider, Language card (after Design System), catalogue, two lint rules, `DirectionProvider` or its props, the Select change, `useFormat`. |
| 1. Shell and sidebar | 3 to 4 | Includes mirroring the two-pane layout and the title bar, which needs a design decision. |
| 2. Chat and composer | 6 to 7 | Message rendering, bidi isolation, many small strings, test churn. |
| 3. Approvals and tool cards | 4 | Small in volume, careful in wording. |
| 4. Settings | 10 to 14 | Eight sections and three Models tabs, in files of 1,000 lines and more. |
| 5. Errors and Rust text | 8 to 10 | About 400 `IpcError` call sites, native dialogs, a `dn-core` change, bindings, tests on both sides. |
| 6. The rest and the sweep | 5 to 6 | Plus a pass through every screen in Arabic and Persian. |
| **Total** | **about 41 to 50** | About eight to ten working weeks for one person; phases 0 to 3 (what people see first) are about 18 to 20 days. The ranges are wide because the real count of strings is measured only in phase 0. |

Translation drafting and native review run beside the phases; native review is the usual critical path.

## Out of scope

- Languages beyond the website's seven (adding one later is a new file per area and a test that fails until it is complete).
- Translating model output or choosing the model's reply language from the setting.
- The iPhone app, the Node's CLI and the website.
- A per-chat or per-window language.

## Questions, with recommendations

**Answered 2026-12-19: every recommendation below was accepted, including the new dependency in question 9.**

1. **A translation library?** Recommend no: the typed catalogue is what the tour already uses and it fails at build time. Revisit only if plurals or an outside translator's workflow become the bottleneck.
2. **Ship the setting before everything is translated?** Recommend yes, from phase 1, with the Language card saying which screens are still English (§1) until phase 6 removes that sentence. The alternative is to wait about two months with no way to switch the language.
3. **Digits in Arabic and Persian.** The tour writes Arabic-Indic digits for Arabic and Persian digits for Persian (`i18n.ts::num`). Recommend keeping that app-wide for consistency with the tour, because that is what people have already seen in the tour. The alternative is Western digits (0 to 9) in Arabic, which some regions prefer.
4. **Who reviews each language?** Recommend a native reviewer per language, for the approval, consent, delete-confirmation and error text first and the rest after. This is the main schedule risk.
5. **Label a language "beta" until reviewed?** Recommend yes: a language shows "(beta)" in the picker until its approval, consent and error text is reviewed by a native speaker, so an unreviewed warning is never presented as final. All seven languages are selectable from the first phase.
6. **More languages than the website's seven?** Recommend no for now.
7. **Should the UI language tell the model to answer in that language?** Recommend no: the model should answer in the language the person writes in, and a Persian UI with an English question should get English.
8. **When the computer's language is not one of the seven.** Recommend English (today's rule), shown in the row (§1), not a guess at the nearest language.
9. **One small dependency for right to left?** `@radix-ui/react-direction` (MIT, already in the lockfile through the other Radix packages) gives every Radix control the right direction from one place. Recommend yes; the alternative is a `dir` prop on about seven Radix roots.

## Action items (filed as issues)

1. ([#1226](https://github.com/mimshavandi/almend-desktop/issues/1226)) Phase 0: the `language` setting, the language read before first render, the provider, `<html lang dir>`, the Language card (Design System first), the catalogue pattern with the sidebar as the first area, `useFormat`, `DirectionProvider`.
2. ([#1227](https://github.com/mimshavandi/almend-desktop/issues/1227)) The `hardcoded-text` and `physical-css` rules in `lint-ui.mjs` with their baselines and allowlist, the pseudo-language, and the ledger report.
3. ([#1228](https://github.com/mimshavandi/almend-desktop/issues/1228)) The glossary and the review ledger, and the first drafts of the glossary in the seven languages for review.
4. ([#1229](https://github.com/mimshavandi/almend-desktop/issues/1229) to [#1234](https://github.com/mimshavandi/almend-desktop/issues/1234)) Phases 1 to 6, one issue each, with the Rust-side contract change (code and arguments on user-facing errors) filed under phase 5 and announced before its PR.
5. ([#1235](https://github.com/mimshavandi/almend-desktop/issues/1235)) `DirIcon` and `Isolate` components, and the switch thumb's right-to-left behaviour with a test.
6. ([#1236](https://github.com/mimshavandi/almend-desktop/issues/1236)) A native-speaker review plan per language and area (extends #1033).
7. ([#1237](https://github.com/mimshavandi/almend-desktop/issues/1237)) Update `docs/user/getting-started.md` and add a user page, "Language", with phase 1; update both as phases ship. Rewrite the languages paragraph of `docs/design/design-system.md` (§3).
8. Record `@radix-ui/react-direction` in `docs/dependencies.md` (done with the acceptance of this ADR; the dependency is added to `package.json` in phase 0).
