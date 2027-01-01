# Adding a provider, a tool or an artifact type

Each section lists the places a change touches, in the order to do them, taken from how the existing ones are built. Start by reading one existing example next to your change; the file names below say which. Anything that changes a `dn-core` type, the approval rules or what leaves the computer needs an ADR or an amendment first ([CONTRIBUTING.md](../../CONTRIBUTING.md)).

## A model provider

**First check whether you need code.** A server that speaks the OpenAI Chat Completions API (Ollama, LM Studio, vLLM, OpenRouter and similar) already works through `ProviderKind::OpenAiCompatible`: the person adds it under **Settings → Models → Model servers**. A provider with a free plan can get a ready-made entry in `crates/dn-providers/src/presets.rs` (data only: the address, the free limits and what the provider does with prompts, each from the provider's own pages).

A provider with its own API needs an adapter:

1. **Write the adapter** in `crates/dn-providers/src/<name>.rs`. It implements `dn_core::chat::ChatModel` (`chat` returns a stream of `StreamEvent`; `limits` and `count_tokens` are optional) and `ProviderAdapter` (`provider_id`, `kind`, `list_models`, and optionally `probe_capabilities` and `validate`). Copy the structure of `anthropic.rs` or `gemini.rs`: streaming over SSE (`sse.rs`), the shared `Inner` state, tool calls mapped to and from `dn_core::chat::ToolCall`, usage into `dn_core::chat::Usage`.
2. **Register the kind** in `crates/dn-providers/src/adapter.rs`: a `ProviderKind` variant, its `default_base_url` and `requires_key`, and its arm in `build`.
3. **Follow the gateway rules** in `policy.rs`: an optional parameter the provider rejects is dropped and the call retried once; `ReasoningPolicy` decides thinking; failures are `CoreError::ModelUnavailable` with recovery actions a person can follow. Context sizes come from `limits.rs`; when nobody knows one, it stays unknown (the app never guesses it).
4. **Offer it in the app** by adding a `ProviderDef` (id, name, the provider's terms link, kind) to `PROVIDERS` in `apps/desktop/src/models.rs`. The Providers tab and the key check are built from that list; the models come from the adapter's `list_models`, filtered to chat models by `dn_providers::listing::chat_models`. The key is stored in the keychain under `SecretId::provider(id)`; never in the database or in logs.
5. **Tell people what leaves the computer:** `docs/user/models.md`, the privacy summary in the app (`ui/src/components/privacyText.ts`) and, if the owner approves the wording, the privacy policy in `docs/legal/`. Add a line to `CHANGELOG.md` under `[Unreleased]`.
6. **Test it with recorded responses**, not the network. `crates/dn-providers/tests/providers.rs` replays files from `tests/fixtures/<provider>/` through a local server into the real `reqwest` client. Record new fixtures with `DN_RECORD_FIXTURES=1` and the live test (`cargo test -p dn-providers --test live -- --ignored`): the key and every id and signature are replaced by `REDACTED`; read the file before you commit it. Live tests never run in CI.

## A tool

There are three kinds of tool; pick the smallest that does the job.

**1. A tool server (MCP), no code.** The person adds a program or a remote HTTPS address under **Settings → Tools**. To put a service in the signed **Connect** list, add an entry to `apps/desktop/connect/catalogue.json` (the owner signs it by hand: [apps/desktop/connect/README.md](../../apps/desktop/connect/README.md), [ADR-0018](../adr/0018-connect-catalogue.md)).

**2. An add-on's tool, in process.** An add-on is a Rust crate that depends on `dn-plugin-api` and nothing else from the app ([ADR-0013](../adr/0013-plugin-api.md)). The host registers its tools with `Executor::add_plugin` (`crates/dn-tools/src/executor.rs`; `PluginTool` and `InProcessTool` are in `crates/dn-tools/src/in_process.rs`), under the ids `plugin.<plugin_id>.<name>`. A `PluginTool` carries its name, a JSON Schema for the arguments, the **risk tier it declares**, the **floor** below which no setting can put it, whether it always needs a fresh approval, and an `InProcessTool` handler. The call then follows the same path as an MCP tool: preflight, the person's per-tool choices, the approval gate, the side-effect ledger and result narrowing. `crates/dn-outlook/src/tools.rs` is a worked example of a read-only set.

**3. A tool of the app itself** (artifacts, data files, search of earlier chats, `contrast_check`). These are handled in `RunTools::execute_inner` in `apps/desktop/src/artifacts.rs`, not in `dn-tools`:

1. Write the logic in a crate that doesn't know about the app (as `dn-data` does for the data tools) and the thin wiring in `apps/desktop/src` (as `data_tools.rs` does): a `ToolSpec` list and an `execute`.
2. Offer it in `RunTools` only when the chat may use it, and give it a **capability id** so a skill or role's `allowed-tools` can name it.
3. Choose its **risk tier** (`dn_core::capability::RiskTier`). Only `Read` runs without asking by default; anything that changes something asks, and the approval card shows the exact arguments.
4. Cap its result the way the others do (`capped`): the model reads the first part and can read on with `tool_result_more`. A result carries the origin of the content it read ([ADR-0022](../adr/0022-data-origin-and-retention.md)).
5. Make `is_own_tool` return true for it so the loop words a failure correctly.

For all three: the arguments of a call can contain text from the chat and go to the tool's server or code, so say so in `docs/user/tools-and-approvals.md` and in the privacy text if data leaves the computer. A tool that reads outside content, or a tool server's text, is untrusted input ([docs/security/mcp-tools.md](../security/mcp-tools.md)); `crates/dn-tools` has an injection test kit behind the `test-support` feature.

## An artifact type

Artifact kinds today are `html`, `react`, `svg`, `mermaid`, `markdown`, `code` and `doc` (`ArtifactType` in `crates/dn-core/src/artifact.rs`). A new kind changes a `dn-core` type, so write the ADR amendment first ([ADR-0024](../adr/0024-artifacts-target-architecture.md) is where typed documents were added). Then:

1. **`dn-core`:** the `ArtifactType` variant. The TypeScript binding (`crates/dn-core/bindings/ArtifactType.ts`) is generated; regenerate it with `cargo test -p dn-core --features ts ts_bindings` (CI runs the same test and fails on a stale file).
2. **`dn-artifacts`:** the model tool protocol in `src/protocol.rs` (`TYPE_NAMES`, the tool's JSON schema text and the name-to-type mapping) and the store in `src/store.rs` (the label, the file name in a multi-file artifact, any checks specific to the type). Add vectors under `tests/vectors/` if the update protocol changes; the sandbox's own tests read them too.
3. **The renderer:** `ui/artifact-sandbox/src` (`types.ts`, `runtimes.ts`, `view.ts`, and a runtime module). Each renderer is its own chunk so it loads only when needed. It runs in the frame with no network and no access to the app; read [docs/security/artifact-sandbox.md](../security/artifact-sandbox.md) and keep its rules.
4. **The pane:** `apps/desktop/ui/src/components/ArtifactPane.tsx` (`typeLabel`, `TypeIcon`) and `ui/src/artifactMarks.ts` (the machine-readable AI marker for the kind).
5. **The scanner and the CSP:** `crates/dn-skillscan/src/surface.rs` knows the kinds; the frame's policy is in the sandbox's build, so check a new kind doesn't need a looser one.
6. **Docs:** the table in `docs/user/artifacts.md`, the CHANGELOG, and the model-facing guidance (for example the `artifact-design` skill in `skills/library`) if the model needs to know when to use the kind.
7. **Tests:** Rust (`cargo test -p dn-artifacts`), the sandbox (`npm test` in `ui/artifact-sandbox`, which also runs in the `artifact-sandbox` workflow), and an end-to-end spec if the pane changes (`apps/desktop/e2e/specs/artifacts.e2e.mjs`).
