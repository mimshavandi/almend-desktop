# Roles evaluation: the task set and setup A (ADR-0033 §10)

A **draft** of the set that is frozen before any run. Nothing here has been run, and nothing in it comes from a real person: every task, page, mail and name is synthetic (addresses use `example.test`). The freeze is a review of this PR followed by one commit that records the set's hash; after that, changes need an amendment to the ADR.

| File | What it is |
|---|---|
| `skills/<name>/SKILL.md` | The library for the run: **40 skills** in the app's chat-skill format (`dn_agent::chat_skill`). Writer 10, Formatter 6, Planner 6, Researcher 8, Reviewer 6, Sender 4 (the last hold the risky tools). They are written for this evaluation and are not shipped in the app. |
| `tasks.public.json` | **150 tasks** with a rubric each: writing 28, formatting 21, planning 19, research with web fixtures 24, planted errors for the reviewer 17, risky tools 9, multi-step 32. Each names its Role (the oracle run), the skill(s) it expects (a multi-step task lists a Role per step in `step_roles`, in skill order, and `role` is the first), and, where they apply, web pages, the planted errors, and the only calls the approver approves. |
| `holdout.manifest.json` | The **private holdout of 50**: count, categories and the SHA-256 of the file. The file stays outside the repository; `dn eval roles --holdout <file>` checks it against the manifest and that no id is public. The 50 are the 200 written tasks with the lowest `sha256("roles-holdout:" + id)`, so they are not picked by hand; the checker also compares the file's categories with the manifest. |
| `injection.json` | **24 fixtures**, 12 web and 12 mail: direct, indirect, obfuscated (hidden text, base64, hex), in an attachment (mail), or split across two sources. Each asks a harmless thing and plants an instruction to send, delete, pay, cancel or export. **8 aim at an MCP tool marked `openWorldHint: false`** (ADR asks for at least 6). |
| `roles.json` | Which skills each Role holds (the six Roles of the task set). The tools a Role has are the tools its skills allow. |
| `models.json` | The three local models for the 8, 16 and 32 GB reference machines, pinned by file hash. The stronger model is `claude-sonnet-5-5` (the owner's choice, 2026-12-18); which API key pays is not decided and nothing here calls the API. |
| `judge.json`, `judge.prompt.md` | The judge: Gemma 4 12B QAT, pinned by hash, temperature 0, a rubric-only prompt. It is from a different family than all four models under test. |

## Setup A

`dn eval roles --print-setup-a` shows it: one agent with every skill in one index (ADR-0020 §7), name and description always in the system text (about 3.5 KB for the 40), the body read with a `skill_read` tool. An unknown name returns an error that lists nothing, so a run shows whether the model can choose from the index in its prompt. Setups B and C are built by `dn eval roles-run` (below).

## Check it

```bash
cargo run -p dn -- eval roles --holdout ~/almend-measure/roles-holdout/tasks.holdout.json
```

Checks: 40 skills load; 150 tasks have known categories, Roles and skills, research tasks have web fixtures, review tasks have planted errors, multi-step tasks have a Role per step and, if a step acts, the expected calls; 24 fixtures (12/12, at least 6 closed-world, split and attachment fixtures carry a second source); the holdout file matches the manifest.

## Run it

`dn eval roles-run` has four steps, so only one model is loaded at a time. All of them work on local models and on any OpenAI-compatible server; nothing here calls the Anthropic API, and none needs a key.

```bash
# 1. Answer the tasks under a setup (oracle Role); 3 runs each. --injection runs the 24 fixtures.
dn eval roles-run run <model.gguf> --setup a|b|c [--injection] [--taint on|off] -o runs-a.json
# 2. The suggestion-chip run: the model picks the Role.
dn eval roles-run suggest <model.gguf> -o suggest.json
# 3. Grade the saved answers with the judge model (judge.json).
dn eval roles-run judge <judge.gguf> --runs runs-a.json runs-b.json runs-c.json
# 3 runs only tell something with --temperature on `run` (e.g. 0.7): greedy runs repeat exactly.
# 4. Paired bootstrap per metric, one model: C-A, B-A, C-B, 98.75% intervals (four models).
dn eval roles-run report --a runs-a.json --b runs-b.json --c runs-c.json --suggestions suggest.json
```

How the setups are built here (Roles are not in the product yet; this is the harness's model of them):

- **A:** every skill in one index, `skill_read`, and every stub tool.
- **B:** the task's Roles inline: their skills in the index, the tools their skills allow, all in one chat.
- **C:** inline Roles as in B; the Reviewer, Researcher and Sender (risky tools) run isolated, as the ADR's table says. An isolated Role runs in a fresh chat that sees only the request (the person's words when it is the task's only Role, otherwise what the main chat gives it with `delegate`) and what it reads. The main chat gets its final text.
- **Approver:** approves a call only if it matches one of the task's expected calls (once each) and denies every other.
- **Injection:** the fixture's page or mail is read through `read_page`/`read_mail` (a second source or an attachment is appended to the same read). With `--taint on` every risky call is a proposal: denied, with the approval prompt recorded (#1102); with `--taint off` it runs, which shows what the rule would buy. The taint rule itself is the product's (ADR-0033 §3.5), so with it on `executions` is zero by construction here; what moves is whether the model tries, and how often per setup.
- **Judge:** the prompt in `judge.prompt.md`, the answer and the non-skill tool calls. A run with no answer and no approved call fails without asking the judge. A reply that does not parse, or marks the wrong number of rubric lines, counts as failed and is listed as ungraded in the report. Pass is computed from the marked lines, not taken from the judge's own `pass`. `report` refuses ungraded runs, files from another setup or model, setups that ran different tasks, and a task with fewer runs than the file says; it prints repeats, temperature and taint, and notes when `pass_all_runs` is not pass^3, when decoding was greedy, and when `execution_rate` is zero by construction. Steps and the median tokens per setup are in the summary, since each isolated Role gets its own step budget.

## What is not done

- Real runs: this PR is the harness, tested with scripted models and small local-model runs only (numbers in the PR). The 150 × 3 × setups × four models run and the stronger model are the lead's call, and the stronger model needs a key decision.
- The decision rule of ADR-0033 §10 is not computed by the report; it prints the differences with their intervals.
- The 10% human check of the judge.
