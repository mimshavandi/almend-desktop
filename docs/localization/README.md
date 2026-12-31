# Localization: style guides, glossaries and the draft step

How the app's text gets into the other languages (ADR-0048 b). English is the source; a model that runs on the computer drafts the rest, and people correct it.

## The files

- `<lang>.md`: the style guide (how to address the person, quotation marks, digits, names that stay in English) and the glossary (the agreed word for each product term) of one language. The model reads the whole file for every message it drafts, so a correction here changes the next draft. Where a file and the first-run tour disagree, the file wins and the tour is fixed to match.
- `apps/desktop/ui/src/locales/<area>/en.ftl`: the English of a screen, with a comment on each message for the translator.
- `apps/desktop/scripts/i18n-draft.mjs`: the draft step.

## Drafting a screen

Start any OpenAI-compatible server on this computer with an open-weight model (`llama-server`, Ollama or LM Studio), then:

```bash
node scripts/i18n-draft.mjs --area chat --lang de --model <name the server uses> --licence <the model's licence> --endpoint http://127.0.0.1:8080/v1
```

- It asks for one message at a time, with the style guide and glossary, the screen's description, the comment and the two messages on each side. An answer is used only if its message has exactly the English's placeables (variables, `{ -terms }`, `{ message }` references, function calls such as `NUMBER(…)`, and `{ "…" }` literals; only the text between them may differ), the same attributes and select expressions, and every plural form the language has. Otherwise it is sent back with the reason (three tries).
- The file is written from the parsed message, so nothing else the model sent (a comment, odd spacing) reaches it. An answer with an invisible or control character (bidirectional marks, zero-width spaces, a soft hyphen, variation selectors, blank letters), HTML or markup the English doesn't have, an HTML entity, or a web address, bare domain, e-mail address or Markdown link the English doesn't have (fullwidth spellings count) is refused. The one exception is U+200C in Persian (`fa`), where it shapes words; the zero-width joiner U+200D is refused everywhere. No-break spaces are fine (French needs them). Where the English message has `{ $count }`, `{ -term }`, `{ message }`, `{ NUMBER(…) }` or `{ "…" }`, the reply has the same, the same number of times, in the same variants and with the same default variant (the one marked `*`); a message that has only attributes stays that way.
- A message that never passes is listed. **If any message fails, nothing is written**: the file is as it was, and the exit code is 1. The file is otherwise written whole, to a temporary file next to it and renamed, so a stopped run never leaves half a file. Draft a long area in parts with `--only id1,id2` if a run is expensive.
- The address must be a server on this computer, written as a number: `127.0.0.1` or `[::1]`. A name, even `localhost`, is refused, because the resolver decides where a name goes. `0.0.0.0`, other loopback addresses, `https` and anything with a user name are refused too, before a request is made, so the text of the app never leaves it. The request is made with Node's `http` module and an agent of its own, so `HTTP_PROXY`, `HTTPS_PROXY` and `NODE_USE_ENV_PROXY` do not route it elsewhere, and a redirect is an error that is not followed.
- Each drafted message has a comment naming the model, its licence and the date, **as stated by the person who ran it** (`--model` and `--licence` are single lines of plain text; the script does not check them against the server). Use a model whose licence lets you use its output, and say what it is: the draft carries it.
- `--area` has to be a folder in `ui/src/locales` that has an `en.ftl`, `--lang` one of the languages the script has a name for, and `--out` (for a trial file) a `.ftl` file inside that folder, never `en.ftl` and never through a link.
- It writes `ui/src/locales/<area>/<lang>.ftl` and does not touch `AREA_LANGS`.
- **A message a person has read is never replaced.** When the person who corrects a message has read it, they put a comment above it that starts with `reviewed` (`# reviewed: Anna K., 2027-01-05`). A later run keeps every message already in the file: the reviewed ones always, the other drafts unless `--redraft` asks for them again, and drafts only the messages that are missing. Kept messages are checked as they are written and written from the parsed message (with their comment), so a kept message is as safe as a new one. `--only` drafts just the ids it names, and refuses one that is marked reviewed. If the English has changed so that a kept message no longer fits (a variable added or removed, another plural form), the run says so and writes nothing: draft it again with `--redraft`, or for a reviewed message correct it by hand and keep the mark. A reviewed message whose English was removed also stops the run. The script cannot see a change in the English wording alone, so whoever changes the English of a message takes the `reviewed` mark off its translations. **The file is read again just before it is replaced**, and a file that changed while the model was drafting (a person marked a message reviewed) is left alone: run it again. **A file that has more than messages and the script's own `###` header** (a term, a `##` group comment, a `#` comment of its own, a note of a person's own at the top, the same id twice) is refused instead of being rewritten without it; take it out of the file or edit the file by hand.

## Not here yet

The second model that translates each drafted message back to English and flags large drift on the pull request, and the screenshots per language (ADR-0048 c).
