# Role library

Eighteen starter Roles (twenty were approved; two are held back, below) for small teams and individuals, in the Role format of
[ADR-0033](../../docs/adr/0033-roles.md) §1: one `ROLE.md` per folder, front matter
(`name`, `description`, `license`, `skills`, `allowed-tools`, `checks`, `output`, `run`) and the job
description as the body. No new keys, no new schema.

**Status: approved by the owner on 2026-12-19.** The Role
loader is not built yet (ADR-0033 action items), and nothing here is loaded by the app.

| Area | Role | Checks others' work | Run | Writes without asking? | First set |
|---|---|---|---|---|---|
| Research | `researcher` | no | isolated | no (reads only) | **yes** |
| Reviewer | `fact-checker` | yes | isolated | no | **yes** |
| Writing and editing | `editor` | no | inline | saves a file | **yes** |
| Writing and editing | `content-writer` | no | inline | saves a draft | |
| Support | `support-triage` | no | isolated | saves a draft; sending asks | **yes** |
| Sales | `sales-follow-up` | no | inline | saves a draft; sending asks | |
| Marketing | `campaign-planner` | no | inline | no | |
| Finance | `bookkeeper` | no | isolated | proposes entries; posting asks | |
| Finance | `expense-reviewer` | yes | isolated | adds notes only | |
| Operations | `scheduler` | no | inline | creating events and invitations asks | **yes** |
| Operations | `process-documenter` | no | inline | saves a document | |
| Project management | `project-manager` | no | inline | changing shared tasks asks | |
| HR | `onboarding-planner` | no | inline | saves a document and drafts | |
| Data | `data-analyst` | no | isolated | saves to a new file | |
| Documents | `document-analyst` | no | isolated | saves a report | |
| Documents | `presentation-drafter` | no | inline | saves a draft | |
| Code | `code-reviewer` | yes | isolated | no | |
| Security | `security-reviewer` | yes | isolated | no | |

## How the tools are named

`allowed-tools` only narrows (ADR-0033 §1); it never approves anything. Every write, send,
post, pay or delete goes through the normal approval gate, whatever a Role says.

- **Built in today:** `files.read`, `files.save`, `artifact.create`, `knowledge.search`,
  `data.profile`, `data.aggregate`, `calc`. `web.search` and `web.fetch` are the web tools of
  `dn-web`; their capability ids are an open question (see the survey).
- **Connected services (planned families):** `mcp.mail.*`, `mcp.calendar.*`, `mcp.helpdesk.*`,
  `mcp.accounting.*`, `mcp.expenses.*`, `mcp.tasks.*`. These name a kind of service, not a
  vendor. They are meant to match whichever server the person connected. Whether a Role may list a
  tool the person has not connected is an open question. Tools above `Read` are risky (ADR-0033 §3.2), so
  such a Role runs isolated or asks.
- No role needs a particular cloud or model. Roles do not pin a model.

## Files

- `roles/library/<name>/ROLE.md`: the Role.
- `PROVENANCE.json`: for each Role, the sources it was written from and their licences. The
  front matter cannot hold this (unknown keys are refused), so it lives in this file.
- `NOTICE`: the attributions the sources' licences ask for.
- `evals/roles/library-cases.json`: 72 rubric cases, four per Role, in the style of
  `evals/roles/tasks.public.json`. They are **not** part of the frozen 150-task set and are
  not loaded by `dn eval roles`.

Every case is synthetic. Nothing here comes from a real person.

## First set

Ship these five first: `researcher`, `fact-checker`, `editor`, `support-triage`, `scheduler`.

## Held back

`recruiting-screener` and `contract-first-pass` are held back and live in `roles/held/` with
their rubric cases (`evals/roles/held-cases.json`, marked held). They touch people's hiring and
legal decisions and wait for a decision on their safeguards. Tracked in #1151.

## Tools that are not connected

A Role may list a tool the person has not connected. What the app does then is tracked in #1153.

## Licence

Our own Role files in this folder are under the repository's licence (PolyForm Shield
License 1.0.0, see `LICENSE`), shown in each file's `license` key. The sources they were written
from keep their own licences; see `NOTICE` and `PROVENANCE.json`. `skills: []` is deliberate for
now and tracked in #1152.
