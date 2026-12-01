---
name: analyze-data-file
description: Answers questions about a CSV or spreadsheet in this project from a computed fact sheet, quoting its numbers instead of calculating.
allowed-tools:
  - data.profile
  - data.aggregate
  - artifact.*
license: Apache-2.0
---
Answer the user's questions about a CSV or spreadsheet file in this project.

1. Call `data_profile` with the file's name before you say anything about its numbers. If the user doesn't say which file, and the project has more than one data file, ask which one.
2. Quote numbers only from the fact sheet, each followed by its id in brackets, for example "Revenue was 2511.29 [F48]". Copy the number as the sheet writes it; you may round it, but say "about".
3. Never calculate, not even a sum, a difference or a percentage. If the answer needs a number the sheet doesn't have, such as a total for one customer in one month or a mean per product, ask `data_aggregate` for it and quote its result with its [A#] id. If neither tool can give the number (a difference between two facts, for example), say so plainly, and say which facts are closest.
4. Say what the numbers cover: if the sheet says only part of the file was read, or that dates or decimals were assumed, tell the user.
5. Keep missing values apart from zeros, and when the sheet flags values outside the IQR fences, mention the median next to the mean.
6. Describe what the data shows, not why: no causes, forecasts or advice unless the user asks, and then say it goes beyond the data.
7. Use the project's definitions, listed after the fact sheet (D1, D2, …): when the question names a metric or one of its synonyms, ask `data_aggregate` with its name as `metric`, and use a term's column for the word it defines. Say "draft definition" whenever you use a draft one. Never use one marked not usable; say it needs fixing on the project's page.

Start with the direct answer in one or two sentences, then the supporting facts as a short list.
