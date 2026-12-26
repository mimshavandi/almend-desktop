# ADR-0001: Repo and crate layout

> **Name (2026-11-28):** the product is now called **Almend**. ADRs keep the wording they had when they were written.

**Status:** Proposed · **Date:** 2026-11-24 (amended 2026-11-26: `dn-jobs`; 2026-11-27: `dn-web`, `dn-licence` (ADR-0014 §9a); 2026-11-28: `dn-runtime`, ADR-0020; `dn-data`; `dn-memory`, ADR-0020 §4; `dn-sandbox`, ADR-0021; 2026-11-29: `dn-outlook`; 2026-12-12: `dn-node`; 2026-12-19: `dn-docs`) · **Deciders:** project owner


> **Amended by [ADR-0042](0042-two-licences-one-repository.md) (2026-12-25):** paid code moves into this repository under `commercial/`, licensed under the Elastic License 2.0 and switched on by the licence key.

## Context
The open-source app and any proprietary add-ons share one base. The app and every shared crate are public; proprietary add-ons live in a separate private repository. Almend suffered from copied helpers across 11 services with no shared package; we want one source of truth per concern from day one.

## Decision
Two repos, one Cargo workspace each:

1. **`almend-desktop`** (public, PolyForm Shield 1.0.0 since ADR-0017; Apache-2.0 before) — the source-available app and every shared crate:
   ```
   crates/
     dn-core        domain types: ids, model refs, slots, conversation, artifact, events
     dn-inference   InferenceBackend trait + llama.cpp backend (+ mistral.rs spike)
     dn-models      model catalogue, download, verification, fit estimation
     dn-providers   BYOK/remote providers (OpenAI, Anthropic, Gemini, OpenAI-compatible) + gateway policies
     dn-agent       skill/agent manifests, prompt registry, tool-use loop, executor
     dn-tools       MCP client, capability layer, risk + approval, side-effect ledger
     dn-artifacts   artifact store, versions, update protocol
     dn-knowledge   local index (FTS + vectors), ingestion, embedding
     dn-store       SQLite schema + migrations
     dn-secrets     keychain access
     dn-licence     the signed, offline licence file and its check (ADR-0013 §6, ADR-0014 §9a; added with the owner's approval, 2026-11-27)
     dn-sync        sync client (feature-gated)
     dn-plugin-api  stable trait surface that add-ons plug into
     dn-jobs        background-job scheduler, missed-run evaluation (dn-plugin-api's rules), held-approvals queue, run history; used by the app and the Node
     dn-node        the Almend Node engine: the device group, sync, background jobs and the licence check, run by `dn node` and by the desktop app (ADR-0014, ADR-0025; moved out of `dn` with the owner's delegation, 2026-12-12)
     dn-data        tabular files (CSV, XLSX, XLS, ODS) to a computed fact sheet; the model quotes it and never calculates (#366)
     dn-docs        the text of PDF and Word (DOCX) files attached to a chat: size, page and time limits, damaged and scanned files refused with a reason, no images read; the app searches that text for each question
     dn-web         web search providers (the user's own keys or SearXNG) and the local page fetcher: private-network guard, robots.txt, extraction to markdown; no Almend proxy (#369)
     dn-outlook     Outlook mail and calendar through Microsoft Graph for personal accounts with the person's own Entra app: a GET-only client and in-process read tools (#475; added with the owner's approval, 2026-11-29)
     dn-memory      the memory store: items with scope, trust and sources, the pending queue, purge by source (ADR-0020 §4; added with the owner's approval, 2026-11-28)
     dn-sandbox     runs a skill's script in a fresh OS sandbox per run: the run folder, the launcher, the watchdog and limits, collecting outputs, the self-test probe (ADR-0021; added with the owner's approval, 2026-11-28)
     dn-runtime     the agent runtime around dn-agent's loop: context assembler (token budgets, fixed slots, drop log), compaction; every model call goes through it (ADR-0020)
   apps/
     desktop        Tauri 2 app (Rust backend + web UI in apps/desktop/ui)
     cli            `dn` CLI: run models, run skills, benchmark (useful for tests and CI)
   skills/          built-in declarative skills
   evals/           eval datasets and harness
   docs/            contributor docs
   ```
2. **A private repository** for proprietary add-ons, which plug in through `dn-plugin-api`. It depends on `almend-desktop` crates by git tag.

## Options considered

| Option | Complexity | OSS hygiene | Cross-cutting change cost |
|---|---|---|---|
| A. One public monorepo, proprietary code behind features | Low | Bad — proprietary source is public | Lowest |
| **B. Public core repo + private add-on repo** | Medium | Good | Medium (version bumps) |
| C. One repo per component (3+) | High | Good | High; reintroduces copying |

## Trade-offs
B keeps the licence boundary physical and auditable. Cost: add-on changes needing core changes become two PRs; mitigated by keeping `dn-plugin-api` small and stable.

## Consequences
- Contributors only ever see `almend-desktop`.
- A build with add-ons is a different build target, not a runtime unlock hiding code in the open-source binary.
- Revisit if an add-on becomes open source: it can then move into the public repo.

## Action items
- T-GOV-01 create repos, T-GOV-02 workspace skeleton + CI, T-CORE-01 `dn-core` types.
