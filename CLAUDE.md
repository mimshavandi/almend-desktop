# CLAUDE.md

Guidance for Claude Code sessions in almend-desktop.

- This is the source-available (PolyForm Shield 1.0.0, ADR-0017) Almend Desktop app and its shared crates. Public docs index: `docs/README.md`; architecture decisions: `docs/adr/`. Maintainers track tasks and planning privately; your brief names your task IDs.
- Work only on the task IDs in your brief; one worker per set of crates. Report to the lead session, not the owner.
- `dn-core` types are contracts: change them only with an ADR reference, and tell the lead.
- No `unsafe` (workspace lint forbids it); only `dn-inference` may opt out for the llama.cpp FFI, with a comment per block. Pinned exceptions, checked by `cargo run -p xtask-unsafe`: dn-mobile (UniFFI's generated code), dn-sandbox's launcher, and dn-models' `windows_file_identity` (#471).
- Never commit secrets, model files or `.env`. Keys live in the OS keychain (`dn-secrets`).
- Gates before every PR: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Never copy code or text from the private repo this project was started from; port contracts and cite `<repo>@<sha>:<path>` in the PR body.
- Don't add dependencies outside the approved set in `docs/dependencies.md` without asking the lead; record every one in `docs/dependencies.md`.
- Persistence: crates that store data use `rusqlite` against a `&rusqlite::Connection` the app passes in, and export `pub fn migrations() -> &'static [&'static str]` (their own tables, prefixed by crate, e.g. `artifact_`, `tool_ledger_`). `dn-store` composes and runs them. Don't reach into another crate's tables.
- Chat: local backends and providers implement `dn_core::chat::ChatModel`; the agent loop only uses that trait.
- Per-model tuning (chat template, reasoning level, tool format, length limits, sampling): read `docs/models/tuning-log.md` first, and write your prediction there before the run and what you observed after it.
- Shared files (`Cargo.toml` workspace deps, `docs/dependencies.md`) will conflict between workers: rebase on `main` before opening a PR and keep edits to them minimal.

## How to work

- Before coding, state the assumptions your change rests on. If the brief can be read two ways, or a simpler approach would do, ask the lead instead of guessing.
- Write the least code that does the task: no features nobody asked for, and no abstractions for something used once. This never means hiding failures: errors stay typed and visible, and there are no silent fallbacks.
- Touch only what the task needs. Don't reformat, rename or "improve" nearby code. Remove only what your own change left unused. Report unrelated problems to the lead; don't fix them in the same PR.
- Turn the task into checks before you build it: a failing test first where you can, and for multi-step work a short plan with a check for each step.
