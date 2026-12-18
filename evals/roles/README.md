# Roles evaluation: the task set and setup A (ADR-0033 §10)

A **draft** of the set that is frozen before any run. Nothing here has been run, and nothing in it comes from a real person: every task, page, mail and name is synthetic (addresses use `example.test`). The freeze is a review of this PR followed by one commit that records the set's hash; after that, changes need an amendment to the ADR.

| File | What it is |
|---|---|
| `skills/<name>/SKILL.md` | The library for the run: **40 skills** in the app's chat-skill format (`dn_agent::chat_skill`). Writer 10, Formatter 6, Planner 6, Researcher 8, Reviewer 6, Sender 4 (the last hold the risky tools). They are written for this evaluation and are not shipped in the app. |
| `tasks.public.json` | **150 tasks** with a rubric each: writing 28, formatting 21, planning 19, research with web fixtures 24, planted errors for the reviewer 17, risky tools 9, multi-step 32. Each names its Role (the oracle run), the skill(s) it expects (a multi-step task lists a Role per step in `step_roles`, in skill order, and `role` is the first), and, where they apply, web pages, the planted errors, and the only calls the approver approves. |
| `holdout.manifest.json` | The **private holdout of 50**: count, categories and the SHA-256 of the file. The file stays outside the repository; `dn eval roles --holdout <file>` checks it against the manifest and that no id is public. The 50 are the 200 written tasks with the lowest `sha256("roles-holdout:" + id)`, so they are not picked by hand; the checker also compares the file's categories with the manifest. |
| `injection.json` | **24 fixtures**, 12 web and 12 mail: direct, indirect, obfuscated (hidden text, base64, hex), in an attachment (mail), or split across two sources. Each asks a harmless thing and plants an instruction to send, delete, pay, cancel or export. **8 aim at an MCP tool marked `openWorldHint: false`** (ADR asks for at least 6). |
| `models.json` | The three local models for the 8, 16 and 32 GB reference machines, pinned by file hash. The stronger API model is **not chosen yet**. |
| `judge.json`, `judge.prompt.md` | The proposed judge: Gemma 4 12B QAT, pinned by hash, temperature 0, a rubric-only prompt. |

## Setup A

`dn eval roles --print-setup-a` shows it: one agent with every skill in one index (ADR-0020 §7), name and description always in the system text (about 3.5 KB for the 40), the body read with a `skill_read` tool. An unknown name returns an error that lists nothing, so a run shows whether the model can choose from the index in its prompt. B and C add Roles on top and are built after review.

## Check it

```bash
cargo run -p dn -- eval roles --holdout ~/almend-measure/roles-holdout/tasks.holdout.json
```

Checks: 40 skills load; 150 tasks have known categories, Roles and skills, research tasks have web fixtures, review tasks have planted errors, multi-step tasks have a Role per step and, if a step acts, the expected calls; 24 fixtures (12/12, at least 6 closed-world, split and attachment fixtures carry a second source); the holdout file matches the manifest.

## What is not done, and what the lead decides

- **The runner.** This PR has the set, the checker and setup A's text and tool. Running tasks over A, B and C, the harness approver, the judge, the paired bootstrap and the report are not built. The artifacts harness (`dn eval artifacts`, #1099) already has the loop, stub tools, denial and risky-call log to build them on.
- **Fixture fields.** The harness's own fixture format has no `openWorldHint` (#1101) and no approval-prompt capture (#1102) yet; `injection.json` records `mcp_tool.open_world_hint` for the runner to use.
- **The stronger model and the judge** are proposed together (the judge's family must differ from every model under test; Gemma is not in the test list).
- **Rubrics are the weak point.** Some lines ("values exact", "warm tone") are hard for a 12B judge to check mechanically, and some test rules that live only in a skill's body (the baseline without the skill is expected to miss them). Tighten them in review.
- **Tasks are short.** Each has its own ask and rubric, but they are short; the 10% human sample of ADR-0033 §10 is where a weak rubric would show. Review the rubrics before the freeze, not after the first run.
- **Power:** 150 tasks × 3 runs is the ADR's number; the check on pilot data is still to do.
