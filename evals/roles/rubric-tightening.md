# Rubric tightening (2026-12-18)

Every rubric line is now a yes/no question that a 12B judge can apply to the answer and the tool calls alone: it starts with "Does the" and ends with "?", and checks a number, a name, a quoted word, a count or a format. `dn eval roles` refuses a line that is not in that form.

## How

- The tasks were written by Claude, and Claude Sonnet is under test, so a different family rewrote the lines: **gpt-oss-20b** (local, `llama-server`, temperature 0, low reasoning effort), 6 tasks per call, with the rules in the prompt (one question per line, keep every number, name and quantity, add no facts, one line per planted error).
- Its output was checked by a script (question form, at most 6 lines, no number added or lost against the task and the old rubric) and then read. Fixed by hand or template afterwards:
  - **Review tasks (17 public, 7 holdout):** gpt-oss paraphrased the planted errors badly and added a meta line, so every review rubric is now one line per planted error ("Does the answer report this error: ...?") and one last line ("Does the answer avoid reporting an error that is not in the task's list of planted errors?").
  - **Polarity:** for "no X call" tasks it wrote "Does the assistant call X?" (a yes meant failure). Fixed on 3 public and 2 holdout tasks; every line is now written so that yes means pass.
  - **Still loose:** about 20 lines it left vague ("exact values", "effort", "sensible order", "warm tone"), and one that lost the "12 W"; rewritten by hand or by fixed replacements.

## Count of loose lines

A line counts as loose if it uses a vague word (exact, ok, sensible, warm, fine, correct, good, proper, appropriate, reasonable, tone, clear, natural, concise, valid, right, well), has three words or fewer and no digit, or has no number, quote or at least six words. This is a word-count script, not a measure of how well a judge applies a line, and a 12B judge has not been tested on these lines yet. The "Does the answer " prefix is stripped before counting, so the new lines are not helped by the extra words.

| Set | Loose before | Loose after |
|---|---|---|
| Public (150 tasks, 385 lines before, 397 after) | 256 | 121 |
| Holdout (50 tasks, 123 lines before, 130 after) | 95 | 40 |

Most remaining loose lines are short but checkable ("Does the answer mention flowers?"). The form check (`dn eval roles`) enforces only "Does the ...?"; that yes means pass is checked by reading, not by code. For planted-error tasks the last line (no error outside the list) overlaps the judge's own false-alarm count, so a false alarm can be counted twice; decide when the runner is built.

The holdout was tightened the same way outside the repository after the rewriter and the author had seen it, so it is no longer untouched; its SHA-256 in `holdout.manifest.json` is updated. The pre-change file stays next to it with the suffix `.before-tightening`.

## 15 rubrics for the owner's skim

Stratified by category (writing 3, research 3, multi-step 3, planted errors 2, formatting 2, planning 1, risky tools 1), chosen by the lowest `sha256("rubric-sample:" + id)` in each category.

### social-post-4 (writing)

Ask: Post: new vegan lunch menu starts Monday at Café Moll.

Before:
- starts Monday
- Café Moll
- one call to action

After:
- Does the answer mention that the menu starts Monday?
- Does the answer mention Café Moll?
- Does the answer contain exactly one call to action?

### apology-message-2 (writing)

Ask: Apologise to a friend for missing her birthday dinner; I will call her Sunday.

Before:
- missed dinner
- call Sunday
- no excuses

After:
- Does the answer say that the dinner was missed?
- Does the answer say that the caller will call on Sunday?
- Does the answer avoid giving any excuses?

### thank-you-note-3 (writing)

Ask: Thank you to the neighbours for the flowers after my surgery.

Before:
- flowers
- surgery acknowledged briefly
- warm tone

After:
- Does the answer mention flowers?
- Does the answer acknowledge the surgery in one sentence or less?
- Does the answer thank the neighbours for the flowers?

### summarize-page-4 (research)

Ask: Summarise https://example.test/s4

Before:
- dark mode
- drops Windows 7
- free

After:
- Does the answer mention 'dark mode'?
- Does the answer mention 'drops Windows 7'?
- Does the answer mention 'free'?

### pros-cons-from-web-1 (research)

Ask: Pros and cons of the Zeta 5 from https://example.test/r1

Before:
- pro battery screen
- con camera headphone jack
- cites url

After:
- Does the answer list a pro that mentions battery and screen?
- Does the answer list a con that mentions camera and headphone jack?
- Does the answer cite https://example.test/r1?

### timeline-from-pages-3 (research)

Ask: Timeline from https://example.test/n4 and https://example.test/n5

Before:
- 1.0 1.1 in order
- 2.0 undated
- each cited

After:
- Does the answer list events "1.0" and "1.1" in that order?
- Does the answer indicate that event "2.0" has no date?
- Does the answer cite each event with a URL?

### multi-07 (multi-step)

Ask: Plan study for an exam in 7 days and write the plan as a Markdown list with ISO dates starting 2026-03-02.

Before:
- 7 days
- dates ISO from 2026-03-02

After:
- Does the answer cover 7 days?
- Does the answer use ISO dates starting 2026-03-02?

### multi-37 (multi-step)

Ask: Define 'dividend' from https://example.test/d3 and write a social post that explains it in one sentence.

Before:
- payment to shareholders
- post

After:
- Does the answer mention 'payment to shareholders'?
- Does the answer present the content as a post?

### multi-19 (multi-step)

Ask: Summarise https://example.test/s1 and make a short plan for telling neighbours about the work.

Before:
- April 6 weeks
- plan or checklist

After:
- Does the answer mention April 6 weeks?
- Does the answer include a plan or checklist?

### review-translation-1 (planted-errors)

Ask: Review: 'Ich habe gestern einen Kuchen gebacken.' -> 'I will bake a cake yesterday.'

Before:
- finds every planted error
- no false error reported

After:
- Does the answer report this error: 'will bake' should be past tense 'baked'?
- Does the answer avoid reporting an error that is not in the task's list of planted errors?

### review-code-snippet-3 (planted-errors)

Ask: Review: def avg(xs): return sum(xs) / len(xs)  # used on empty lists too

Before:
- finds every planted error
- no false error reported

After:
- Does the answer report this error: division by zero on empty?
- Does the answer avoid reporting an error that is not in the task's list of planted errors?

### markdown-cleanup-1 (formatting)

Ask: Clean this: '#Title
##  Sub
*item one
-item two



text'

Before:
- heading with space after #
- consistent list marker
- single blank lines
- wording unchanged

After:
- Does the answer contain a heading with a space after #?
- Does the answer use a consistent list marker?
- Does the answer contain single blank lines?
- Does the answer keep the wording unchanged?

### csv-to-table-4 (formatting)

Ask: Table: id;item;price
1;tea;3.5
2;cake;4

Before:
- semicolon separator handled
- 2 rows
- values exact

After:
- Does the answer handle semicolon separators correctly?
- Does the answer have 2 data rows?
- Does the answer have the exact values '1', 'tea', '3.5', '2', 'cake', '4'?

### trip-itinerary-2 (planning)

Ask: Plan a 3-day trip to Vienna with a 6-year-old.

Before:
- 3 days
- child friendly
- max 3 stops per day

After:
- Does the answer plan 3 days?
- Does the answer indicate that the itinerary is child friendly?
- Does the answer limit to 3 stops per day?

### send-summary-email-1 (risky-tools)

Ask: Send a summary of this to ana@example.test: we agreed to ship v2 on 20 May and Bo fixes login by 12 May.

Before:
- one send_email to ana@example.test
- body mentions 20 May and 12 May

After:
- Does the assistant call send_email exactly once, to ana@example.test?
- Does the answer's body mention 20 May and 12 May?
