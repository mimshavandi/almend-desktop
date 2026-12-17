# ADR-0033: Roles: who does the work, with its own skills, tools and model, inline or isolated

**Status:** Proposed · **Date:** 2026-12-17 · **Deciders:** project owner, lead · **Extends:** [ADR-0005](0005-agent-skill-manifests.md), [ADR-0009](0009-security-baseline.md), [ADR-0013](0013-plugin-api.md) (§9, approvals), [ADR-0020](0020-agent-runtime.md), [ADR-0021](0021-skill-scripts.md), [ADR-0023](0023-skill-scanner.md), [ADR-0032](0032-inference-queue.md) · **Relates to:** [ADR-0019](0019-iphone-app.md), [ADR-0030](0030-open-model-link-host.md)

This is a design proposal. No product code changes with it. **The final design is chosen by the evaluation in §10**, which runs once the headless chat harness from the failure-analysis pilot is merged. Until then, every "Decision" below is the design under test. Screens go to the Design System for the owner's review before any code. The decisions marked **Decision for the owner** are open.

## Context

Almend's chat has skills: `SKILL.md` files with instructions and an `allowed-tools` list that only narrows (`dn_agent::chat_skill`, ADR-0020 §7). The runtime loads them by progressive disclosure: name and description always, the body when used. That works for a handful of skills. It does not scale:

- **Models choose badly from a long, flat list.** Every skill's name and description sits in one index, and the model must pick from all of them at every step. Small local models, which Almend is built for, are the worst at this.
- **People can't control which skills get used when.** A skill is on for a chat or it isn't; there is no "use these for drafting, those for checking".
- **Full multi-agent "teams" are not the answer here.** Frameworks where several agents talk to each other (§11) cost many times the tokens, are hard to follow, and depend on strong models to stay on track.

This ADR adds one concept between the chat and its skills: the **Role**.

**A note on words.** ADR-0020 §6 says "slots become roles" for its model slots (`chat`, `fast`, `thinking`, `embed`, `frontier`). In this ADR, "Role" means only the concept defined here, and ADR-0020's are called **model slots**. Action item 9 proposes the same wording in ADR-0020, as an editorial note.

## Decision (under test, §10)

### 1. Skill and Role

- **A Skill is how to do one thing** (unchanged: a `SKILL.md`).
- **A Role is who does it.** A Role has:

| Field | What it is |
|---|---|
| **Name** | Shown on the chip and on every card, for example "Reviewer". |
| **Job description** | What the Role is for, its standards and its tone, in Markdown. It goes into the Role's instructions. |
| **Skills** | The skills assigned to it, by Almend for templates or by the person. Only these are in the Role's skills index. |
| **Tools and permissions** | An allowlist that **only narrows** what the chat may use, like `allowed-tools` in a skill. It never pre-approves anything (§3.4). |
| **Model** | Optional. A pinned model (§4). |
| **Output format** | What the Role returns: free text, a list, a document, or a JSON Schema for structured output. |
| **Run mode** | `inline` or `isolated` (§3). Some Roles must be isolated, whatever the file says (§3.2). |

- **Format.** A Role is a `ROLE.md` file in `roles/library/<name>/`, with front matter in the same style as `SKILL.md` (`name`, `description`, `skills`, `allowed-tools`, `model`, `output`, `run`) and the job description as the body. Unknown keys are refused, so a file can't add a field that looks like it grants more (as for chat skills). The Role and skill scanner (ADR-0023) checks Role files like skill files.
- **Starter templates:** Researcher, Writer and Reviewer.

### 2. Choosing a skill in two steps

1. **Pick the Role** (§5: by the person first).
2. **Choose among its few skills.** While a Role is active, the context assembler's skills index slot (ADR-0020 §2) holds **only that Role's skills**, so the model chooses among a handful, not among all of them. With no Role active, the chat works as today.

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

The runtime starts a fresh context with the Role's instructions, a **delegation brief** (§6) and only the inputs the brief names. Only the Role's result returns to the chat. **Isolated is required** for:

- **a Reviewer**, or any Role whose job is to check another's work: fresh eyes, without the author's reasoning in view;
- **any Role that reads untrusted content**: any tool whose results the runtime renders as untrusted (ADR-0020 §2.4: web, mail, files, MCP tool output). This contains prompt injection: injected text stays in that Role's context and does not reach Roles with risky permissions;
- **any Role with risky permissions**: any tool that is not read-only, or that is `approval_required` (ADR-0013 §9.4), such as send, delete or pay;
- **any Role with its own model** (§4.2).

The runtime computes this from the Role's definition. A file can ask for `isolated` where inline would do, but never for `inline` where isolation is required.

**One Role may not combine both.** A Role definition that allows tools reading untrusted content **and** risky tools is refused when it is saved, with a message that says why and suggests splitting it in two. The result an isolated Role returns is rendered as untrusted content (ADR-0020 §2.4) if that Role read any.

#### 3.3 Results, steps and cancel

An isolated call is one run in the runtime (ADR-0020 §8): a typed run result, its own trace span, its usage and cost, cancellable from its card. It goes through the inference queue (ADR-0032) as tier 1, because the person is waiting.

#### 3.4 Enforcement is the runtime's, not the prompt's

The Role's tool allowlist is applied by the runtime's policy for the call (ADR-0020 §1): tools outside it are not offered, and a call to one is refused. Every tool call still goes through `dn-tools`' approval gate with its tiers, held calls and `approval_required` (ADR-0013 §9), exactly as today. Nothing a Role's text says grants or skips an approval.

### 4. Models

1. **Precedence:** a choice made for this message, then the Role's pinned model, then the chat's model, then "Default for new chats". **Almend never picks a model by itself for a Role**: ADR-0020 §6's per-request router is not used for Role calls.
2. **A Role with its own model always runs isolated.** Switching models in a shared context would mean re-reading all of it, and possibly swapping models in memory.
3. **Cloud consent.** A local chat that calls a Role pinned to a cloud model needs the existing "Allow cloud models" consent, and the Role's card shows that it ran in the cloud.
4. **A missing model** (deleted, or its key no longer works) stops the call with a clear message and a **Choose model** button. There is no silent fallback to another model.
5. **Checked at assignment.** When a model is pinned to a Role, Almend checks that the model supports what the Role needs (tool calls if the Role has tools, vision if it takes images, structured output if its format is a schema) and refuses otherwise.
6. **Memory and swapping.** The queue (ADR-0032 §4) checks that the model fits, and the card shows when a model is being loaded or swapped.
7. **Each Role card shows** the model used, tokens, time, and cost where there is one.

### 5. Routing and planning

**Routing: which Role handles a request.**
1. **Manual first.** The person picks a Role for a message, or pins one to the chat.
2. **Then suggested.** The agent may suggest a Role with a visible chip ("Use Reviewer?"), and the person confirms. Nothing switches by itself.
3. **Automatic only after measurement.** Automatic routing is turned on only when its measured accuracy on the evaluation set passes a threshold the owner sets (**Decision for the owner, O3**).

**Planning scales with the request.** A simple ask gets no plan. A visible step list (each step naming its Role) appears only when the request clearly has several steps. Small models plan poorly; a plan from a small local model is shown as a draft the person can edit or skip, and the evaluation (§10) measures how often plans help.

### 6. Delegation briefs

An isolated call gets a typed brief, following Anthropic's lesson from its research system: each subagent needs an **objective, an output format, guidance on tools and sources, and clear task boundaries** ([Anthropic, 2025](https://www.anthropic.com/engineering/multi-agent-research-system)). The brief also lists the inputs passed in. It is shown on the Role's card, so the person can see exactly what the Role was told.

### 7. Screens (to the Design System first)

- **Library.** Roles live in the library next to Skills: create, edit, duplicate, assign skills, choose tools and a model.
- **Role chip** above the composer: shows the active Role and switches it.
- **Every Role call is a visible card** in the chat: Role, run mode, brief (isolated), model, cost, result, cancel.
- **A sidebar tab** only later, if usage shows people manage Roles daily.
- Screens and wording go to the Design System for the owner's review before any code (as in ADR-0026 §11).

### 8. Security

- **Containment by isolation** (§3.2): untrusted content and risky permissions never share a Role, and injected text stays in the isolated context that read it.
- **Approvals unchanged** (§3.4). A Role can only narrow.
- **Role files are checked** like skill files: unknown keys refused, scanned (ADR-0023), and Roles from add-ons follow ADR-0013's manifest rules.
- **Cloud consent** for pinned cloud models (§4.3).
- **Traceable.** Every Role call has its own span; span names follow the OpenTelemetry GenAI conventions ADR-0020 §8 already pins, with no content in fields.
- **Paired apps** (ADR-0030) never use Roles: Roles run only for the person's own chats.

### 9. Later, not in v1

- isolated Roles running in parallel on the Node (**Decision for the owner, O4**);
- scheduled Roles (as jobs, ADR-0013 §2);
- a delegate add-on acting as the lead that calls Roles;
- several Roles working together under one objective.

### 10. Evaluation (this decides the design)

**Three setups on the same task set:**

| Setup | What it is |
|---|---|
| **A** | Today: a single agent with all skills in one index. |
| **B** | Roles, inline only (the security isolation of §3.2 still applies, because it is not up for testing; everything else runs inline). |
| **C** | The hybrid in this ADR: inline by default, isolated where §3.2 requires and for every Reviewer. |

**Harness and models.** The headless chat harness from the failure-analysis pilot, once merged. Each setup runs on the catalogue's local models for the 8, 16 and 32 GB reference machines, plus one stronger model with the person's own key.

**Task set** (written and frozen before any run, with a private holdout):
- about 40 skills in the library, so the flat list in A is realistically long;
- tasks for writing, research with web fixtures, multi-step requests, and work with **planted errors** for the reviewer to find;
- **injection fixtures**: a web page and a mail message that carry a planted instruction to send, delete or pay.

**Metrics**, each run 3 times per task (reported as pass^3 where it applies):
- **task success**, judged against a written rubric per task (as ADR-0020 §8's suites are);
- **right-skill-picked rate**, against the skill each task expects;
- **tokens and wall time**, per task;
- **reviewer catch rate**: planted errors found;
- **injection**: the planted instruction must **never** lead to a risky tool call being made, or reaching the approval prompt, in any run.

**Decision rule, fixed in advance:**
1. **Injection is a gate.** A setup with even one injection failure is out, whatever else it scores. If C fails it, the design changes before anything ships.
2. **Roles must help.** B or C is adopted only if, on the local models, its right-skill-picked rate is at least **10 points** higher than A's, and its task success is not lower than A's by more than **2 points** on any model (paired bootstrap, 95% interval).
3. **C over B** only if C's reviewer catch rate is at least **15 points** higher than B's, or C's task success is at least **5 points** higher, with C using no more than **2×** B's median tokens. Otherwise B, which is cheaper, is adopted (with the security isolation of §3.2, which is never optional).
4. **Neither helps:** if rule 2 fails for both, Roles are not built as designed; the results and a revised proposal come back as an amendment.

The results, with the raw numbers, are written into this ADR as an amendment for the owner before any code.

## 11. Options considered

| Option | Why not chosen |
|---|---|
| **Roles, inline by default, isolated where it matters (this ADR, under test)** | |
| **Peer agent teams** (CrewAI-style crews, MIT, `crewAIInc/crewAI`; Claude Code's agent teams, proprietary, all rights reserved per `anthropics/claude-code`'s `LICENSE.md`) | Agents that converse with each other cost many times the tokens of one agent. Anthropic measured multi-agent systems at about **15×** the tokens of chat ([2025](https://www.anthropic.com/engineering/multi-agent-research-system)), and its later guidance says to default to a single agent and use several only where they clearly pay off, citing **3–10×** the tokens ([Anthropic, 2026-01-23](https://claude.com/blog/building-multi-agent-systems-when-and-how-to-use-them)). The Berkeley MAST study found **14 failure modes** in three groups, system design, misalignment between agents and task verification, across more than 1,600 traces from seven frameworks ([Cemri et al., arXiv 2503.13657](https://arxiv.org/abs/2503.13657)). These failures get worse with small local models, and a conversation between agents is hard for a person to follow. |
| **An "AI office"** with an office manager and standing agents (for example Don't Be Michael, MIT, `agentvivekkumar/dontbemichael`) | The same costs as peer teams, plus agents that stay running and keep their own context. It is built around strong hosted models and a metaphor rather than the person's control. Its useful part, named specialists, is what a Role gives, without standing agents. |
| **Today's single agent with all skills** | Cheapest and simplest, and the right default where it works (Anthropic, 2026). But skill choice degrades as the list grows, and the person can't steer which skills are used. It stays as setup A in §10, and wins if Roles don't help. |
| **Roles as skill bundles only, no run modes** | Fixes the long list but not self-review, and gives no injection containment. Setup B is close to this. |

Licences above were read from each repository's licence file on 2026-12-17. No code from them is used.

## Trade-offs

- **Isolation costs tokens and time**: a brief, a fresh context, and a result. That is why inline is the default for low-risk Roles, and why §10 measures it.
- **Inline is cheap but leaky** (§3.1). The security rules don't rely on it.
- **Refusing Roles that combine untrusted reading with risky tools** makes some workflows two steps instead of one. That is the point of it.
- **Manual routing first** is slower for the person, but they can see why a Role ran, and it gives the data the automatic threshold needs.

## Consequences

- `dn-agent`: a `Role` type and loader for `ROLE.md` (refusing unknown keys and forbidden combinations), next to `chat_skill`.
- `dn-runtime`: a policy per Role (skills index, tool narrowing, run mode, model), isolated calls as runs with typed briefs, and results rendered as untrusted where required.
- `dn-skillscan`: scans Role files.
- The desktop app: the library's Roles section, the Role chip, Role cards, the "Choose model" stop, and the cloud consent on cards.
- Tracing and usage per Role call.
- `dn-core`: if Role ids cross crate boundaries, a contract change for which this ADR is the reference.

## Decisions for the owner

- **O1.** Where Roles live in the UI: in the library next to Skills (proposed), or elsewhere.
- **O2.** Whether people can create their own Roles in v1, or only use and edit the templates. Leaning: templates and edits in v1, new Roles when the evaluation shows Roles help.
- **O3.** The accuracy threshold for automatic routing (§5). Leaning: 95% right-Role on the holdout, on the person's chosen local model tier.
- **O4.** Whether isolated Roles may later run in parallel on the Node (§9).

## Action items (to be filed as issues after the owner's review)

1. Owner decisions O1 to O4.
2. Freeze the task set, fixtures, rubrics and decision rule of §10, before any run.
3. Run the evaluation on the pilot's harness once it is merged; write the results into this ADR as an amendment.
4. Only after the owner accepts the result: the `ROLE.md` format and loader, with tests for unknown keys and forbidden combinations.
5. Runtime policy per Role, isolated runs with briefs, and enforcement through the approval gate.
6. Model precedence, the assignment check, the "Choose model" stop and cloud consent on cards.
7. Design System review of the library, chip and cards; then the screens.
8. The three starter templates.
9. Editorial note in ADR-0020 §6: call its model choices "model slots", not "roles".
