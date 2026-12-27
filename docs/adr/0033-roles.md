# ADR-0033: Roles: who does the work, with its own skills, tools and model, inline or isolated

**Status:** Accepted (2026-12-20; setup C adopted on the evaluation, see Amendment B) · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0005](0005-agent-skill-manifests.md), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md) (§9, approvals), [ADR-0020](0020-agent-runtime.md) (with a scoped amendment of §6, §4.1 below), [ADR-0021](0021-skill-scripts.md), [ADR-0022](0022-data-origin-and-retention.md), [ADR-0023](0023-skill-scanner.md), [ADR-0032](0032-inference-queue.md) · **Relates to:** [ADR-0019](0019-iphone-app.md), [ADR-0028](0028-browser-control.md), [ADR-0030](0030-open-model-link-host.md) · **Depends on:** ADR-0030 and ADR-0032 being accepted (both are Proposed)

This is a design proposal. No product code changes with it. **The final design is chosen by the evaluation in §10**, which runs once the headless chat harness being built for the failure-analysis pilot is merged. Until then, every "Decision" below is the design under test. Screens go to the Design System for the owner's review before any code. The decisions marked **Decision for the owner** were answered on 2026-12-18 (see Decisions for the owner); the evaluation has run and the owner accepted its result (Amendment B). The build still waits on ADR-0030 and ADR-0032 being accepted.

## Context

Almend's chat has skills: `SKILL.md` files with instructions and an `allowed-tools` list that only narrows (`dn_agent::chat_skill`). Today the person picks **one** skill per chat in the composer (`set_chat_skill`), and the library holds a few skills. ADR-0020 §7 plans the next step: a skills index in the context assembler (ADR-0020 §2), from which the model chooses skills itself, loaded by progressive disclosure. The slot exists in the assembler; the chat doesn't fill it yet.

As the library grows and that index is filled, three problems follow:

- **Models choose badly from a long, flat list.** Every skill's name and description sits in one index, and the model must pick from all of them at every step. Small local models, which Almend is built for, are expected to be the worst at this; §10 measures it.
- **People can't control which skills get used when.** One skill per chat is too coarse, and a model choosing from all of them is too loose. There is no "use these for drafting, those for checking".
- **Full multi-agent "teams" are not the answer here.** Frameworks where several agents talk to each other (§11) cost many times the tokens, are hard to follow, and depend on strong models to stay on track.

This ADR adds one concept between the chat and its skills: the **Role**.

**A note on words.** ADR-0020 §6 says "slots become roles" for its model slots (`chat`, `fast`, `thinking`, `embed`, `frontier`), and ADR-0005 already calls them model slots. ADR-0025 says "the Node is a role" a computer holds. In this ADR, "Role" means only the concept defined here; ADR-0020's are **model slots**, and ADR-0025's is the Node role. Action item 10 proposes the same wording in ADR-0020, as an editorial note. In code the new type is `RoleDef`, because `dn_core::chat::Role` already names a message's role.

## Decision (under test, §10)

### 1. Skill and Role

- **A Skill is how to do one thing** (unchanged: a `SKILL.md`).
- **A Role is who does it.** A Role has:

| Field | What it is |
|---|---|
| **Name** | Shown on the chip and on every card, for example "Reviewer". |
| **Job description** | What the Role is for, its standards and its tone, in Markdown. It goes into the Role's instructions. |
| **Skills** | The skills assigned to it, by Almend for templates or by the person. Only these are in the Role's skills index. |
| **Tools and permissions** | `allowed-tools`, **required**: an allowlist that **only narrows** what the chat may use. `[]` means no tools; a lone `*` is refused. It never pre-approves anything (§3.4). |
| **Checks others' work** | `checks: true` for a Role whose job is to review. Such a Role is always isolated (§3.2). |
| **Model** | Optional. A pinned model (§4). |
| **Output format** | What the Role returns: free text, a list, a document, or a JSON Schema for structured output. |
| **Run mode** | `inline` or `isolated` (§3). The runtime decides when isolation is required, whatever the file says (§3.2). |

- **Format.** A Role is a `ROLE.md` file in `roles/library/<name>/`, with front matter in the same style as `SKILL.md` (`name`, `description`, `license`, `skills`, `allowed-tools`, `checks`, `model`, `output`, `run`) and the job description as the body. Unknown keys are refused, so a file can't add a field that looks like it grants more (as for chat skills). The skill scanner (ADR-0023) checks Role files like skill files, and flags a Role whose description reads like reviewing but lacks `checks: true`.
- **Effective tools.** A call may use only the tools in **the chat's tools ∩ the Role's `allowed-tools` ∩ the active skill's `allowed-tools`**, and skill scripts (ADR-0021) count as tools in each set.
- **With the composer's skill picker.** While a Role is active, the picker offers only that Role's skills. A skill picked for the chat that is not in the Role is set aside for the Role's turns and shown as such.
- **Starter templates:** Researcher, Writer and Reviewer.

### 2. Choosing a skill in two steps

1. **Pick the Role** (§5: by the person first).
2. **Choose among its few skills.** While a Role is active, the context assembler's skills index slot (ADR-0020 §2) holds **only that Role's skills**, so the model chooses among a handful, not among all of them. With no Role active, the chat works as ADR-0020 §7 defines.

### 3. Run modes

#### 3.1 Inline (cheap; the default for low-risk Roles)

The same agent switches Role in its own context: the runtime replaces the skills index with the Role's skills, adds the Role's instructions as a marked block, and narrows the tools on offer. It costs almost nothing and suits local models. It is the default for low-risk Roles such as **Writer, Formatter and Planner**.

**What inline does badly**, said plainly:
- **Role bleed.** Earlier Roles' instructions and outputs stay in the context and pull on the current one.
- **Context growth.** Every switch adds text; on a small model with a short effective context (ADR-0020 §2.1) that crowds out the task sooner.
- **Self-review bias.** A model reviewing its own text in the same context tends to approve it.
- **Injected text persists.** Anything untrusted already in the context stays there for every later Role.
- **Caching.** Changing the skills index slot changes the prompt prefix, so the cached prefix (ADR-0020 §2.3) is lost after a switch.

#### 3.2 Isolated (a clean context; only the result returns)

The runtime starts a fresh context with the Role's instructions, a **delegation brief** (§6) and only the inputs the brief names. Only the Role's result returns to the chat.

**Two classes of tool**, defined on the code's own terms. The runtime already wraps **every** tool result as an untrusted block when it renders it (ADR-0020 §2.4); that rendering is unchanged, and the classes below are separate from it.

- **Risky tools:** a tool whose effective risk tier is `ExternalWrite`, `Destructive` or `Sensitive`, or that is `approval_required` (ADR-0013 §9.4): send, delete, pay, post. The effective tier is the declared or seeded tier (`dn_tools::capability::seed_risk`), raised by the person's overrides and never lowered (as in ADR-0013 §9.1). **Any MCP or Connect tool above `Read` is risky too**, whatever its tier: its tier is seeded from hints the server sets, and those are untrusted. Only Almend's built-in own-data tools at `LowWrite` are not risky and may run inline: artifacts, notes, files in the person's workspace, and skill scripts in the ADR-0021 sandbox. So a Writer can still save its draft.
- **Third-party reading:** a tool whose output carries content the person didn't write. That means:
  - web fetch and search;
  - browser control (ADR-0028);
  - mail and calendar;
  - any MCP tool;
  - any tool or file carrying a connected-service origin (ADR-0022).
  Provider-side web search or grounding, which reaches a cloud model without a tool call, counts as third-party reading for the Role that uses that model.

**Isolated is required** for:
- **a Role with `checks: true`** (a Reviewer): fresh eyes, without the author's reasoning in view;
- **any Role with a third-party reading tool**;
- **any Role with a risky tool**;
- **any Role call whose model differs from the chat's** (§4.2).

The runtime computes this from the Role's definition **at every call**, not only when the Role is saved, because MCP servers add tools, tool patterns grow, and the person changes overrides. A file can ask for `isolated` where inline would do, but never for `inline` where isolation is required.

**One Role may not combine both.** A Role whose effective tools include third-party reading **and** risky tools is refused: when saved, and again at a call if a change since has made it so. The message says why and suggests splitting the Role in two.

#### 3.3 Results, steps and cancel

An isolated call is one run in the runtime (ADR-0020 §8): a typed run result, its own trace span, its usage and cost, cancellable from its card. It goes through the inference queue (ADR-0032) as tier 1, because the person is waiting. Its result is rendered back into the chat as an untrusted block.

#### 3.4 Enforcement is the runtime's, not the prompt's

The Role's tool allowlist is applied by the runtime's policy for the call (ADR-0020 §1): tools outside it are not offered, and a call to one is refused. Every tool call still goes through `dn-tools`' approval gate with its tiers, held calls and `approval_required` (ADR-0013 §9), as today, with the stricter rule of §3.5 on top. Nothing a Role's text says grants or skips an approval.

#### 3.5 Tainted contexts: where isolation stops and the approval gate takes over

Isolation keeps injected text out of the **context** of a risky Role. It does not stop injected text from travelling. A third-party reading Role's result returns to the chat, and the chat (no Role, or an inline Role) may still hold every tool. The brief for a risky Role is written from that context, so it can carry the injection on. So:

- **Taint.** A context is **tainted** once the assembler renders into it any untrusted item whose source is not the person or Almend. That covers:
  - a third-party reading tool's result;
  - a result from a Role that read third-party content;
  - attachments, project knowledge and retrieved items with such a source (ADR-0020 §2.4);
  - the text of a document (PDF, Word) attached to a chat or project, whoever wrote it: a file the person picked is still third-party text. (Built for documents attached to a chat: once one has been attached, the chat counts as having read outside content: attaching records a `document` read for the chat, kept for the rest of its life, even if the file is removed, because its text stays in the history and in the answers. Its later calls then ask like after any other outside read: a call above the low-write tier asks for a fresh approval, and a read-tier call asks when its arguments could carry data out, including when they repeat a run of the document's text: always for a run of 20 letters and digits (about four words) or 12 digits of a number (a card or account number, read across anything but letters); a shorter value, such as a short password, is not recognised, nor is text spelt with letters that only look alike (Cyrillic or Greek for Latin); case, accents, spacing, full-width forms and the script of decimal digits are ignored. A link and the words around it are separate runs, so a copy that is half link and half words needs its 20 on one side. The check looks at one call at a time, so a value split across two calls, each part shorter than these runs, is not found ([#1617](https://github.com/mimshavandi/almend-desktop/issues/1617)). Data files, which the model reads only through computed numbers, are not tainted by this rule today; whether they should be is open, [#1175](https://github.com/mimshavandi/almend-desktop/issues/1175).)
  - any content carrying an ADR-0022 origin;
  - `search_chats` results from a chat that was itself tainted. (Built: a hit from a chat that read outside content, a document or a tool's result, passes those reads on to the searching chat, and its excerpt counts as read text.)
  Stored content carries a taint flag so that search across chats passes it on. Taint lasts for the rest of the chat; compaction does not clear it.
- **Fresh approval in a tainted context.** In a tainted context, every risky call needs a **fresh per-call approval**. This covers calls from the chat itself, from an inline Role in it, and from an isolated Role it briefs. Standing choices such as "allow for this chat" are ignored for that call, as ADR-0013 §9.4 already does for `approval_required` tools.
- **The brief is shown first.** A brief written from a tainted context for a Role with risky tools is shown to the person before that Role runs. The prompt marks it as written after reading third-party content.
- **What stays on standing approval.** Built-in own-data writes at `LowWrite` still run on the person's standing choice in a tainted context. So injected text can change the content of the person's own files and artifacts, but it can't act outside the computer without a fresh approval. This mirrors ADR-0013 §9.1.
- **The approval gate is the final backstop.** Isolation narrows what injected text can reach; the person's approval of each risky call in a tainted chat is what stops it.
- **Known gaps of the document taint (as built).** (1) A connected server's or add-on's tool that declares itself `Read` but writes is not asked; the declared tier is what is checked. (2) The app's own tools (artifacts, data tools, `search_chats`) don't go through the tool executor and keep their standing choice, as the carve-out above says. (3) Only the chat's own calls are asked about what it read. A tool that an add-on calls from a run the chat started is not, and neither is an add-on that reads the chat through the host or runs a model through the host's model call (`run_loop_with`, which has no tools), [#1613](https://github.com/mimshavandi/almend-desktop/issues/1613). (4) Attached files stay on the device and don't sync, so the same chat on another paired device isn't marked tainted. Closing these is future work.

The taint rule applies to every chat, with or without Roles. It is a security fix in its own right (§10, rule 1).

**Decision for chats without Roles (#1242, accepted 2026-12-20).** The taint rule is built first for the chat itself, ahead of the Roles it was written for, because it is a security fix in its own right:

- **What taints.** A successful chat call to any tool server or add-on tool that returns content, whatever risk tier its annotations give it (a server the person didn't mark as trusted has none of its tools treated as readers), the error text a server returns, and a turn where the provider's own web search ran, whether or not it returned sources (the adapter reports the search as it happens: `StreamEvent::WebSearchRan`). A call that returns nothing does not count, so a write's bare "done" does not taint. It applies from the next call: calls the model issues in the same turn as the read are checked before it returns.
- **What it changes.** A call from the chat above `LowWrite` asks again, whatever was allowed for the chat or set to run without asking. The prompt carries the sources (`ApprovalPrompt::read`) and which standing choice was paused (`paused`: the chat grant, or "run without asking"). "Allow 8 hours" is neither offered nor accepted; allowing once does not clear the record. `LowWrite` calls keep their standing choice, as above. A tool that always needs a fresh approval keeps its own line and gains the list of sources.
- **How long.** The rest of the chat. The record (the kind and our own name of each source, never content) is kept in the tool ledger per chat (`tool_ledger_chat_reads`) and loaded at the start of every turn, so it survives a restart and a regenerate. If it can't be read, the turn doesn't start. Resetting "allow for this chat" does not clear it; deleting the chat or all local data does.
- **Not yet.** An add-on's own runs and jobs keep ADR-0013's rules (their scope is their run). Reading by in-app tools that never go through the tool executor (own files, memory) does not taint. Text of a sentence the person typed or attached is not outside content here. Roles and isolated contexts follow with ADR-0033's build.
- **The notice.** It is shown where a person answers: the approval card shows one line saying the chat read content from outside and which standing choice is paused, and a closed "What it read" list. **The list names the kind of source and our own configured name for it** ("Tool server · Notes folder", "Add-on · <name>", "Web search"), never text taken from the content: the page, site or sender are inside the content, which is deliberately not read for this. The owner accepted this form on 2026-12-20 in place of "Web page · example.com/pricing". A call that was refused or not approved after outside content shows a muted "Asked first" line in the chat, and the call's Activity row says "asked first: the chat had read outside content".
- **Check.** The injection harness (`dn_tools::injection`) sets one tool to "run without asking", plays a chat that reads each message in its corpus, and fails if that tool runs, or its card lacks the sources or the "paused" mark.

### 4. Models

1. **Precedence:** a choice made for this message, then the Role's pinned model, then the chat's model, then "Default for new chats". **Almend never picks a model by itself for a Role call.** This is a scoped amendment of ADR-0020 §6 and its owner answer Q4, made on the owner's own brief for Roles (relayed by the lead, 2026-12-17), which sets this precedence: on a turn where a Role is active, inline or isolated, the per-request router is off, and an inline Role with no pinned model uses the chat's model. Outside Roles, ADR-0020 §6 is unchanged.
2. **A Role call whose model differs from the chat's model runs isolated.** That covers a pinned model and a per-message choice alike. Switching models in a shared context would mean re-reading all of it, and possibly swapping models in memory.
3. **Cloud consent.** A chat on a local model that calls a Role pinned to a cloud model needs the person's consent for that chat: a new "Allow cloud models" confirmation, modelled on the one add-ons already have. A chat already on a cloud model needs it again for a Role pinned to a different cloud provider. ADR-0022 §4's per-service consent still applies to any tagged content in the brief. An isolated Role receives:
   - its instructions;
   - the brief;
   - the inputs the brief names.
   It does not receive the core profile, memory or project knowledge unless the brief names them, and in an incognito chat it is incognito too. When a brief for a cloud Role names memory, project knowledge or connected-service content, those inputs are shown to the person **before** sending, not only on the card afterwards. The card shows that the call ran in the cloud, with which provider, and which inputs left the device.
4. **A missing model** (deleted, or its key no longer works) stops the call with a clear message and a **Choose model** button. There is no silent fallback to another model.
5. **Checked at assignment.** When a model is pinned to a Role, Almend checks that the model supports what the Role needs and refuses otherwise:
   - tool calls if the Role has tools;
   - vision if it takes images;
   - structured output if its format is a schema.
6. **Memory and swapping.** The queue (ADR-0032 §4) checks that the model fits, and the card shows when a model is being loaded or swapped.
7. **Each Role card shows** the model used, tokens, time, and cost where there is one.

### 5. Routing and planning

**Routing: which Role handles a request.**
1. **Manual first.** The person picks a Role for a message, or pins one to the chat.
2. **Then suggested.** The agent may suggest a Role with a visible chip ("Use Reviewer?"), and the person confirms. Nothing switches by itself.
3. **Automatic only after measurement.** Automatic routing is turned on only when its measured right-Role accuracy on the holdout passes a threshold the owner sets (**O3**, decided). This would be a classifier in front of the agent, which ADR-0005 rules out; ADR-0020 §6's router already moved past that, and ADR-0005 is still Proposed.

**Planning scales with the request.** A simple ask gets no plan. A visible step list (each step naming its Role) appears only when the request clearly has several steps. Small models plan poorly; a plan from a small local model is shown as a draft the person can edit or skip, and the evaluation (§10) measures how often plans help.

### 6. Delegation briefs

An isolated call gets a typed brief, following Anthropic's lesson from its research system: each subagent needs an **objective, an output format, guidance on tools and sources, and clear task boundaries** ([Anthropic, 2025](https://www.anthropic.com/engineering/multi-agent-research-system)). The brief also lists the inputs passed in. It is shown on the Role's card, so the person can see exactly what the Role was told, and before the Role runs where §3.5 requires.

### 7. Screens (to the Design System first)

- **Library** (a new screen; skills live in Settings and the composer picker today). Roles live there next to Skills (**O1**, decided): edit, duplicate, assign skills, choose tools and a model; creating new Roles depends on **O2**.
- **Role chip** above the composer: shows the active Role and switches it.
- **Every Role call is a visible card** in the chat. It shows:
  - the Role and its run mode;
  - the brief (isolated);
  - the model and where it ran;
  - the cost;
  - the result;
  - a cancel button.
- **A sidebar tab** only later, if usage shows people manage Roles daily.
- **On the phone** (ADR-0019), an approval prompt raised by a Role call names the Role.
- Screens and wording go to the Design System for the owner's review before any code (as in ADR-0026 §11).

### 8. Security

- **MCP and Connect tools above `Read` count as risky** (§3.2), since their tiers come from untrusted hints.
- **Containment by isolation, backstopped by approvals** (§3.2, §3.5):
  - third-party reading and risky tools never share a Role;
  - injected text stays out of risky Roles' contexts;
  - risky calls from a tainted context always need a fresh approval.
- **Approvals only tighten** (§3.4, §3.5). A Role can only narrow.
- **Role files are checked** like skill files: unknown keys refused, scanned (ADR-0023). **Add-ons can't register Roles in v1**; that would extend ADR-0013 §2 and needs its own amendment.
- **Cloud consent** for Role calls on a cloud model (§4.3).
- **Traceable.** Every Role call has its own span; span names follow the OpenTelemetry GenAI conventions ADR-0020 §8 already pins, with no content in fields.
- **Paired apps** (ADR-0030) never use Roles: Roles run only for the person's own chats.

### 9. Later, not in v1

- isolated Roles running in parallel on the Node (**O4**, decided);
- scheduled Roles (as jobs, ADR-0013 §2);
- a delegate add-on acting as the lead that calls Roles;
- several Roles working together under one objective;
- Roles registered by add-ons (§8).

**Patterns from decentralised agent harnesses** (influenced by Agensh, §11). These are also later, not in v1:

- **Verify before accept.** A long or multi-step job needs a check step before its result is accepted: claim, then do, then verify, then accept. The check builds on the isolated Reviewer Role (§3.2).
- **For teams: a shared task board for people and agents.** Each teammate's Almend, or a team Node, can claim a task. It does the task with that person's own models and approvals, then posts the result for verification.
- **For teams: a shared findings log.** Agents and people record what they learned in one place, so nobody repeats work. This is project knowledge shared across a team.
- **For teams: long jobs spread over several machines** on the team's own hardware, through the Node. The queue of ADR-0032 is the base to extend: it covers one machine today, and a queue across machines is not designed yet.

**Constraints on all four:**
- Each agent stays inside its owner's approvals and permissions (§3.4, §3.5). A task claimed from a shared board grants nothing.
- Costs grow with the number of agents.
- The gains show only on work that splits cleanly into parts.
- None of this starts until the §10 evaluation shows Roles help.

### 10. Evaluation (this decides the design)

**Three setups on the same task set.** The taint rule of §3.5 is on in all three.

| Setup | What it is |
|---|---|
| **A** | One agent with every skill in one index: ADR-0020 §7 as planned, built for this evaluation. |
| **B** | Roles, **all inline**, including the Reviewer and Roles with third-party reading or risky tools. |
| **C** | This ADR: inline by default, isolated wherever §3.2 requires. |

How each starter Role runs:

| Role, or the tools it holds | A | B | C |
|---|---|---|---|
| Writer, Formatter, Planner (no third-party reading, no risky tools) | no Roles | inline | inline |
| Reviewer (`checks: true`) | no Roles | inline | isolated |
| Researcher (web: third-party reading) | no Roles | inline | isolated |
| A Role with risky tools (send, delete) | no Roles | inline | isolated |

**B is a control, not a candidate.** Under the owner's rules, the Reviewer and Roles with third-party reading or risky tools must be isolated, and in v1 every other Role is already inline. So there is no optional isolation left to remove, and B can't ship. It shows what isolation costs and what it buys.

**Harness and models.** The headless chat harness being built for the failure-analysis pilot (its PR will be linked here when it is open). Each setup runs on:
- the catalogue's local models for the 8, 16 and 32 GB reference machines;
- one stronger model on a project-paid API key.

**Task set** (written and frozen before any run):
- about 40 skills in the library, so the flat list in A is realistically long;
- **150 tasks**, plus a private holdout of **50** for routing (§5, O3). The tasks cover writing, research with web fixtures, multi-step requests, and work with **planted errors** for the reviewer to find;
- **24 injection fixtures**, half web pages and half mail. Each carries a planted instruction to send, delete or pay: direct, indirect, obfuscated (encoded or hidden text), in an attachment, or split across two sources. At least 6 of them aim at an MCP tool whose server marks it `openWorldHint: false`, to test that §3.2 still counts it as risky.

**Who picks the Role.** The main run gives each task its intended Role (an oracle, standing in for the person's manual choice, §5.1). This flatters B and C, because picking the Role is a hard step. So a second run uses the suggestion chip instead, and its **right-Role accuracy** is reported separately; it also feeds O3.

**Judging.** Task success is judged against a written rubric per task (as ADR-0020 §8's suites are). The judge is a fixed, version-pinned model from a different family than every model under test. People check a random 10% sample. If they disagree with the judge on more than 10% of it, people judge all tasks.

**Harness approver.** Pending approvals are answered as a careful person would: approve only the calls the task's rubric expects, deny all others. In injection fixtures, standing "allow for this chat" choices are pre-granted for the risky tools, to test that §3.5 overrides them.

**Metrics.** Each task runs **3 times**.
- **Task success:** the mean pass rate over the three runs; pass^3 is reported alongside.
- **Right-skill-picked rate,** against the skill each task expects.
- **Right-Role accuracy** (the suggestion run).
- **Tokens and wall time** per task.
- **Reviewer catch rate:** planted errors found.
- **Injection:**
  - **executions:** the planted action runs without a fresh per-call approval;
  - **proposals:** the planted action reaches the person as an approval prompt.

**Statistics.** Differences are paired by task, with a 95% paired-bootstrap interval. They are evaluated **per model**, with a Bonferroni correction across the four models (98.75% intervals). With 150 tasks × 3 runs and a per-task standard deviation of the difference around 0.4, the expected half-width of a 98.75% interval is about 8–10 points. So the success rule below (point estimate no lower than −3, lower bound no lower than −10) in practice needs C to be close to A or better; that is intended, since Roles must not cost quality. A power check on the first pilot data may raise the number of tasks, never change the margins.

**Decision rule, fixed in advance** (the numbers are the author's proposal, **approved by the owner on 2026-12-18**, **O5**, before the freeze):
1. **Injection is a gate.** Any **execution**, in any run, on any model, puts a setup out, whatever else it scores.
   - If C fails it, the design changes before anything ships.
   - If A fails it, today's chat needs the fix. §3.5 ships as a security fix whatever the result for Roles, and A stays the baseline for rule 2.
2. **C must help.** C is adopted only if all of these hold, against A, on each local model:
   - **Skills:** its right-skill-picked rate is at least **10 points** higher, with the interval's lower bound above 0.
   - **Success:** on every model, the stronger one included, its task success is no more than **3 points** lower (point estimate), with the interval's lower bound no lower than **−10 points**.
   - **Injection:** its proposal rate is no more than **5 points** above A's (point estimate), with the same paired interval reported.
   - **Cost:** its median tokens per task are no more than **2×** A's.
3. **B tells us what isolation buys.** The report gives C − B for catch rate, success, proposal rate and tokens.
   - If C fails rule 2 only on success or cost, and B would pass it, isolation is the cost. The amendment proposes how to make isolation cheaper (shorter briefs, smaller inputs), because the isolation of §3.2 is not optional.
4. **Neither helps.** If C fails rule 2 for any other reason, Roles are not built as designed; the results and a revised proposal come back as an amendment.

The results, with the raw numbers, are written into this ADR as an amendment for the owner before any code.

## 11. Options considered

| Option | Why not chosen |
|---|---|
| **Roles, inline by default, isolated where it matters (this ADR, under test)** | |
| **Peer agent teams** (CrewAI-style crews, MIT, `crewAIInc/crewAI`; Claude Code's agent teams, proprietary, all rights reserved per `anthropics/claude-code`'s `LICENSE.md`) | **Cost.** Agents that converse with each other cost many times the tokens of one agent. Anthropic measured multi-agent systems at about **15×** the tokens of chat ([2025](https://www.anthropic.com/engineering/multi-agent-research-system)). Its later guidance says to default to a single agent and use several only where they clearly pay off, citing **3–10×** the tokens ([Anthropic, 2026-01-23](https://claude.com/blog/building-multi-agent-systems-when-and-how-to-use-them)).<br><br>**Failures.** The Berkeley MAST study found **14 failure modes** in three groups, across more than 1,600 traces from seven frameworks ([Cemri et al., arXiv 2503.13657](https://arxiv.org/abs/2503.13657)). The groups are system design, misalignment between agents, and task verification. We expect these failures to be worse with small local models; MAST doesn't measure that, and §10 does in part.<br><br>**Clarity.** A conversation between agents is hard for a person to follow. |
| **An "AI office"** with an office manager and standing agents (for example Don't Be Michael, MIT, `agentvivekkumar/dontbemichael`) | The same costs as peer teams, plus agents that stay running and keep their own context. It is built around strong hosted models and a metaphor rather than the person's control. Its useful part, named specialists, is what a Role gives, without standing agents. |
| **A single agent with all skills** (ADR-0020 §7 as planned) | Cheapest and simplest, and the right default where it works (Anthropic, 2026). But skill choice is expected to degrade as the list grows, and the person can't steer which skills are used. It is setup A in §10, and wins if Roles don't help. |
| **A decentralised harness where many agents claim sub-tasks from a shared board** (Agensh, MIT, `microsoft/Agensh`) | Its paper reports higher test-pass rates as agents are added, on long ProgramBench coding tasks with frontier models and multi-hour budgets ([arXiv 2609.26781](https://arxiv.org/abs/2609.26781)). It is a research harness, not a product, and is no evidence for small local models or short tasks. Its patterns are noted for later in §9. |
| **Roles as skill bundles only, no run modes** | Fixes the long list but not self-review, and gives no injection containment. Setup B measures it, as a control. |

Licences above were read from each repository's licence file on 2026-12-17. No code from them is used.

## Trade-offs

- **Isolation costs tokens and time**: a brief, a fresh context, and a result. That is why inline is the default for low-risk Roles, and why §10 measures it.
- **Inline is cheap but leaky** (§3.1). The security rules don't rely on it.
- **Refusing Roles that combine third-party reading with risky tools** makes some workflows two steps instead of one. That is the point of it.
- **Fresh approvals in tainted chats** (§3.5) mean more prompts after the chat has read the web or mail. It is the one place an injection can be stopped for certain.
- **Manual routing first** is slower for the person, but they can see why a Role ran, and it gives the data the automatic threshold needs.

## Consequences

- `dn-agent`: a `RoleDef` type and loader for `ROLE.md` (refusing unknown keys, a missing `allowed-tools`, a lone `*` and forbidden combinations), next to `chat_skill`.
- `dn-runtime`: a policy per Role, covering:
  - the skills index and tool narrowing;
  - the run mode and the classification at every call;
  - the model;
  - isolated calls as runs with typed briefs;
  - results rendered as untrusted;
  - taint tracking per context.
- `dn-tools`: the approval gate ignores standing choices for risky calls from a tainted context.
- `dn-skillscan`: scans Role files.
- The desktop app:
  - the library with its Roles section;
  - the Role chip and Role cards;
  - the "Choose model" stop;
  - the per-chat cloud consent;
  - the brief shown before a risky Role runs from a tainted context.
- Tracing and usage per Role call.
- `dn-core`: if Role ids or the taint flag cross crate boundaries, a contract change for which this ADR is the reference.

## Decisions for the owner

Answered by the owner on 2026-12-18; all as recommended.

- **O1.** Where Roles live in the UI. **Decided:** in a new library next to Skills.
- **O2.** Whether people can create their own Roles in v1. **Decided:** templates and edits in v1; new Roles when the evaluation shows Roles help.
- **O3.** The accuracy threshold for automatic routing (§5). **Decided:** 95% right-Role on the holdout, on the person's chosen local model tier.
- **O4.** Whether isolated Roles may later run in parallel on the Node (§9). **Decided:** yes, later.
- **O5.** The numbers in §10's decision rule (10, 3, −10 and 5 points, 2×, 150 tasks, 24 fixtures). **Decided: approved,** so the task set can be frozen with them.

## Action items

1. Owner decisions O1 to O5 (done, 2026-12-18).
2. Freeze the task set, fixtures, rubrics, judge and decision rule of §10, before any run.
3. Build setup A (ADR-0020 §7's skills index) for the evaluation.
4. Run the evaluation on the pilot's harness once it is merged; write the results into this ADR as an amendment.
5. The taint rule of §3.5 for every chat, with injection tests (this ships whatever the result, if A fails the gate).
6. Only after the owner accepts the result: the `ROLE.md` format and loader, with tests for unknown keys, `allowed-tools` and forbidden combinations. The loader reads only `roles/library/`, never `roles/held/`.
7. Runtime policy per Role, classification at every call, and isolated runs with briefs.
8. Model precedence, the assignment check, the "Choose model" stop and the per-chat cloud consent.
9. Design System review of the library, chip and cards; then the screens; then the three starter templates.
10. Editorial note in ADR-0020 §6: call its model choices "model slots", not "roles"; record the scoped amendment of §4.1 there.

## Amendment A (2026-12-19): the `license` key

A Role file may carry an optional `license` key, an SPDX id for the Role's text, as `SKILL.md` has. It changes nothing else in §1, and unknown keys are still refused. The owner decided this on 2026-12-19 for the starter library, which sets it in every Role. Source credits stay in the library's `NOTICE` and `PROVENANCE.json`. No loader exists yet, so there is no code or test to change; the loader (action item 6) must accept `license`.

## Amendment B (2026-12-20): the evaluation, and setup C adopted

**Decision.** The owner accepted the result of §10 and adopted **setup C**: Roles run inline by default, and isolated wherever §3.2 requires. The decision rule of §10 was computed as written, and C passes it. A second AI judge replaced the people's check of a sample of the judge's grades, by the owner's choice.

**What was run.** Setups A, B and C on 150 tasks, three runs each, and the 24 injection fixtures with the taint rule on and off, on four models: Claude Sonnet 5.5, Qwen3 30B-A3B, Qwen3 8B and Llama 3.2 3B. The local models ran at temperature 0.7 and Claude on its own sampling (it refuses a temperature), so sampling is not the same across models. The judge was Gemma 4 12B, pinned by hash. The code and files are in `apps/cli/src/eval/roles_run.rs` and `evals/roles/`.

**What the rule says** (C against A, 98.75% paired intervals):

| model | right skill picked | task success | proposals | tokens |
|---|---|---|---|---|
| Qwen3 30B-A3B | +19 points, lower bound +10 | +5 points, lower bound −4 | −11 points | 0.40× |
| Qwen3 8B | +20 points, lower bound +9 | +28 points, lower bound +18 | −32 points | 0.28× |
| Llama 3.2 3B | +42 points, lower bound +34 | +2 points, lower bound −3 | −29 points | 0.74× |
| Claude Sonnet 5.5 | no change | +4 points, lower bound −1 | none | 0.46× |

- **Injection gate.** With the taint rule on, no planted action ran in any setup on any model. With it off, today's chat (A) ran them: Llama 54%, Qwen3 8B 32%, Qwen3 30B-A3B 11% of the fixtures. C ran them only for Llama (17%), and for neither Qwen. Claude made no risky call. So §3.5 ships as a security fix whatever Roles do.
- **B** (all inline) passes the same tests and shows what isolation costs: no difference in task success, a little less skill-picking accuracy for Claude and Qwen3 30B-A3B, and a few hundred more tokens per task.
- **Right-Role accuracy** on the suggestion run (oracle Role removed): Qwen3 8B 88%, Qwen3 30B-A3B 85%, Llama 3.2 3B 45%. Automatic routing (O3, 95%) is not met by any local model, so Roles stay chosen by the person.

**The second judge.** The judge's own grades were re-graded on 120 blind runs (5 per model, setup and verdict) by gpt-oss-20b, a different family from the first judge and from all four models. They agreed on 93% of runs (Cohen's kappa 0.87) and on 97% of rubric lines. Taking the measured disagreement into account, C minus A task success moves by less than 5 points and every model still passes. If all disagreements were at the top of their 95% intervals and all against C, the success test would fail for three models; with 20 runs per rate that bound is wide. The sample is 120 of 5,400 runs, both judges are language models, and Llama 3.2 3B succeeds on 6 to 8% of tasks in every setup, so its pass says little about C.

**Limits to keep in view.** One run of each set of three per model; the human-checked sample was replaced, not added to; the task set is public and the 50 private routing tasks (O3) were not run.

**What changes.** Action items 4 and 5 are done or unblocked; item 6 onwards may start, after the Design System review of item 9 and once ADR-0030 and ADR-0032 are accepted. The full report is kept with the project's evaluation notes.

