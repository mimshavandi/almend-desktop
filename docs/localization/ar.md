# Arabic (ar): style guide and glossary

Read by `apps/desktop/scripts/i18n-draft.mjs` and by anyone who corrects an Arabic message (ADR-0048 b). Seeded from the first-run tour (`apps/desktop/ui/src/locales/tour/ar.ftl`). Nobody who reads Arabic has reviewed it yet: a correction here is welcome and wins over the tour.

## Style

- Modern Standard Arabic (الفصحى), addressing one man (masculine singular), as the tour does. Buttons use the imperative: "نزّل نموذجًا".
- The text reads right to left. Names and numbers written in Latin letters stay as they are.
- Digits: Arabic-Indic (٠١٢٣٤٥٦٧٨٩). The thousands separator is ٬ and the decimal separator ٫.
- Dates: the Hijri calendar for Arabic, with the Gregorian calendar as a choice the person can make. Which one is the default for each region is still open, so write dates through the app's date formatting and never as text in a message.
- Layout: the app is mirrored for this language, not redrawn; the rules (direction set once, logical CSS, icons that flip and icons that don't, mixed-direction text, input, fonts, keyboard) are in [#1970](https://github.com/mimshavandi/almend-desktop/issues/1970). Write the message in reading order and leave the layout to the app: no arrows or "left" / "right" in the text (say "next" / "previous" or "start" / "end"), and put no direction marks (U+200E, U+200F) in a message: the draft step refuses invisible characters.
- Quotation marks: « … ».
- The computer is "الحاسوب". A device is "جهاز".
- Keep the length near the English; buttons and labels are noun or verb phrases, not sentences.
- Names stay in Latin letters: Almend, Node, Hugging Face, and keyboard keys (Enter).

## Glossary

| English | Arabic | Note |
|---|---|---|
| model | نموذج | |
| chat | دردشة | |
| message | رسالة | |
| project | مشروع | |
| artifact | أرتيفاكت | transliterated, as the tour does |
| tool | أداة | plural: أدوات |
| approval | موافقة | |
| memory | ذاكرة | the app's memory of the person, not computer memory |
| skill | مهارة | plural: مهارات |
| dictate | أملِ | imperative, as the tour has it |
| Node | Node | keep, in Latin letters |
