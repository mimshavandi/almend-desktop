# ADR-0023: A skill and tool-server scanner in Rust, ported from SkillSpector

**Status:** Accepted (owner, 2026-11-29) · **Date:** 2026-11-29 · **Deciders:** project owner, lead · **Extends:** [ADR-0018](0018-connect-catalogue.md), [ADR-0020](0020-agent-runtime.md) (§7), [ADR-0021](0021-skill-scripts.md) · **Upstream:** [NVIDIA/SkillSpector](https://github.com/NVIDIA/SkillSpector) (Apache-2.0), analysed at `aadffa3c4284877924df1b63e559ec3e8318281c` (v2.13.7)

## Context

Skills (ADR-0020 §7) are instructions, and some carry scripts that run in the sandbox (ADR-0021). Tool servers come from the Connect catalogue (ADR-0018) or are added by the person. A skill or a tool's description can carry a prompt injection, a hidden instruction, a credential grab or an exfiltration path. ADR-0021's sandbox limits what a script can *do*. Nothing today looks at what a skill or a tool definition *says* or *contains* before it's used.

NVIDIA's SkillSpector is a static scanner for exactly this. The owner asked (2026-11-29): *"Can't we turn it to rust and have it in our app to also check users skills before installation or before running? If possible then do 1,2,3"*. That means a Rust scanner used in three places:
1. **CI:** scan every bundled and adopted skill, and fail on high severity.
2. **The Connect catalogue:** scan each entry before it's signed.
3. **The app:** scan the person's added or imported skills before install, and again before a skill's script first runs or after the skill changes.

What SkillSpector is, from reading it (nothing of it was run):
- About 128k lines of Python.
- A pipeline of roughly 30 analyzers and about 103 rule ids.
- Severity and confidence scoring into three bands, with JSON and SARIF output.
- Careful handling of untrusted input: size caps, symlinks refused, archives parsed safely, and a scan marked incomplete rather than passed when a limit is hit.
- By default it calls an LLM provider and OSV.dev over the network.

The scanner is **defence in depth**. It never replaces ADR-0021's sandbox, approvals or the risk levels: a skill that passes the scan still runs sandboxed and still asks.

## Decision

### 1. One crate, one CLI, three callers

- **`crates/dn-skillscan`** (new crate, owned by W-tools):
  - **Input:** a skill folder, a single `SKILL.md`, or a tool-server description (tool names, descriptions, input schemas, and the server's declared permissions).
  - **Output:** findings (rule id, severity, confidence, file, line, evidence excerpt), a score, a band, and a completeness record.
  - **Format:** JSON (our own, stable), plus SARIF 2.1.0 for CI.
  - **No network,** no subprocesses, no unsafe code.
- **`dn skill scan <path> [--format json|sarif] [--fail-on high|critical]`** in the existing `dn` CLI. It exits `0` when the gate passes, `1` when it fails, and `2` on error. CI and catalogue signing call this, never Python.
- **The app** calls the crate directly (§6).

### 2. What is ported

Every family below is ported with its rule ids kept, so findings line up with SkillSpector's documentation:

| Family | What it finds | How we do it |
|---|---|---|
| **Static patterns** (prompt injection P*, data exfiltration E*, credential access, obfuscation, tool misuse, privilege escalation PE*, supply chain SC1–3, …) | Instructions and code that read secrets, send data out, hide text, or override the agent | Rules as data (id, severity, confidence, pattern, file kinds, context guards), matched with `regex`. Patterns that need lookaround or backreferences use `fancy-regex`, with a backtracking limit. |
| **Python AST** (AST1–10) and **taint** (TT1–6) | Dangerous calls (`eval`, `subprocess` with a shell, `pickle`), and data flowing from secrets or files to the network | `tree-sitter-python`. Upstream uses CPython's `ast`; parity is measured (§5). |
| **Shell, JavaScript and TypeScript AST** | The same for scripts in those languages | `tree-sitter-bash`, `-javascript` and `-typescript`, the grammars upstream uses |
| **PowerShell, YAML, JSON, Markdown** | Hooks, settings, front matter, hidden Markdown | Upstream's hand-written tokenizers, ported. YAML front matter is read with `serde_yaml_ng` (already approved). |
| **MCP least privilege** (LP1–4) | Declared permissions wider than the tools need | Ported. For tool servers, we read the catalogue entry's declared scopes and tools. |
| **Tool poisoning** (TP1–3) | Hidden content, homoglyphs, parameter injection in tool descriptions | Ported. The homoglyph table is generated from Unicode's confusables data (UTS #39). TP4 is LLM-only and is left out (§3). |
| **Rug pull** (RP1–3), **bundled hooks and settings** (BH1–4) | A skill that can change itself after review; hooks that run outside the agent | Ported |
| **YARA rules** | The upstream rule file `agent_skills.yar` (5 rules, Apache-2.0, NVIDIA) | Translated into our rule format. These are plain string sets with "any of them" conditions, so no YARA engine is needed (§4). The other upstream YARA files are excluded (§5). |
| **Scoring and severity** | Score, band and gates | Ported exactly: CRITICAL/HIGH/MEDIUM/LOW = 50/25/10/5 points, times confidence. A repeated rule counts 1, then 0.5, then 0.25, then nothing more. Executable files ×1.3, capped at 100. Some rules force a score of at least 51. Bands: 0–20 **Safe**, 21–50 **Caution**, 51 and over **Do not install**. |
| **Input safety and completeness** | — | Ported: size and file-count caps, no-follow opens (symlinks refused), safe archive reading. A **wall-clock budget per file**, checked between pattern matches, since `fancy-regex`'s backtracking limit counts per match attempt and total work is positions × limit × patterns. A limit hit, a regex that stops at its backtracking limit (an error, never "no match"), or a tree-sitter ERROR or MISSING node makes the scan **incomplete** (§8). |
| **Normalised view** | Evasion by Unicode lookalikes, invisible characters, case | Patterns run on the raw text and on an NFKC, case-folded view with default-ignorable characters removed. Confusables (UTS #39) feed both TP2 and this view. |

### 3. What is left out or changed

- **The LLM pass (meta-review, TP4): left out of the first version.** Upstream turns it on by default and sends findings to a cloud provider. If it comes later, it runs only on the person's own configured model, through the shared runtime (ADR-0020). It would be off by default, under ADR-0022's consent rules, and never a call we make to a service of our own. Tracked as an issue.
- **OSV dependency lookups (SC4): left out of the first version.** Upstream calls `api.osv.dev` by default. If it comes back, it uses a local snapshot shipped with a release and nothing goes over the network. Tracked as an issue.
- **Fetching skills from Git URLs and remote archives: left out.** The app and the CLI scan local files only. Imports are read from disk the way the app already reads them.
- **Baseline suppression files: left out of the app.** The CLI has the same mechanism for CI, kept in the repository and reviewed like code.
- **The default network setting is off:** none at all, by construction. The crate doesn't depend on an HTTP client.

### 4. New dependencies (the owner's OK is asked here)

| Crate | Version | Licence | Why | Notes |
|---|---|---|---|---|
| `tree-sitter` | 0.27.2 | MIT | AST parsing | Compiles C with `cc` (already in the build) |
| `tree-sitter-python` | 0.25.0 | MIT | Python AST and taint | Grammar in C |
| `tree-sitter-bash` | 0.25.1 | MIT | Shell scripts | Same version as upstream |
| `tree-sitter-javascript` | 0.25.0 | MIT | JS | Same as upstream |
| `tree-sitter-typescript` | 0.23.2 | MIT | TS, TSX | Same as upstream |
| `fancy-regex` | 0.20.2 | MIT | The patterns that need lookaround or backreferences (about 290 upstream) | Already in `Cargo.lock` through another crate; becomes a direct dependency. Every use has a backtracking limit. |
| `unicode-normalization` | 0.1.26 | MIT/Apache-2.0 | NFKC for the normalised view (§2) | Added after acceptance; approved by the owner on 2026-11-29. Already in `Cargo.lock` through another crate; becomes a direct dependency. |

**Not proposed: `yara-x` 1.25.0 (BSD-3-Clause).**
- **Weight:** it always brings `wasmtime`, about 64 direct dependencies with a JIT compiler.
- **JIT on macOS:** in a signed macOS app, a JIT needs the `allow-jit` hardened-runtime entitlement.
- **Little to gain:** the only YARA rules we may use are five plain string rules, which our own engine expresses directly.
- **If YARA is wanted later** (for example for third-party rule sets with clear licences): `yara-x` with default features off and the `pulley` interpreter (no JIT), in the CLI first. That would be a new decision.

Each dependency is recorded in `docs/dependencies.md` in the PR that adds it, and passes the existing `licences` and `supply-chain` CI jobs.

### 5. Licensing, attribution and parity

- **Apache-2.0 port:** the ported rules, patterns and scoring are derived from SkillSpector (Apache-2.0).
  - `crates/dn-skillscan/NOTICE` carries upstream's copyright and licence notice, the commit we ported from, and a statement of what was changed.
  - Each rule file names its upstream source file.
  - The repository's third-party list gains an entry.
  - Our crate stays under our licence (ADR-0017). The ported parts keep their Apache-2.0 notice.
- **YARA files, one by one:**
  - `agent_skills.yar`: SPDX Apache-2.0, NVIDIA. **Ported.**
  - `cryptominers.yar`, `hacktools.yar`, `webshells.yar` and `malware.yar.b64` (stored base64-encoded): no licence stated, "based on" Neo23x0/signature-base. `webshells.yar` names that upstream's licence as the Detection Rule License 1.1, which isn't OSI-approved and limits commercial use. **Excluded, all four,** and nothing derived from them, including their strings.
- **`THIRD_PARTY_NOTICES.md`** upstream lists 12 runtime dependencies. It leaves out tree-sitter and its grammars, the Unicode data, and the rule sets above. We don't rely on it. Every licence we take on is checked at its source, as above.
- **Unicode confusables data:** Unicode License v3 (OSI-approved), with its notice included in `NOTICE`.
- **Before the first rule PR:** every ported pattern and string is checked against the four excluded YARA files, and anything that matches one of them is dropped, even if it also appears elsewhere upstream.
- **Parity:** upstream has no input-and-expected-output data files, so we make them once.
  1. **Golden cases:** the 33 fixture skills, the 8 pattern snippets and the 45-entry evasion corpus from upstream's tests. They're copied with their licence notice into `crates/dn-skillscan/tests/golden/`.
  2. **Expected results:** generated **once**, by a maintainer, on their own machine:
     - SkillSpector at the pinned commit, `--no-llm` with OSV off, and `--yara-rules-dir` holding only `agent_skills.yar`, so no finding from the excluded rule files enters the golden data;
     - its dependencies installed from hash-pinned `requirements` (recorded in `tests/golden/README.md`) into a throwaway environment, before the network is cut;
     - run in ADR-0021's sandbox with no network;
     - the JSON results committed next to the inputs.

     Python never runs in CI or in the app.
  3. **Measured agreement:** CI compares our findings with the golden results.
     - **Rule-level agreement:** the share of (file, rule id) pairs both tools report, out of all pairs either reports.
     - **Band agreement:** the share of skills given the same band.
     - **Targets:** at least 95% and 100%, respectively.
     - **Disagreements:** listed in `tests/golden/DEVIATIONS.md`, each with a reason. Python AST versus tree-sitter is the expected source.
  4. **Later:** upstream's inline snippet assertions are extracted into further golden cases in later PRs, by reading the tests, never by running them in CI.

### 6. In the app

- **What is scanned is what runs.** Installing a skill copies it into an app-owned, content-addressed store, and only that copy is scanned and used.
  - The copy holds regular files only. Symlinks, hardlinks (`nlink > 1`), special files, alternate data streams and names that collide under NFC or case-folding are refused.
  - The skill's hash is a hash of a sorted manifest: path bytes, file type, mode (the exec bit included), size and content hash.
  - The sandbox mounts that copy read-only, and the hash is checked again at each launch (as ADR-0021 already does for bundles).
  - Editing the skill means installing a new version, which is scanned again.
- **Files the scanner can't read aren't allowed in a user skill:** Python bytecode (`.pyc`, `__pycache__`), `.pth` files, `sitecustomize`, and native modules (`.so`, `.dylib`, `.dll`, `.node`). The skill's package bundle (ADR-0021 §4) is scanned like the skill, or must come signed in a managed runtime.
- **When it runs:**
  - when the person adds or imports a skill;
  - before a skill's script first runs (ADR-0021 §6);
  - when the scanner version or its ruleset changes, for every installed user skill.

  Results and overrides are kept by (skill hash, scanner version, ruleset hash).
- **Out of process and sandboxed.** The scan runs as a child process (`dn skill scan`) in ADR-0021's sandbox, with:
  - no network;
  - read-only access to the stored copy;
  - memory and CPU limits;
  - a kill on timeout.

  The tree-sitter grammars (C, including hand-written scanners) therefore never run next to the app's keychain or data. A crash, kill or timeout means "couldn't be checked", which blocks install.
- **What happens by band:**
  - **Safe:** allowed.
  - **Caution:** allowed after the person reads the findings and confirms.
  - **Incomplete coverage:** any script or instruction file (`SKILL.md`, scripts, hooks, settings) not fully read counts as **Do not install**; upstream also floors this at 51 (SC9). Incomplete coverage of other files counts as Caution.
  - **Do not install,** or any CRITICAL finding: **blocked**.
    - The person can install it anyway only from the skill's page, through a dialog. The app's own explanation of the risk comes first, in its own words. The skill's text and evidence are shown only as quotes, truncated and stripped of control and bidi characters, so the skill can't argue for itself.
    - The override is kept for that exact (hash, scanner version, ruleset) only.
    - **No override at all** for CRITICAL findings in the exfiltration, credential-access and bundled-hook families.
- **No silent results:** a scan that fails to run blocks install with a clear message ("the skill couldn't be checked"). It never counts as a pass.
- **Bundled skills and catalogue entries** aren't scanned in the app: CI and signing already did that, and no override exists for them.
- **Tool servers, added or from the catalogue:** their live tool descriptions are scanned for tool poisoning (TP1–3) and prompt injection when they connect and on every `tools/list_changed`. For a catalogue server, they are also compared with the signed entry, and a difference is shown. That's a **signal** in the tool review (#516: never a silent block). The person decides, as today.
- **The UI** (findings view, confirm dialogs, the skill page's scan status) goes to the Design System for the owner's review before it's built.

### 7. CI and catalogue signing

- **CI (1):** one new job in `ci.yml`, `skill-scan`, which runs `dn skill scan --all-skills --format sarif --fail-on high`. It fails on:
  - any HIGH or CRITICAL finding;
  - the Do not install band, even when it comes from many MEDIUM findings;
  - any incomplete scan.

  `--all-skills` finds every `SKILL.md` in the repository: `skills/`, add-on skills, and any under `apps/`, `evals/` or `packaging/`. The CLI's baseline file sits behind CODEOWNERS. The SARIF report is uploaded as an artifact. The owner approved this workflow change with the task, and the job calls only our own CLI.
- **Catalogue (2):** `scripts/connect/sign-catalogue.mjs` runs `dn skill scan --catalogue apps/desktop/connect/catalogue.json` before it signs.
  - Each entry's declared tools, scopes and data text are scanned: LP, TP and the prompt-injection patterns.
  - Any HIGH stops signing with the findings shown. The owner fixes the entry or records a reasoned exception in the entry's review notes. The signer never just retries.
  - The scan result's hash goes into the signed payload. `check-signature.mjs` runs the scan again and refuses a signature whose recorded result doesn't match, so signing without scanning fails.
  - An exception is bound to the entry's hash.

### 8. What the security read of this ADR changed

Before opening, the design was read for ways a skill could get past the scanner or abuse it. That read added:
- the content-addressed store, the manifest hash and the read-only mount (§6);
- incomplete coverage of scripts counting as Do not install (§6);
- refusing bytecode and native files (§6);
- the out-of-process, sandboxed scan (§6);
- per-file wall-clock budgets and the normalised view (§2);
- an override dialog that leads with the app's own words and has no override for the worst findings (§6);
- the stricter CI and signing gates (§7);
- the golden run limited to the usable YARA file (§5).

CI also gains adversarial inputs for every pattern that uses `fancy-regex`, and those patterns are rewritten to plain `regex` wherever possible.

## Consequences

- **Every step is covered:** a skill is checked at three points (in CI, at signing, and in the app before install and before its scripts run) without Python anywhere.
- **The app gains a C build step** for the tree-sitter grammars (as dn-inference already has llama.cpp), and roughly 15–25k lines of Rust to maintain. Upstream moves fast (65 releases), so rule updates are ported deliberately, each with its golden cases, not synced automatically.
- **Some upstream findings won't be reproduced exactly** (Python AST versus tree-sitter), and the deviations list says which.
- **People can still install a skill marked Do not install,** knowingly, for that exact content. The sandbox and approvals still apply.

## Alternatives considered

- **Run SkillSpector itself (Python) in CI and the app.** Rejected by the owner's constraint: no Python in the app or in CI. It would also bring its network defaults.
- **Use `yara-x` for the YARA rules.** Not now (§4).
- **Only the CLI, no in-app scan.** Doesn't cover the person's own skills, which is the case the owner asked about.
- **Scan at install only.** A skill can change after install (RP1–3), so we scan again on any change of the folder's hash.

## Plan, after acceptance (one PR each, each with a security review)

1. **dn-skillscan core:** rule format, the regex engine with limits, input safety and completeness, scoring, JSON output, and the static pattern families. Golden cases with the agreement report.
2. **AST and taint** with tree-sitter (Python, shell, JS, TS), and the hand-written tokenizers.
3. **MCP LP, TP and RP, BH,** the ported YARA rules, SARIF output, and `dn skill scan`.
4. **CI job and catalogue signing** (§7).
5. **In the app:** install and first-run scans, cached by hash, plus the tool-description signal (#516). This follows the Design System review.

Issues to file:
- the LLM pass as an opt-in on the person's own model;
- offline OSV snapshots;
- extracting more golden cases;
- `yara-x` if third-party rule sets are wanted.

## The owner's answers (2026-11-29)

1. **New dependencies:** yes, all six crates in §4.
2. **No YARA engine:** yes. The one Apache-2.0 file is ported as rules; the other four are excluded.
3. **The in-app override:** offered to the person, kept narrow as §6 describes. It applies per exact content, scanner version and ruleset, the app's own words come first, and there's no override for CRITICAL exfiltration, credential or hook findings.
4. **The one-time parity run:** yes, as §5 describes. It uses a pinned and verified commit and runs sandboxed and offline, outside the repository. Only the golden results are committed, with attribution.
