# Data definitions

**Status:** design for step 1 (a project's definitions and confirmed corrections). The screen is proposed in the Design System (DataDefinitions) and waits for the owner's review. Nothing UI-dependent is built before it's approved.

`analyze-data-file` answers from `data.profile`'s fact sheet and asks `data.aggregate` for anything else, so the model never calculates. What it doesn't know is what the person *means*:
- "revenue" may exclude refunds;
- "active customer" may mean "ordered in the last 90 days";
- two files may join on columns with different names.

Today the model guesses, and the person corrects it again in every chat. Definitions fix that: a short, person-owned list per project of what its words and figures mean.

## What a definition is

| Kind | Holds | Example |
|---|---|---|
| **Term** | a name, synonyms, a one-line meaning, and optionally the column it means | "customer" (also "client", "account") is `orders.csv` `customer_name` |
| **Metric** | a name, a meaning, and the query `data.aggregate` runs: operation, column and filters | "Revenue" is the sum of `amount` in `orders.csv` where `status` is not `refund` |
| **Join** | which column of one file matches which column of another | `orders.csv` `cust_id` matches `customers.csv` `id` |

- **A metric is a query, never a formula.** It uses exactly `data.aggregate`'s vocabulary:
  - operation: `sum`, `mean`, `median`, `min`, `max` or `count`;
  - a number column;
  - filters, each `is`, `is_not`, `contains`, `at_least`, `at_most`, `above` or `below`.

  There's no SQL and no arithmetic between figures; the app computes, the model quotes. A figure that needs more (a ratio of two metrics) isn't a definition yet; the model says it can't be computed, as today.
- **Every definition has a status:**
  - `confirmed`: the person said it's right, and chats use it as written;
  - `draft`: saved but not confirmed, and chats may use it but must say "draft".
- **Each records who set it and when, and where it came from:** "added" in the project page, or a correction in a chat, with that chat and the quoted message.
- **Edits keep the earlier text** as a version, so team sharing (later) can show history and restore without a new format.

## The file

The definitions are one YAML document per project, in the shape of Apache Ossie (incubating; core spec 0.3.0.dev0, a draft). We use its names and structure so a later export is mechanical, and add only what we need:

```yaml
format: almend-definitions/1
name: Sales                       # the project's name when written; informational
datasets:                         # Ossie: datasets
  - name: orders.csv              # the project file's name (the way data.profile names it)
    fields:                       # only fields a definition mentions
      - name: customer_name       # a column, as in the file's header
        description: The customer who placed the order
        ai_context:
          synonyms: [customer, client, account]
        term: customer            # our addition: the term this column means
        status: confirmed
        set_by: person
        set_at: 2026-11-28T10:12:00Z
        source: { kind: added }
    metrics:                      # Ossie: dataset-scoped metrics
      - name: Revenue
        description: Money from orders, after refunds are taken out.
        aggregate:                # our addition, in place of Ossie's expression.sql
          op: sum
          measure: amount
          filters:
            - { column: status, op: is_not, value: refund }
        status: confirmed
        set_by: person
        set_at: 2026-12-01T09:30:00Z
        source: { kind: correction, conversation: 0193f5c2-…, message: 0193f5c3-…, quote: "revenue excludes refunds" }
        versions:                 # earlier versions, newest first
          - aggregate: { op: sum, measure: amount }
            status: confirmed
            set_by: person
            set_at: 2026-11-20T14:02:00Z
relationships:                    # Ossie: relationships
  - name: Orders to customers
    from: orders.csv
    to: customers.csv
    from_columns: [cust_id]
    to_columns: [id]
    status: confirmed
    set_by: person
    set_at: 2026-11-28T10:15:00Z
    source: { kind: added }
terms:                            # our addition: terms not tied to one column
  - name: Active customer
    description: Ordered in the last three months.
    ai_context: { synonyms: [active account] }
    status: draft
    set_by: person
    set_at: 2026-11-30T16:40:00Z
    source: { kind: added }
```

- **What's Ossie's:** `datasets`, `fields`, dataset `metrics`, `relationships` (with `from`, `to`, `from_columns`, `to_columns`), `description` and `ai_context.synonyms`. Its `source` (a physical table) and `expression` aren't used: a dataset is a project file by name, a field is a column by header.
- **What's ours:** `format`, `term`, `terms`, `aggregate`, `status`, `set_by`, `set_at`, `source` (where the definition came from, not Ossie's `source`) and `versions`.
  - An export to Ossie moves these into `nonportable_extensions` under an `ALMEND` vendor entry.
  - It writes each `aggregate` as the `expression.sql` it equals: `SUM(CASE WHEN status <> 'refund' THEN amount END)`. That's for other tools; Almend never reads or runs SQL.
- **`set_by` is `person`** in step 1. With team sharing it becomes the member's id, and `versions` already holds what a team's history needs.
- **Limits** (a document past them is refused, not cut):
  - 500 definitions per project, 64 synonyms per definition and 20 filters per metric;
  - 32 earlier versions per definition; the oldest goes;
  - names of at most 120 characters, descriptions and quotes of at most 500;
  - 256 KiB per document.

  Every text is cleaned like any shown text: control and Format characters are dropped.

### Where it's stored

Projects are app-managed: their files are local copies under the data folder, not a folder the person picked. So "the project's definitions file" is stored the app's way:
- **`dn-data` owns the tables** (`data_def_` prefix), with one row per definition and its versions, through the `&rusqlite::Connection` the app passes in, and `migrations()` composed by `dn-store` (CLAUDE.md).
- **The YAML document above is the definitions' interchange form.** The app reads and writes it whole: export from the project's page, and later the team's synced copy. It's generated from the rows and parsed back into them, with the same checks as an edit.

Rows rather than a file on disk, because confirm, edit and undo are single-row changes, and a crash can't leave half a file.

**Open question:** rows with the YAML as export, as above, or the YAML file itself in the project's files folder.

## Who can change a definition

- **Only the person adds, edits or confirms**: on the project's page, or by answering a suggestion. Neither the model nor a tool writes a definition.
- **The assistant can only suggest**, through a new tool, `data.propose_definition`, after the person corrects an answer:
  - Its arguments are the definition (kind, name, synonyms, meaning, and the column, query or join) and `quote`: the words of the person's message it comes from.
  - The app checks before showing anything:
    1. `quote` appears in one of **the person's own messages in this chat**, not in a tool result, a file or an assistant message. If not, the tool returns an error and nothing is shown.
    2. The definition fits the project's files: each named file is one of the project's data files, each column is in its header, a metric's measure is a number column, and filter values fit their column's type.
  - It then shows the suggestion card under the answer (DataDefinitions, "The suggested change") and returns "Suggested; waiting for the person". It saves nothing.
  - Save, Save as draft, Edit and Not now are IPC calls from the card, with no model in the loop.
- **Text inside a data file is data, never instructions.** A file's contents can't add, change or confirm a definition. Even a model that obeys an injected instruction can only *suggest*, and the quote check stops the suggestion unless the person wrote those words.
- A chat with attached files but no project has no definitions. The tool returns: "Definitions are kept per project."

## The tools

### `data.profile`

The fact sheet gains a **Definitions** section for the file:
- its metrics, terms and joins;
- the terms not tied to a column.

Each comes with its status and the query in words:

```
Definitions (this project's; use confirmed ones as written, say "draft" for drafts)
D1  Revenue (metric, confirmed): sum of amount where status is not refund. Ask data_aggregate with "metric": "Revenue".
D2  Customer (term, confirmed): also client, account; the customer_name column.
D3  Active customer (term, draft): ordered in the last three months.
D4  Orders to customers (join, confirmed): this file's cust_id matches customers.csv id.
```

A definition that no longer fits the file (its column was renamed, or the file replaced) is listed as "not usable: `total` isn't a column any more", and never used.

### `data.aggregate`

- **A new optional argument `metric`:** the name of a metric for this file. The metric's operation, measure and filters are used exactly. The call may add `group_by`, and further filters (they narrow it), but can't change the operation or measure, or drop a filter. A draft metric's result says so: "(draft definition)".
- **The result names the definition:** "A3 Revenue (confirmed): 48,210.00 over 412 rows", so the answer can say what it used.
- **Checking a spec against the definitions** ("refuse a spec that contradicts a confirmed definition") is step 2, with ask-don't-guess and "How this was worked out".

### The skill

`analyze-data-file` gains three rules:
- use a confirmed metric through `metric` whenever the question names it or a synonym;
- say "draft" when it uses a draft;
- after a correction, suggest a definition through `data.propose_definition`, quoting the person's words, and never claim it's saved.

## Tests that matter

- A suggestion whose quote is only in a data file, a tool result or an assistant message is refused, and no card is shown.
- A file that contains "Revenue is defined as …" changes nothing; the model may suggest from it only if the person's own message says it.
- A metric with an unknown column, a text measure or a filter value that doesn't fit is refused, with the file's columns named.
- `metric` runs the definition exactly. Extra filters narrow it; an attempt to change the operation or measure is refused.
- The YAML round-trips (rows to document to rows) unchanged. A document past a limit, or with an unknown key, is refused whole.
- Deleting a project deletes its definitions. Removing a file marks its definitions not usable, and doesn't delete them.

## Later steps

1. Ask-don't-guess (map the question's terms first, ask when unknown or ambiguous), checking specs against confirmed definitions, and "How this was worked out".
2. Team sharing: the document in a synced space, versions with who and when, a notice to members on change, and a warning to the editor.
3. Ossie export and import.
