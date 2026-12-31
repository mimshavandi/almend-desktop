# Persian (fa): style guide and glossary

Read by `apps/desktop/scripts/i18n-draft.mjs` and by anyone who corrects a Persian message (ADR-0048 b). Seeded from the first-run tour (`apps/desktop/ui/src/locales/tour/fa.ftl`). Nobody who reads Persian has reviewed it yet: a correction here is welcome and wins over the tour.

## Style

- Address the person politely with **شما**, as the tour does. Buttons use the polite imperative: "یک مدل دانلود کنید".
- The text reads right to left. Names written in Latin letters stay as they are.
- Digits: Persian (۰۱۲۳۴۵۶۷۸۹). The thousands separator is ٬ and the decimal separator ٫.
- Dates: the Persian (Jalali) calendar by default. Write dates through the app's date formatting and never as text in a message.
- Layout: the app is mirrored for this language, not redrawn; the rules (direction set once, logical CSS, icons that flip and icons that don't, mixed-direction text, input, fonts, keyboard) are in [#1970](https://github.com/mimshavandi/almend-desktop/issues/1970). Write the message in reading order and leave the layout to the app: no arrows or "left" / "right" in the text (say "next" / "previous" or "start" / "end"), and put no direction marks (U+200E, U+200F) in a message. The zero-width non-joiner (U+200C) is the one invisible character the draft step accepts, for this language only.
- Write the zero-width non-joiner (U+200C) where Persian spelling has it: after the verb prefixes می and نمی (می‌شود), before the plural ها (پروژه‌ها) and before suffixes such as ‌ای and ‌تر.
- Quotation marks: « … ».
- The computer is "رایانه". A device is "دستگاه".
- Keep the length near the English; buttons and labels are noun or verb phrases, not sentences.
- Names stay in Latin letters: Almend, Node, Hugging Face, and keyboard keys (Enter).

## Glossary

| English | Persian | Note |
|---|---|---|
| model | مدل | |
| chat | گفتگو | |
| message | پیام | |
| project | پروژه | |
| artifact | آرتیفکت | transliterated, as the tour does |
| tool | ابزار | |
| approval | تأیید | |
| memory | حافظه | the app's memory of the person, not computer memory |
| skill | مهارت | plural: مهارت‌ها |
| dictate | دیکته | |
| Node | Node | keep, in Latin letters |
