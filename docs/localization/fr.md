# French (fr): style guide and glossary

Read by `apps/desktop/scripts/i18n-draft.mjs` and by anyone who corrects a French message (ADR-0048 b). Seeded from the first-run tour (`apps/desktop/ui/src/locales/tour/fr.ftl`). Nobody who reads French has reviewed it yet: a correction here is welcome and wins over the tour.

## Style

- Address the person with **vous** (vouvoiement), as the tour does. Buttons use the infinitive: "Télécharger un modèle".
- Quotation marks: « … » with a space inside each mark. A space before : ; ! ? as French typography has it.
- Digits: 0 to 9. Thousands are separated by a narrow no-break space, decimals by a comma.
- The computer is "ordinateur". A device is "appareil".
- Keep the length near the English; buttons and labels are noun or verb phrases, not sentences.
- Names stay in English: Almend, Node, Hugging Face, and keyboard keys ("Entrée" for Enter, as the tour writes it).

## Glossary

| English | French | Note |
|---|---|---|
| model | modèle | |
| chat | conversation | the tour's labels say "Conversations et projets", its sentences say "le chat": one word has to be chosen here |
| message | message | |
| project | projet | |
| artifact | artefact | |
| tool | outil | |
| approval | autorisation | |
| memory | mémoire | the app's memory of the person, not computer memory |
| skill | compétence | |
| dictate | dicter | |
| Node | Node | keep |
