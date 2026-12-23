# Architecture overview

How Almend Desktop is put together, for someone about to change it. The decisions behind each part are in [docs/adr/](../adr/README.md); this page says how the parts fit and where to look. The crates are listed in the [crate map](crate-map.md).

## The shape

- **One Rust engine, several ways to run it.** The desktop app (`apps/desktop`), the `dn` command-line tool (`apps/cli`) and the Almend Node (`dn node`, or inside the app) share the same crates ([ADR-0014](../adr/0014-demios-node.md)). The iPhone app uses `dn-mobile`.
- **The Rust side owns all state and logic.** The web UI in `apps/desktop/ui` (React 19, strict TypeScript, Radix, design tokens from `ui/design-tokens`) renders and calls typed commands. It has no logic of its own to decide what is allowed ([ADR-0002](../adr/0002-desktop-shell.md)).
- **Everything is local.** There is no Almend server. Chats, projects, memory, artifacts and tool history live in one SQLite database on the person's computer, encrypted with a key kept in the system keychain ([ADR-0007](../adr/0007-local-storage-and-secrets.md), [ADR-0038](../adr/0038-local-data-encryption.md)).

## Crossing from the UI to Rust

- Every command the UI can call is a function in `apps/desktop/src/commands.rs` (and a few `commands` modules next to the features), registered in `generate_handler!` in `lib.rs`, listed in `build.rs`, and granted in `capabilities/default.json`. The webview gets no plugins. A command that isn't listed doesn't exist for the UI.
- The TypeScript signatures are in `ui/src/ipc/commands.ts`. The types of `dn-core` come from generated bindings (`crates/dn-core/bindings`, made with `ts-rs`); CI fails if they are stale.
- Long-running work reports back over a Tauri `Channel`: `ChatEvent` for an answer being written, `ToolEvent` for approval cards and tool-server status.

## One chat turn

1. The UI calls `send_message` with a channel for events (`commands.rs`). `apps/desktop/src/chat.rs` stores the user message and a placeholder assistant message, and returns them at once.
2. The model is chosen from the chat's `ModelRef` (`dn-core`): `Local` runs in process through `dn-inference`; `Byok` and `Remote` go through a `dn-providers` adapter. All of them implement `dn_core::chat::ChatModel`; the agent loop uses only that trait.
3. `dn-runtime` assembles each model call's prompt (`TurnBuilder`, `assemble`): fixed slots, the model's real token budget, memory and project knowledge, summaries of earlier messages.
4. `dn_agent::run_loop_with` runs the loop: model, then tools, then model, until the answer is done or a stop rule fires (a call repeated three times, three tool errors in a row, a time limit, a token limit). It emits `AgentEvent`s; `chat.rs` turns them into `ChatEvent`s.
5. Tool calls go to a `ToolExecutor`. In the app that is `RunTools` (`apps/desktop/src/artifacts.rs`): the artifact tools, the data tools, chat search and `contrast_check` are handled there, and every other call goes to the `dn-tools` executor, which owns MCP servers, add-on tools, risk tiers, the approval gate and the side-effect ledger. A tool that changes something waits for the person's answer (`respond_approval`).
6. Results are capped (the model reads the first part; the rest stays readable with `tool_result_more`), tagged with where the content came from (origins, [ADR-0022](../adr/0022-data-origin-and-retention.md)), and stored. The finished message is saved with `store::finish_message_with_origins`, and a `Done` event ends the turn.

Stopping an answer, or everything (`stop_generation`, `stop_everything`), cancels a token the loop and its tools watch.

## Where state lives

- **The database** is `almend.sqlite3` in the app-data folder. Each crate that stores data owns its tables, prefixed by the crate (`artifact_`, `tool_ledger_`, and so on), and exports `pub fn migrations() -> &'static [&'static str]`. `dn-store` composes and runs them; the app lists every set in `migration_sets()` in `apps/desktop/src/state.rs`. A crate never reads another crate's tables.
- **Secrets** (provider keys, tokens, the database key) are in the system keychain through `dn-secrets`. Values never go to SQLite or logs.
- **Files:** project file copies, downloaded models and skills are in folders beside the database. `ALMEND_DATA_DIR` moves them for a throwaway profile.

## The pieces that need the most care

- **Tools and approvals** ([ADR-0006](../adr/0006-tools-mcp-capabilities.md), [docs/security/mcp-tools.md](../security/mcp-tools.md)): each tool has a risk tier (`Read`, `LowWrite`, `ExternalWrite`, `Destructive`, `Sensitive`); only reads run without asking by default. The card must show the exact arguments, because the model may have been prompt-injected.
- **Artifacts** ([ADR-0004](../adr/0004-artifacts-runtime.md), [ADR-0024](../adr/0024-artifacts-target-architecture.md), [docs/security/artifact-sandbox.md](../security/artifact-sandbox.md)): models make them only through tool calls. They render in a sandboxed frame served from the `artifact` URI scheme, built from `ui/artifact-sandbox`, with no network unless the person allows it for one artifact. On Windows the frame is a separate webview ([ADR-0012](../adr/0012-windows-artifact-webview.md)).
- **Where content came from** ([ADR-0022](../adr/0022-data-origin-and-retention.md), [data-origin.md](../design/data-origin.md)): content from a connected service carries its origin, expires after 30 days and goes to a cloud model only with consent.
- **Local tool servers** run in an OS sandbox by default (`dn-sandbox`, [ADR-0021](../adr/0021-skill-scripts.md)).
- **Devices and the Node** ([ADR-0014](../adr/0014-demios-node.md), [ADR-0016](../adr/0016-demios-relay.md), [dn-sync design](../design/dn-sync.md)): devices pair over a TLS 1.3 channel with device keys and check numbers, sync records encrypted end to end, and answer held approvals with signed messages. The Relay only forwards ciphertext.
- **Model files** ([ADR-0003](../adr/0003-inference-layer.md), [ADR-0011](../adr/0011-model-sources.md)): downloads are verified; a model is checked for known problems before it first loads; a signed list of blocked models ships with the app.

## Rules that apply to every change

From [CLAUDE.md](../../CLAUDE.md) and [CONTRIBUTING.md](../../CONTRIBUTING.md):

- `dn-core` types are contracts: change them only with an ADR reference.
- No `unsafe` outside the pinned exceptions (`cargo run -p xtask-unsafe` checks them).
- No secrets, model files or `.env` in the repository.
- A new dependency needs a row in [docs/dependencies.md](../dependencies.md) and a maintainer's OK.
- Errors stay typed and visible. A replaced path is removed; there are no silent fallbacks.
