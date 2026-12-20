# ADR-0009: Security and supply-chain baseline

**Status:** Proposed · **Date:** 2026-11-24

## Context
The predecessor codebase (Demios) carries history and delivery practices we do not want to inherit. The new repos must start clean, with secret scanning and tests gating every change from the first commit.

## Decision
- New repos start with **fresh history**; no `git subtree`/filter-branch import from Demios. Ported content enters as new files reviewed in PRs.
- **gitleaks** pre-commit hook + CI job on every PR from commit 1 (`.gitleaks.toml` with no allowlist by default).
- CI gates on every PR: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`, `cargo deny` (licences + advisories), `cargo audit`, UI typecheck (strict) + tests. Release builds only from tags after CI.
- `#![forbid(unsafe_code)]` in all crates except the FFI boundary in `dn-inference`.
  - Also excepted since 2026-11-26 (owner approved): the phone crate `dn-mobile`, for UniFFI-generated bindings only, checked in CI ([ADR-0019](0019-iphone-app.md) §2).
- Signed, notarised releases (Apple notarisation, Windows Authenticode), Tauri updater with signature verification.
- No telemetry by default; opt-in only and documented.
- New dependencies need a line in `docs/dependencies.md` (why, licence) — mirrors the Demios "ask before adding dependencies" rule.
- Artifact sandbox and MCP tool execution get dedicated threat models (T-ART-05, T-CON-05).

## Addendum: a secret found in a call or a file asks the person (#1244, 2026-12-20)

The owner decided (2026-12-19) that a secret found in tool arguments or results asks the person before it goes anywhere, and that the search index skips such a file and says so instead of masking it.

- **Detection.** The rules of the activity list's redaction (`dn_tools::redact`: 36 Gitleaks token rules, our URL-password, `Authorization`/`Bearer` and `name=value` patterns, and argument names such as `password`). No new library. Arguments use all of them, including `name=value` and argument names. Results, error text and files use only the token shapes, a password in a URL and `Authorization`/`Bearer` values: ordinary text such as `token: string`, `max_tokens: 1000` or a `next_page_token` field is not a hit. They are scanned whole (no size cut). A value that can't be scanned (a pattern at its limit, or over 16 MiB) counts as a hit: it asks, never guesses.
- **Arguments.** A hit makes the call ask, whatever its tool's risk, policy and grants say, also for a read, also from a job. Only Allow once or Deny; "Allow 8 hours" is not accepted.
- **Results.** A hit in a result or in a server's error text asks "Let the result of ‹tool› through?" before the result goes to the model or is kept in the chat. The card names the tool and never shows the result. Denied: the model is told the result was withheld, and the ledger records the call as refused, so a retry with the same key doesn't replay it. The ledger and the activity list keep redacted copies either way; a write has already happened when its result is withheld.
- **Search index.** A project file with a hit is left out of the index whole, and the project's files list says "isn't searchable: it looks like it holds a key, token or password". Not stored; recomputed each time the project is indexed.
- **Held calls.** A held call whose arguments hold a secret asks again, with this card, instead of using the answer given on a card that didn't say so.
- **Not covered here.** What the app's own data tools read from a project file for the model (a spreadsheet's rows) is not scanned: only the search index and tool servers' results are; a non-UTF-8 file isn't read by the index either. A refused result of a write is recorded as outcome unknown, not failed, because the write ran. Streamed replies and chat-history files are not scanned (the past-chats index can hold a result the person allowed through); the list of unsearchable files is kept in memory and is empty after a restart until the project is indexed again; text the person types is theirs.
