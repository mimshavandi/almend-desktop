# Testing guide

Which suites exist, how to run each one, and what CI runs on a pull request (`.github/workflows/ci.yml`). The gates every PR must pass are the three in [CLAUDE.md](../../CLAUDE.md): format, clippy and the workspace tests.

## The three gates, and what else to run before a PR

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Set `ALMEND_TEST_KEYCHAIN_ONLY=1` for tests, as CI does: no test may open your real system keychain, and `dn-secrets` panics if one does.
- Set `DN_MODELS_DIR` to a scratch folder for any test run, so nothing reads or writes your real models folder.
- `cargo test --workspace` runs on macOS, Linux and Windows in CI. Tests don't need a model, a key or a network; provider tests replay recorded responses.
- If you touched the UI: `cd apps/desktop && npm ci && npm run typecheck && npm test`.
- If you touched `unsafe` or a crate's `Cargo.toml`: `cargo run -p xtask-unsafe`.
- Before pushing, run `gitleaks git --staged` (or use the pre-commit hook).

## Suites

| Suite | What it covers | How to run it |
|---|---|---|
| Rust unit and integration tests | Every crate; the desktop app's tests run against a temporary database and a fake model | `cargo test --workspace`, or `cargo test -p <crate>` |
| App feature builds | The app under each Cargo feature CI builds: no default features, `dev-fake-model`, `updater`, `flatpak`, `connect-test-key` | `cargo test -p almend-desktop --features <feature>` |
| Provider tests | The adapters' HTTP, SSE and JSON handling against recorded responses in `crates/dn-providers/tests/fixtures/` | `cargo test -p dn-providers` |
| Live provider tests | The real providers, with your keys. Ignored by default and never run in CI | `cargo test -p dn-providers --test live -- --ignored --nocapture` (keys in `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`) |
| Generated types | The TypeScript types in `crates/dn-core/bindings` match the Rust types | `cargo test -p dn-core --features ts ts_bindings` |
| UI unit tests | The React UI with Vitest and Testing Library, finding controls by role and name | `cd apps/desktop && npm test` |
| UI type check | Strict TypeScript | `cd apps/desktop && npm run typecheck` |
| Artifact sandbox | The renderer and its frame, with Playwright | `cd ui/artifact-sandbox && npm ci && npm test` |
| End to end | The real app (debug build with the dev fake model) driven through WebDriver, including an axe accessibility check; Linux and Windows. macOS has no WebDriver for its webview, so it has a manual checklist | [apps/desktop/e2e/README.md](../../apps/desktop/e2e/README.md) |
| Design tokens and UI lint | The token build is current; the UI lint rules and their tests | `node ui/design-tokens/scripts/build.mjs --check`, `node ui/design-tokens/scripts/lint-ui.mjs` |
| Script tests | The release, packaging and Connect scripts under `scripts/` | `node --test "scripts/release/*.test.mjs"` (and `package`, `connect`) |
| Unsafe check | Which crates and functions may contain `unsafe` | `cargo run -p xtask-unsafe` |
| Licences | Every shipped crate, npm package and bundled library has an accepted licence and its text | `cd apps/desktop && npm run licenses -- --check` (needs `cargo-about`) |
| Supply chain | Advisories, licences, bans and sources | `cargo deny check advisories licenses bans sources` |
| Evals | What Almend does with a model, through the same agent loop: golden prompts, LongMemEval retrieval, speed. Not part of CI | [docs/eval/README.md](../eval/README.md); datasets in `evals/` |
| Benchmarks | How local models perform on 8, 16 and 32 GB machines | [docs/benchmarks/README.md](../benchmarks/README.md) |

## What CI runs

On every pull request and every push to `main`:

| Job | What it does |
|---|---|
| `secrets` | gitleaks on the pull request's own commits. Full-history scans run on pushes to `main` and weekly (`secrets-full.yml`). |
| `rust` | On macOS, Linux and Windows: format, clippy and `cargo test --workspace`; on Linux also the sandbox's network tests; on macOS and Linux an MoE offload test with a small downloaded model; then the desktop app's feature builds listed above. |
| `unsafe-code` | `xtask-unsafe`, built from the base branch so a PR can't change the checker that checks it. |
| `ios-core` | Builds the iPhone core as an XCFramework. |
| `design-tokens` | Token build check, UI lint and its tests, and the script tests. |
| `ui` | `npm ci`, type check, Vitest, and the generated-types check. |
| `e2e`, `e2e-windows` | The end-to-end specs on Linux and Windows. Both jobs are required checks, and the Windows one includes the artifact webview isolation spec: **every Tauri upgrade must pass it**. |
| `licences`, `supply-chain` | The licence check and `cargo deny`. |

Other workflows:

- `changelog`: a pull request may not add lines to a released section of `CHANGELOG.md` (the label `changelog: edit released` allows a correction).
- `artifact-sandbox`: the sandbox's tests, when `ui/artifact-sandbox` or the update vectors change.
- `flatpak`, `msix`, `vulkan`: packaging checks, when their files change or on demand.
- `preview`, `release-preview`: unsigned preview builds, and installers for every system with a smoke test on each, started by hand or by a tag.
- `cache-cleanup`: keeps the Actions cache under the repository's limit.

## Writing tests

- Test behaviour a person could notice, through the public function or the command, not the private steps.
- A bug fix starts with a failing test. A feature with several steps gets a check for each.
- Persistence tests use a temporary database (`dn_store::open_connection` on a path in a temp folder, or `AppState::open_for_tests`), never the real app-data folder.
- A test that needs a secret store uses the test keychain mode above, never the real keychain.
- A provider or tool test replays a recorded response; it never calls out. Redact keys, ids and signatures from a recording before you commit it.
- UI tests find controls by accessible role and name: that also catches missing labels.
- Don't commit model files. The one model CI downloads is pinned by revision and checksum in `ci.yml`.
