# Moving a screen's text into a catalogue

The app's words live in Project Fluent catalogues (`apps/desktop/ui/src/locales/<area>/<lang>.ftl`), not in the components, so a language can be added without a code change. [ADR-0048](../adr/0048-localization-without-native-speakers.md) says why and how the translations are made. This page is for the person moving a screen's English into a catalogue. English is the source; the other languages follow in a later step.

Today the first-run tour, the sidebar, the chat screen and the words shared by the whole app (the close and cancel buttons of dialogs, a toast's Dismiss, Stop everything), dictation, the tool cards with their approval prompts, the two size limits, the sandbox permission, Settings › Devices, the project screens, the add-on screens, the app's frame (the start notices, banners, toasts and what a screen reader is told) and the Settings page itself (its list of sections, Models with Providers, General and About) are done (`tour`, `sidebar`, `chat`, `common`, `dictation`, `tools`, `limits`, `sandbox`, `devices`, `projects`, `addons`, `shell`, `settings`).

## The steps

1. **Pick an area.** An area is a screen or a group of screens that are translated together: `sidebar`, `chat`, `settings`. Add its name to `AREAS` and to `AREA_LANGS` in `ui/src/messages/index.ts` with `["en"]`, and to `TAGS` and `COMMENTED` in `messages/check.ts` (`TAGS` says which HTML tags its text may carry, normally none; `COMMENTED` makes a comment on every message a CI rule).
2. **Write `locales/<area>/en.ftl`.** One message for each piece of text a person sees, hears or reads out: labels, button names, tooltips, `aria-label`s, placeholders, empty and loading text, errors, toasts. Give each message a comment (a `#` line just above it) for the translator: what it is (button, title, error), where it appears, how short it must be, and what each `{ $variable }` holds. CI fails on a message with no comment.
3. **Read it in the component.** `const t = useT("sidebar");` then `{t("new-chat")}`. A component that reads two areas names the second `tc`. A function outside a component takes `t: T` as a parameter (see `chatMenu.tsx`).
4. **List the file** in `CONVERTED` in `ui/src/messages/converted.test.ts`, with the area each of its text functions reads (`t`, and `tc` for a second one). From then on CI fails if the file gets a word written in the code, asks a function for a message that isn't in that function's area, builds an id at run time (`t(id)`), reads an area under another name, or leaves a message unused. Any file that calls `useT(` or `textOf(` has to be listed.
5. **Check English didn't change.** The screen's tests still pass with no edits; where a test is the only proof of a sentence, it stays.

## Writing messages

- **One message per sentence a person reads, with its variables.** Never join pieces of text in code (`"Saved " + name`): the order of the words differs between languages. Write `saved = Saved { $name }` and pass `{ name }`.
- **Plurals and selections belong to the message.** Pass a real number to pick the form, and the number as text for display: `files = { $count -> [one] One file *[other] { $shown } files }` with `{ count: n, shown: t.num(n) }`. `t.num` writes the digits the language reads (Arabic-Indic for Arabic, Persian for Persian). `t.num(n, { group: true })` separates thousands (`1,840`) and `t.num(n, { decimals: 1 })` keeps a decimal (`4.2`); both follow the language. Don't format a number or a date with `toLocaleString` in a converted file: its output depends on the platform, not on the language the screen is in. A time of day is the exception: it follows the computer's clock setting (12 or 24 hours), so it stays `toLocaleTimeString`, with a comment saying so.
- **Lists of names go through `t.list`** (`A, B and C`), not `join`. A plural whose English words are the same for one and many still gets the selector, so a language that needs two forms can have them.
- **A name set apart in its own element** (`<bdi>`) is passed to the message as a stand-in character and swapped back in code: see `Titled` in `AnswerSteps.tsx`.
- **Whole sentences only.** Code never adds a prefix, a suffix or a joining word to a message (`t("skill-chip") + " · missing"`), and a noun that comes from elsewhere is not slotted into a sentence (`Fixing { $what } error`): give each case its own message or its own variant (`{ $kind -> [page] Fixing a page error … }`). Text that arrives from elsewhere (a skill's description, a device's name) can be a `{ $variable }` inside a whole message.
- **A message that depends on a state is two messages** (`pin` and `unpin`), chosen in code, not one message with an `if` in the sentence.
- **Whitespace is trimmed.** A space at the start or end of a message is dropped. If the space is part of the text, write the message as `{ "text with a trailing space " }` and say why in the comment.
- **Names stay names.** A model's name, a chat's title and the product name are passed in or written as they are.
- **A message that can't be read doesn't take the screen down.** `t(…)` shows the message's id instead and logs the problem once. The ratchet and the catalogue check are what stop that from reaching a person, so write ids out in full.
- **Text that arrives from elsewhere** (an error from the engine, a model's name from the catalogue) is shown as it comes. Move it to a catalogue when its own area is converted.
- **Words that must stay in the code** (a stored value, a code the engine returns) get `// i18n-ok: <reason>` on the line or the line above. Without a reason it doesn't count.

## What the checks do

- `messages/check.ts`: every language an area lists has every message English has, the same variables, plural forms, links and tags, and every English message has a comment.
- `messages/converted.test.ts`: the ratchet above. It looks at text between tags, props that are shown or spoken (`title`, `aria-label`, `placeholder`, `label`, `help`, `text`, `groupLabel`, `triggerNote`, `failure`, …: the list is `TEXT_PROPS` in `messages/hardcoded.ts`; add a prop there when a component starts to show one), objects with those names, `toast(…)` calls, a capitalised word kept in a constant or returned (`const LABEL = "Cancel"`), and any sentence-shaped string.
- A language is listed for an area in `AREA_LANGS` only when its catalogue is complete. Until then the screen shows English there, as the rest of the app does. A catalogue file for a language the area doesn't list fails CI, so a draft can't sit unchecked.

## Not in this step

Translating into the other languages (a model drafts, a second model checks it back into English, the glossary and style guide keep terms steady: ADR-0048 b and c), the Language setting, and text that Rust builds. A right-to-left screen is checked in Arabic and Persian before its language is listed.
