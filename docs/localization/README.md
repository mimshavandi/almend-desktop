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

- It asks for one message at a time, with the style guide and glossary, the screen's description, the comment and the two messages on each side. An answer that changes the id, the `{ $variables }`, the attributes or the select expressions, or lacks a plural form the language has, is sent back with the reason (three tries). A message that never passes is listed and left out; the exit code is 1.
- The address must be a server on this computer. Anything else is refused before a request is made, so the text of the app never leaves it.
- The file starts with a comment naming the model, its licence and the date. Use a model whose licence lets you use its output, and say what it is: the draft carries it.
- It writes `ui/src/locales/<area>/<lang>.ftl` and does not touch `AREA_LANGS`. A language is listed for an area, in the same change as its file, only when `npx vitest run src/messages` passes, the screen has been looked at in that language (Arabic and Persian also mirrored), and a person has read the wording that decides something: consent, approvals, the AI disclosure and delete confirmations.

## Not here yet

The second model that translates each drafted message back to English and flags large drift on the pull request, and the screenshots per language (ADR-0048 c).
