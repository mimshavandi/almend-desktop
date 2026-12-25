# ADR-0040: A design spec before the build: DESIGN.md per artifact, a UI kit, a deterministic check and live design settings

**Status:** Accepted (owner, 2026-12-24: all ten questions in §16 as recommended, except question 4, changed as written there). No code changes with this document; it is built in the order of §15. · **Date:** 2026-12-24 · **Deciders:** project owner, lead · **Relates to:** [ADR-0010](0010-design-system.md) Amendment A (starter tokens), [ADR-0024](0024-artifacts-target-architecture.md) §2 (multi-file artifacts), §3 (libraries; the `@almend/ui` kit), Amendment A.6 (the quality loop), Amendment D (the base layer), [ADR-0009](0009-security-baseline.md), [ADR-0033](0033-roles.md) (the second AI judge)

The owner asked for artifacts that "look like real apps". The base layer (Amendment D) fixed the floor: a page with no styling no longer looks like a 1998 form. It did not give a model a way to **decide how an app should look** and then keep to it. This ADR adds that: the model writes a short design spec first, builds only from it and from a small kit, the host checks the result before showing it, and the person can change the look afterwards without another model run.

Cards for review (Design System, owner-only): `ArtifactKit` (the components and three example apps) and `ArtifactDesignSettings` (the Design panel and the four presets).

## 1. Context

- A small local model does not choose a palette, a font pair and a corner radius well. Asked to, it invents hex values, mixes five greys and picks a serif for a tip calculator. Asked to remember 64 `--dn-*` variable names (Amendment A), it forgets them. The base layer helps only for plain elements.
- Even with a good base, every artifact is styled by hand, so two artifacts from one chat look unrelated, and a fix to "make it more compact" is a model run.
- The failures we can already see in the output are mechanical: raw colours that ignore dark mode, icon names that do not exist (a blank square), grey text on a grey card, a `<button>` styled by hand beside a kit `Button`. A program can find all of these. A model should not be asked to notice them.
- The best published answer to "how does an agent keep a visual identity" is a small text file the agent reads before it builds: **DESIGN.md** (Google Labs, Apache-2.0, alpha), YAML tokens plus a few lines of prose. It is read by people, diffed, and checked by a linter.

## 2. The decision, in one flow

1. **Spec.** For a new React or HTML artifact the model first writes a short `DESIGN.md`. A small model picks one of **four presets** and changes a few values; a strong model may write its own.
2. **Build.** The model then builds using only those tokens and the `@almend/ui` kit.
3. **Compile.** The host turns `DESIGN.md` into CSS variables on `:root`, on top of the starter tokens and under the base layer's rules, and adds shadcn-style aliases the kit reads.
4. **Check.** Before the artifact is shown, a deterministic check runs: raw colours, icons that do not exist, contrast, hand-built copies of kit parts. Then **at most one** visual self-check round.
5. **Settings.** An artifact menu entry, **Design**, edits the variables live (colours, fonts, corners, density) with no model run and saves the person's choices with the artifact.
6. **Skill.** A short core for local models, a long version for strong models, gold examples and decision tables we write.
7. **Measure.** The 20-prompt artifacts eval runs with and without the spec and gains a design score. The flow is off by default until the numbers are in (§10).

## 3. DESIGN.md: our subset of Google's format

**Source and licence.** `github.com/google-labs-code/design.md`, Apache-2.0, spec marked alpha (`version: alpha`). Licence read from the repository (2026-12-24). We use the **format**; we copy no code. Attribution goes in `docs/dependencies.md` and the in-app licences list.

**What a file looks like** (about 20 tokens, 4 KB at most, YAML front matter then prose):

```yaml
---
version: alpha
name: Trip budget
colors:                       # light; an optional `dark:` group, else the app's neutrals
  primary: "#A8501C"
  on-primary: "#FFFFFF"
  background: "#FBF8F4"
  surface: "#FFFFFF"
  text: "#2A2118"
  muted: "#6B5B4B"
  border: "#E6DCCF"
  danger: "#B42318"
  success: "#1F7A4D"
  warning: "#975A00"
typography:
  headline: { fontFamily: serif }
  body: { fontFamily: sans }
rounded: { sm: 4px, md: 10px, lg: 14px }
spacing: { unit: 5px, density: roomy }
---
## Overview
A calm planner for one trip: warm paper, one terracotta action colour.
## Layout
One column up to 640px; stat tiles on top, a table below.
## Do's and Don'ts
Use the primary colour for one action per screen. No other colours.
```

**Our rules on top of the spec** (a subset, so the host parses a small, closed thing):

| Rule | Value |
|---|---|
| Tokens we read | `colors` (10 names above, plus an optional `dark` group of the same names), `typography.headline.fontFamily` and `typography.body.fontFamily`, `rounded.sm/md/lg`, `spacing.unit` and `spacing.density` |
| Font families | one of three keywords, `sans`, `serif`, `mono`, which the host maps to **system** font stacks. No font file, no web font, no network |
| `spacing.density` | `compact`, `default` or `roomy` (a string value; the spec accepts unknown spacing values, and does not promise to keep a custom top-level key, so we use none) |
| Colours | `#rgb`, `#rrggbb` (a strict pattern) or `oklch(L C H)`. An `oklch` value is **parsed into three bounded numbers and re-emitted** by us; anything else in it (`;`, `{`, `}`, `\`, `/*`, `url`, `var`, `calc`, a fourth part) is refused. The fuzz test covers this |
| Other tokens | read and kept, never compiled (the spec says unknown names are accepted) |
| Prose | `Overview`, `Layout` and `Do's and Don'ts`, up to 600 characters each; shown to the model on later edits and to the person; **never put into CSS** |
| Refused | anchors, aliases, merge keys and YAML tags, a second document, nesting deeper than 3, more than 4 KB **of the whole input, checked before the front matter is split off**, a duplicate token path. Refusal is done on the **parsed value** (parse into `serde_yaml_ng::Value`, walk it for tags and non-scalar keys), not by scanning the text, then deserialised into a struct with `deny_unknown_fields` |

**Derived tokens.** The host derives, by fixed formulas tested for 4.5:1: the hover and soft shades of `primary`, its text-safe shade, the focus ring colour, and, when no `dark` group is given, a dark set. A pair that cannot reach 4.5:1 is not silently changed: it is reported by the check (§5) and the panel (§7).

**Four presets** (the first is the app's own look): **Calm** (indigo, sans, medium corners, default density), **Warm** (ochre, serif headings, large corners, roomy), **Forest** (green, sans, medium, default), **Graphite** (graphite, mono headings, square corners, compact). They are drawn in the Design System. `theme-factory` (anthropics/skills, Apache-2.0) is the model: a named palette and font pair, applied whole. We write our own values; we do not copy its themes.

## 4. Where it is stored (the format and schema addition)

This is a change to the artifact format and needs approval.

| What | Where | Why |
|---|---|---|
| The model's `DESIGN.md` | a nullable `design` TEXT column on `artifact_versions` (new rows only; the table stays append-only, and an `ALTER TABLE … ADD COLUMN` does not fire its update trigger) | It belongs to the version that was built from it, and an older version keeps its own. One migration in `dn-artifacts`' `migrations()` |
| The person's choices from the Design panel | one new table `artifact_design_overrides (artifact_id TEXT PRIMARY KEY REFERENCES artifact_artifacts (id) ON DELETE CASCADE, overrides TEXT, updated_at)`, **mutable**. `overrides` is a typed JSON object of the same closed tokens, at most 2 KB, validated on write **and again on read**, with the same value rules as §3, so an imported or synced blob goes through the same checks | A model rewrite must not wipe what the person chose, and a slider drag must not create a version |
| The effective design | computed: the version's `DESIGN.md` with the overrides applied | "View DESIGN.md" shows it, an export writes it into the exported artifact as `DESIGN.md` |

**Where the lead's wording and this differ.** The flow says the menu "saves back into the artifact's DESIGN.md". Writing a new version per slider move would flood the version list, and a later model edit would carry the person's overrides only if it re-read them. So this ADR saves the person's choices beside the file and merges them when read. The person sees one `DESIGN.md`. Question 1.

**Tools.** `artifact_create` and `artifact_rewrite` gain an optional `design` string (the whole file). It is checked on write (§3 rules, parse errors named). An artifact with no `design` is valid and renders as today.

**Multi-file artifacts** (ADR-0024 §2) keep `DESIGN.md` out of the file table: it is not code, the frame does not need it, and a file in the table would be sent to the frame.

## 5. Compile and check

### 5.1 Compile (host, Rust, `dn-artifacts`)

- **Reuse:** `serde_yaml_ng 0.10` is already approved and in the tree (`docs/dependencies.md`, MIT). No new crate. We parse **only the front matter** and only into our closed structure, after the value-level refusals of §3.
- **Output:** one string of CSS, built from a **closed list of properties**, each value written by us from a validated colour, length or keyword. Nothing from the file reaches CSS as text. It sets the starter variables (`--dn-color-accent`, `--dn-radius-md`, and so on, the 64 allowlisted names) and the shadcn-style names the kit reads (`--background`, `--foreground`, `--primary`, `--primary-foreground`, `--muted`, `--border`, `--ring`, `--radius`, mapped to the same values).
- **Order in the document:** `dn-starter`, then `dn-design` (this CSS, under `:root`), then `dn-base`. The base layer already reads the variables, so the plain elements and the kit follow the design with no further code. A page's own CSS still wins.
- **The host's new parsing.** The threat model's C7 says the host never parses artifact content. DESIGN.md is parsed by the host. This is a deliberate, small exception: 4 KB, a closed subset, no aliases, a typed result, a fuzz test. Alternative considered: compile in the frame (no host parsing). Rejected because the check results and the live panel both need the compiled values in the host, and a second implementation would drift.

### 5.2 The check (before the artifact is shown)

It runs on **every write** of a React or HTML artifact that has a `design`, and on artifacts without one for the checks marked *all*. It runs **in the frame** (the sandbox already reads the code; the host does not parse it) and reports typed findings to the host, as the frame's issues report does today. A finding is `{kind, count, first_line}`; no source text.

**The report is untrusted.** The frame shares a realm with the artifact's code, which can forge or suppress its messages (the sandbox document, C5). So the report is **advisory only**: it never causes a host action, never produces a "passed" badge, and the pane labels its findings "reported by the artifact". The host validates it strictly (an enum for `kind`, integers with caps for `count` and `first_line`, at most 20 entries, the per-render nonce and source checks the bridge already makes). Checks the host can compute itself are computed by the host and are the only ones that gate anything: token contrast from the compiled values. A forged or empty report can at worst skip a retry the model would have been asked to make, which is where the artifact stands today. The eval's design score (§10) uses only host-computed and screenshot-based measures, never this report.

| Check | What it finds | Result |
|---|---|---|
| **Raw colours** | a hex, `rgb()`, `hsl()` or `oklch()` literal in a style, class or CSS outside `DESIGN.md`; Tailwind palette classes (`bg-indigo-500`) | retry with the finding. Allowed inside a `<canvas>` or SVG drawing, where a chart needs its own colours, and warned there. *All* |
| **Icons that do not exist** | an imported `lucide-react` name not in the bundled set | the frame shows the nearest real icon (a fixed table of synonyms first, then edit distance, within a threshold), says so in the pane's report, and the next model write is told which names were wrong. If nothing is near, retry. (v0 is said to do the same; not checked.) *All* |
| **Contrast** | any pair of compiled tokens that meet in the kit (text on surface, on-primary on primary, muted on background) below 4.5:1 (3:1 for 24px text and control borders) in light and dark | fix the token if it is a derived shade; otherwise retry, naming the pair |
| **Hand-built kit parts** | a raw `<button>`, `<input>`, `<select>`, `<textarea>`, `<table>` or a `role="dialog"` made by hand in a React artifact that imports the kit (the "Lovable pattern": the kit exists and is ignored) | retry, naming the element and the kit part to use |
| **Page fit** | horizontal scroll at the pane width, text clipped | retry. *All* |

**Fix or retry.** The only silent-looking fix is the icon mapping, and it is shown. Everything else goes back to the model as a typed finding inside the **existing repair budget**: no new loop, no new limit. When the budget is spent the artifact is shown as it is with the findings listed, never hidden.

**Visual self-check: at most one round.** ReLook is reported to find that more render-and-fix rounds make results worse (a claim relayed to us; its source is to be confirmed before the PR that builds this, and one round is the safe bound either way). The host captures the artifact at the pane width, shows the picture to a model that can see, and the model may issue one `artifact_patch`. Rules are those of ADR-0024 A.6 item 3, extended to every artifact type: its own sub-run whose only tool is `artifact_patch`; a model that cannot see images skips it, visibly ("Visual check skipped"); a ruled origin on a cloud model needs that origin's cloud consent; **off by default for models the person pays for per use**, on for local models that can see. How the capture is taken for a live frame is the one open technical question (§11, question 6): the export webview's capture call in `dn-print` is the candidate.

## 6. The `@almend/ui` kit

Drawn in the Design System first (`ArtifactKit`). Built after approval, as ADR-0024 §3 already approves: Button, Card, Badge, Tabs, Table, Field (Input, Select, Textarea, hint, error), Slider, Switch, Segmented buttons, Stat tile, Toolbar, Dialog and a full-window App layout. Structure follows shadcn/ui (MIT); behaviour comes from Radix primitives (MIT); styled by the compiled variables above. It is added to `ARTIFACT_LIBRARIES` and `libs.mjs` within the size budget.

**Licences read from the repositories (2026-12-24), to be re-read from each package when the kit is built:** shadcn/ui MIT; Radix Primitives MIT; class-variance-authority Apache-2.0; clsx MIT; tailwind-merge MIT; lucide-react ISC (already approved). The kit's new dependencies (the Radix packages it uses, `class-variance-authority`, `clsx`, `tailwind-merge`) need the lead's approval and a row each in `docs/dependencies.md`; **this ADR adds none**. Question 3.

## 7. Live design settings

The **Design** entry in the artifact menu opens a panel (drawn in the Design System, `ArtifactDesignSettings`):

| Control | Choices | Model |
|---|---|---|
| Preset | the four presets | theme-factory (whole themes) |
| Accent | six swatches, then a hex field | tweakcn (Apache-2.0): an editor over shadcn variables |
| Fonts | sans, serif headings, mono headings | system fonts only |
| Corners | none, small, medium, large | Radix Themes' `radius` (none, small, medium, large, full) |
| Density | compact (32px controls), default (36px), roomy (40px) | Radix Themes' `scaling` (90% to 110%), mapped to `spacing.unit` |

- **Live, no rerun.** The host recompiles the CSS and sends it to the frame as a typed message, `design/css`. The frame sets it as the text of the `dn-design` style element. The CSS is host-built from validated values (§5.1); the artifact cannot send it.
- **Saved** as the artifact's overrides (§4), so a reload, a new version and an export keep it.
- **Cosmetic only.** The artifact's code shares the frame's realm and can edit or remove the `dn-design` element, so the 4.5:1 guard protects the person's choices from the panel and the model, not the frame from the artifact. The message carries the per-render nonce and is accepted only after the shell is ready, like the bridge's own messages; the host caps its length and so does the frame; forged, duplicate and oversize `design/css` messages are added to the bridge protocol tests.
- **Guarded.** The panel never accepts a button colour that fails 4.5:1; it shows the nearest passing one and says so.
- **Honest on old artifacts.** An artifact that hard-codes its own colours changes only where it uses the app's tokens. The panel says so on such an artifact (§9).
- Keyboard-complete, native controls, Escape closes. Applies to the one artifact only, never to the app theme.

## 8. The skill

Lives in `skills/library/artifact-design/` (today `SKILL.md` and `SKILL.local.md`).

- **Short core for local models** (`SKILL.local.md`): the flow, the four presets by name, the 20 token names, ten rules, one gold example. It must pass the skill-tool test already in the repo.
- **Long version for strong models** (`SKILL.md`), **adapted from** Anthropic's `frontend-design` and `web-artifacts-builder` (`anthropics/skills`, Apache-2.0: `LICENSE.txt` present in each skill folder, read 2026-12-24). We keep their attribution and a copy of the licence, mark our changes, and keep any NOTICE the repository later adds (it has none today; it has `THIRD_PARTY_NOTICES.md` for its own bundled software, which does not apply to us). **One adaptation is deliberate:** `frontend-design` tells the model to take "aesthetic risk" and be "distinctive". That is right for a landing page and wrong for a tool inside an app, where the owner asked for the app's look. We keep its craft rules (type scale, line length, content before decoration, restrained motion) and drop the push to be unlike everything else.
- **Gold examples:** a game, a dashboard and a form, taken from the three `ArtifactKit` examples.
- **Decision tables we write ourselves**, short enough to fit in a local model's prompt:

| Decision | Rule (draft) |
|---|---|
| Density by artifact type (owner, 2026-12-24) | dashboard, table, game and tool: **compact** (32px controls, `spacing.unit` 4px); form, document and reader (plan, report, recipe): **roomy** (40px controls, `spacing.unit` 5px); anything else: default (36px, `spacing.unit` 4.5px). A control is eight units high, so the unit is 4, 4.5 or 5px. A preset's own density is a starting value; the type's rule applies when the model writes the spec, and the person can still change it in the panel |
| Control choice | binary: switch; 2 to 5 short options: segmented buttons; 6 or more: select; a number in a range: slider; a free number: input |
| Stat tile or plain number | three or more headline numbers, or a number with a change: tiles; one number in a sentence: plain text |
| Layout by pane width | under 480px: one column; 480 to 720px: two columns of tiles; over 720px: sidebar or toolbar plus content |

- **Sources for the control-choice table:** IBM Carbon's content-switcher usage text (Apache-2.0) may be cited. **Apple HIG and Material Design text is proprietary: we summarise in our own words and quote nothing.**
- **Open Design** (`github.com/nexu-io/open-design`, repository licence Apache-2.0): worth studying for its five-dimension self-critique scoresheet and its lint gate. I found no licence file in its subfolders and its `design-systems` folder holds third-party brands. So: **study only**; nothing is copied; a scoresheet is written in our own words; any folder we want to reuse from gets its licence checked first.

## 9. Existing artifacts (migration)

- An artifact with no `design` **renders exactly as today**: starter tokens plus the base layer. Nothing is rewritten, no version is added, no model runs. There is no bulk migration.
- The **Design** panel is available on every artifact. On one with no `design` it starts from **Calm** (the app's own look) and says that hard-coded colours stay as they are.
- A person who wants an old artifact rebuilt in the new look asks for it in chat ("apply a design"); that is a normal model run with the normal consent, producing a new version.

## 10. Measuring it, and the gate to turn it on

- The 20-prompt artifacts set runs **twice per model**: without the spec flow and with it, same seeds.
- **Design score** added to `dn eval artifacts`: mechanical (raw-colour findings, contrast failures, kit-part ratio, horizontal scroll, token coverage) plus a **judged** pairwise score by the second AI judge (ADR-0033), on screenshots.
- **Gate:** the flow is off by default and turns on when, on the local models we recommend, first-write-valid does not drop and the design score and the judged win-or-tie rate rise by the amounts the owner sets (proposed: first-write-valid within 2 points; mechanical score up 30%; judged win-or-tie at least 60%). Tokens and time cost per artifact are reported beside it.

## 11. Sandbox, CSP and security

| Area | Change |
|---|---|
| Frame CSP | **None.** `style-src 'unsafe-inline'` already allows the `dn-design` style element; `font-src` stays unset (system fonts only); no new origin, no network |
| New frame messages | `design/css` host to frame: a string the host built from validated values; length-capped on both sides; nonce and ready-state checked; the frame sets it as `textContent` of one known element; cosmetic only (§7) |
| Check report | frame to host: typed findings only (§5.2), the same kind of channel as the existing issues report; no source text, no HTML. **Untrusted and advisory**: validated strictly, never gates anything, labelled "reported by the artifact" |
| Host parsing | the one exception to C7 (§5.1): 4 KB, closed subset, no aliases or tags, fuzzed |
| Prose in DESIGN.md | model text: shown as text, never in CSS, and part of the model's prompt on later edits like any artifact text |
| Visual check | A.6's rules: its own sub-run, `artifact_patch` only, no chat tools; images stay inside the cloud-consent rules, and in addition: each image is tagged with the origins of the data it may show (artifact storage, tool results), sending one to a **cloud** model needs consent for images as well as for text, and images are never stored or logged |
| Storage | one column and one table in `dn-artifacts`; no new origin of data |

## 12. What this needs approved

1. **Artifact format and schema:** a `design` column on `artifact_versions`, a mutable `artifact_design_overrides` table, an optional `design` argument on two tools (§4).
2. **Dependencies:** **none added by this ADR** (`serde_yaml_ng` is reused). The kit later needs the Radix packages, `class-variance-authority`, `clsx` and `tailwind-merge`; each is MIT or Apache-2.0 and goes to the lead with its row. The DESIGN.md lint CLI (`@google/design.md`, which pulls in remark, unified, zod and citty) is **not** adopted: it is a Node program on an alpha spec, and our subset needs 200 lines of Rust and one contrast function.
3. **Sandbox and CSP:** no CSP change; one new host-to-frame message; one narrow exception to C7 (§11).
4. **Migration:** none for existing artifacts; they render as today (§9).

## 13. Options considered

| Option | For | Against |
|---|---|---|
| **A (recommended). DESIGN.md subset, compiled in the host, checked in the frame** | A published, readable format; strong models can write their own; the host stays small | One new host parser (small); alpha spec |
| B. Our own JSON schema instead of DESIGN.md | No dependency on an alpha spec | Not readable by other tools; a format nobody else has |
| C. Presets only, no file | Smallest; no parsing | A strong model cannot design; no export |
| D. Adopt `@google/design.md`'s CLI as the linter | Reuses their checks | A Node toolchain and six packages for what our subset needs in a small function; alpha |
| E. A theme for the whole app that artifacts inherit | No per-artifact file | Every artifact looks the same; the owner asked for each to fit its job |
| F. Several visual rounds | Catches more | ReLook (relayed): worse after the first; costs images each time |

## 14. Consequences

- **Good:** a model decides the look once, in about 600 tokens; two artifacts in a chat match; the person changes the look in a click; the common mechanical faults are caught by a program.
- **Costs:** about 600 more tokens in the first write; a second, short model step to write the spec (a small model may do it in the same turn); a new host parser; the kit's size in the library budget; one more panel to maintain.
- **Risks:** the DESIGN.md spec is alpha and may change, so we store the file as written and read only our subset, and pin `version: alpha`. A small model may ignore the kit however good the skill, which is why the check names the exact element. The panel cannot restyle an artifact that hard-codes its colours, which is why it says so.

## 15. Rollout (one PR each, in this order)

1. The format: column, table, tool argument, parser, compiler, four presets, `dn-design` style and the frame message, behind a setting that is off.
2. The `@almend/ui` kit (after the dependency approvals) and its library entry.
3. The check (§5.2).
4. The Design panel.
5. The one visual round on every artifact.
6. The skill, the eval's design score and the with/without run.
7. Turn the setting on by default only after §10's gate.

## 16. Questions for the owner, with recommended answers

| # | Question | Recommended |
|---|---|---|
| 1 | Save the person's design choices beside the file and merge them when read, instead of writing a new version per change? | Yes (§4) |
| 2 | Four presets named Calm, Warm, Forest and Graphite, system fonts only? | Yes |
| 3 | Approve the kit's dependencies when it is built (Radix packages, class-variance-authority, clsx, tailwind-merge)? | Yes, each with its row |
| 4 | Control size: compact 32px like the app, or roomier? (from the kit card) | **Decided by the owner (2026-12-24): compact (32px) for dashboards and tables, roomier (40px) for forms and documents** |
| 5 | Segmented buttons for modes and difficulty, and stat tiles as the default for headline numbers? (from the kit card) | Yes |
| 6 | One visual round on every artifact, off by default for models paid per use? | Yes; the capture method is settled in the PR |
| 7 | The icon mapping to the nearest real icon, shown in the pane's report? | Yes |
| 8 | The host parsing DESIGN.md (the exception to C7)? | Yes, small and fuzzed |
| 9 | Off by default until the eval gate in §10, with those thresholds? | Yes |
| 10 | Ship the kit components in this order if size is tight: Button, Card, Badge, Tabs, Field, Table, Stat tile, Segmented, Dialog? | Yes |

## Sources read (2026-12-24)

DESIGN.md README and `docs/spec.md` (Apache-2.0, alpha); `anthropics/skills`: `theme-factory`, `frontend-design`, `web-artifacts-builder` (each with its own Apache-2.0 `LICENSE.txt`); shadcn/ui (MIT); Radix Primitives and Radix Themes (MIT); tweakcn (Apache-2.0); IBM Carbon (Apache-2.0); Open Design (Apache-2.0 at the root; see §8). The ReLook claim in §5.2 and the v0 icon-mapping behaviour were relayed in the brief and not checked by me.
