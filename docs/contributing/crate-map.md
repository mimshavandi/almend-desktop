# Crate map

Every crate in the workspace in one or two lines, and what it depends on. [ADR-0001](../adr/0001-repo-and-crate-layout.md) explains why the workspace is laid out this way; this page is the current list. The dependency column is the direct dependencies on other workspace crates, read from `cargo metadata` (normal dependencies only, not test-only ones).

Run this to see it for yourself:

```sh
cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | "\(.name): \([.dependencies[] | select(.kind == null and (.name | startswith("dn-"))) | .name] | join(", "))"'
```

## How they stack

```
apps/desktop (Tauri shell)        apps/cli (`dn`)        apps/ios (Swift, uses dn-mobile)
        \                              |                      /
         +---- runtime and features ---+--------------------+
   dn-runtime  dn-agent  dn-tools  dn-artifacts  dn-memory  dn-knowledge  dn-data  dn-jobs  dn-flows  dn-node  dn-oml ...
         \                 |                       |
          +---- foundations: dn-core  dn-store  dn-secrets  dn-models  dn-providers  dn-inference  dn-sync ----+
```

`dn-core` is at the bottom: it holds the shared types, and every other crate that touches a contract depends on it. Changing a `dn-core` type is a contract change and needs an ADR reference in the PR (`CLAUDE.md`).

## Foundations

| Crate | What it is | Depends on |
|---|---|---|
| `dn-core` | Shared domain types: ids, model references, the chat types and `ChatModel` trait, artifacts, capabilities and risk tiers, origins, runs. Generates the TypeScript types the UI imports (`bindings/`, feature `ts`). | none |
| `dn-store` | The local SQLite store: app-data paths, the migration runner, conversations and messages. Composes every crate's `migrations()`. | `dn-core` |
| `dn-secrets` | Provider keys and tokens in the system keychain. A `Secret` redacts itself and wipes its memory on drop. | `dn-core` |
| `dn-models` | Model files: GGUF metadata, the "will it fit" estimate, the curated catalogue, verified downloads. | `dn-core`, `dn-secrets` |
| `dn-providers` | Chat providers with the person's own key (OpenAI, Anthropic, Gemini, any OpenAI-compatible server) and the model resolver. | `dn-core`, `dn-secrets` |
| `dn-inference` | The `InferenceBackend` trait and the local backends: llama.cpp in process, and OpenAI-compatible servers. | `dn-core`, `dn-providers` |
| `dn-licence` | The signed, offline licence file and its check. | none |
| `dn-plugin-api` | The stable interface add-ons build against. | `dn-core` |

## The agent runtime

| Crate | What it is | Depends on |
|---|---|---|
| `dn-agent` | The model-driven tool-use loop (`run_loop`), skill and agent manifests, the prompt registry, the `ToolExecutor` trait. Talks to models only through `ChatModel` and to tools only through `ToolExecutor`. | `dn-core` |
| `dn-runtime` | The context assembler every model call goes through (fixed slot order, token budgets, drop log) and compaction. | `dn-agent`, `dn-core` |
| `dn-tools` | The MCP client (stdio and Streamable HTTP), the capability layer with risk tiers, the approval gate, the side-effect ledger, OAuth for remote servers, in-process tools, tool-result caps. | `dn-agent`, `dn-core`, `dn-jobs`, `dn-models`, `dn-sandbox`, `dn-secrets`, `dn-store` |
| `dn-netguard` | The one list of network addresses the app refuses to reach on a model's or page's say-so (`check_public`). | none |
| `dn-sandbox` | Runs a skill's script, or a local tool server, in a fresh OS sandbox. | `dn-netguard` |
| `dn-skillscan` | Static scanner for skills and tool definitions. Reads local files only. | none |

## Features that store or compute

| Crate | What it is | Depends on |
|---|---|---|
| `dn-artifacts` | Artifacts: an append-only store with versions, exact-match patching and rollback, and the model tool protocol. | `dn-core`, `dn-store` |
| `dn-knowledge` | The local index over project files: BM25 (SQLite FTS5) plus embeddings, with cited retrieval. | `dn-core` |
| `dn-memory` | The memory store: items with scope, trust and sources, the pending queue, purge by source. | `dn-agent`, `dn-core`, `dn-knowledge`, `dn-store` |
| `dn-data` | Tabular files (CSV, XLSX, XLS, ODS) to a computed fact sheet the model quotes. | `dn-core` |
| `dn-blocks` | Inline blocks (chart, KPI, table and others) as A2UI data, checked against a schema generated from the catalogue. No other crate depends on it yet. | none |
| `dn-web` | Web search providers and the local page fetcher with a private-network guard (address rules shared with `dn-sandbox` through `dn-netguard`), and the page outline. `dn-tools` builds the `web.fetch` tool on it. | none |
| `dn-outlook` | Read-only Outlook mail and calendar through Microsoft Graph, as in-process tools. No other crate depends on it yet. | `dn-agent`, `dn-core`, `dn-tools` |
| `dn-jobs` | Background jobs: scheduler, missed runs, held approvals, run history. Used by the app and the Node. | `dn-core`, `dn-plugin-api`, `dn-store` |
| `dn-flows` | Automations (ADR-0043): the flow model, the host's checks on a proposed flow, and the `flow_*` tables for flows, versions, runs and run steps. The runner comes next. No other crate depends on it yet. | `dn-core`, `dn-plugin-api`, `dn-store` |
| `dn-addons` | The add-on host's parts shared by the app and the Node: ownership and consent tables, loading guards. | `dn-core`, `dn-jobs`, `dn-plugin-api`, `dn-secrets`, `dn-store`, `dn-sync` |

## Devices, the Node and sharing

| Crate | What it is | Depends on |
|---|---|---|
| `dn-sync` | Device identity, pairing and the paired channel between a person's devices and their Node. | `dn-licence`, `dn-plugin-api`, `dn-secrets`, `dn-store` |
| `dn-relay` | The Relay's rules: signed requests, mailboxes with limits, rate limits. The server and client are behind features. | `dn-store`, `dn-sync` |
| `dn-node` | The Almend Node engine: the device group, sync and background jobs, run by `dn node` and by the desktop app. | `dn-addons`, `dn-agent`, `dn-connect`, `dn-core`, `dn-jobs`, `dn-licence`, `dn-plugin-api`, `dn-relay`, `dn-runtime`, `dn-secrets`, `dn-store`, `dn-sync`, `dn-tools` |
| `dn-connect` | Connect on the Node: the signed messages a paired desktop sends and how the Node checks them. | `dn-sync`, `dn-tools` |
| `dn-oml` | Almend as an Open Model Link host: grants, manifests, model matching. | `dn-core`, `dn-models` |
| `dn-mobile` | The iPhone app's Rust core, exported to Swift with UniFFI. | `dn-secrets`, `dn-store`, `dn-sync` |

## Speech and the setup helper

| Crate | What it is | Depends on |
|---|---|---|
| `dn-whisper` | The framing between the app and the speech helper. No speech engine in it. | none |
| `almend-whisper` (package `almend-whisper-helper`) | The bundled speech-to-text helper (whisper.cpp), in its own process. | `dn-whisper` |
| `dn-setup-helper` | The setup helper's plain-code parts, including the post-check that withholds invented facts. | none |
| `dn-setup-cards` | The helper's answer cards (Markdown under `docs/user/setup/`, compiled in) and the plain-code pick. | `dn-models`, `dn-setup-helper` |
| `dn-setup-eval` | The helper's golden set under `evals/setup-helper/` and its gates. | `dn-models`, `dn-setup-cards`, `dn-setup-helper` |

## Binaries and checks

| Crate | What it is | Depends on |
|---|---|---|
| `apps/desktop` (package `almend-desktop`) | The Tauri 2 app. The Rust side owns all state and logic; the UI in `ui/` renders and calls typed commands. | `dn-addons`, `dn-agent`, `dn-artifacts`, `dn-connect`, `dn-core`, `dn-data`, `dn-inference`, `dn-jobs`, `dn-knowledge`, `dn-memory`, `dn-models`, `dn-node`, `dn-oml`, `dn-plugin-api`, `dn-providers`, `dn-relay`, `dn-runtime`, `dn-sandbox`, `dn-secrets`, `dn-skillscan`, `dn-store`, `dn-sync`, `dn-tools`, `dn-whisper` |
| `apps/cli` (package `dn`) | The `dn` command-line tool: run, size, benchmark and download models, run evals, run a Node. A library too, so an add-on build is its own small binary. | `dn-agent`, `dn-artifacts`, `dn-core`, `dn-data`, `dn-inference`, `dn-knowledge`, `dn-memory`, `dn-models`, `dn-node`, `dn-plugin-api`, `dn-providers`, `dn-runtime`, `dn-secrets`, `dn-setup-eval`, `dn-store`, `dn-tools` |
| `xtask-unsafe` | The CI check for which crates and functions may contain `unsafe`. | none |

Outside the workspace's `crates/` are `ui/artifact-sandbox` (the artifact renderer, TypeScript), `ui/design-tokens`, `apps/ios` (Swift), `skills/`, `roles/` and `evals/`.
