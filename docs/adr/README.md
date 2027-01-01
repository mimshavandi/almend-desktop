# Architecture decision records

Format: Context → Decision → Options (table) → Trade-offs → Consequences → Action items (task IDs). Status moves `Proposed → Accepted → Superseded by ADR-xxxx`; accepted ADRs are never edited in substance, only superseded.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-repo-and-crate-layout.md) | Repo and crate layout | Proposed |
| [0002](0002-desktop-shell.md) | Desktop shell: Tauri 2 | Proposed |
| [0003](0003-inference-layer.md) | Inference layer: backend trait, llama.cpp default | Proposed |
| [0004](0004-artifacts-runtime.md) | Claude-style artifacts runtime | Accepted (amended by [0024](0024-artifacts-target-architecture.md)) |
| [0005](0005-agent-skill-manifests.md) | Agents and skills: manifests + tool-use loop | Proposed |
| [0006](0006-tools-mcp-capabilities.md) | Tools: MCP + capability/approval layer | Proposed |
| [0007](0007-local-storage-and-secrets.md) | Local storage, knowledge index and secrets | Proposed; Amendment A Accepted (message tree) |
| 0008 | Not public (proprietary add-ons) | – |
| [0009](0009-security-baseline.md) | Security and supply-chain baseline | Proposed |
| [0010](0010-design-system.md) | One design system: tokens + headless primitives | Accepted |
| [0011](0011-model-sources.md) | Model sources: Hugging Face Hub first, no in-house registry | Accepted |
| [0012](0012-windows-artifact-webview.md) | Artifacts on Windows render in a separate, capability-less webview | Accepted |
| [0013](0013-plugin-api.md) | Plugin API: in-process add-ons behind host services, same approvals, offline licences | Accepted (amended §9, §10) |
| [0014](0014-almend-node.md) | Almend Node: the engine run headless on the user's own machine or server, with paired clients | Accepted (amended §4a, §9a; ADR-0025 amends §1, §2, §4a, §6a, §9, §9a) |
| [0015](0015-encrypted-sharing-and-forms.md) | Sharing artifacts through encrypted links, and forms that collect encrypted responses | Accepted |
| [0016](0016-almend-relay.md) | Almend Relay: encrypted store-and-forward mailboxes, addressed by public key | Accepted |
| [0017](0017-licence-polyform-shield.md) | Licence: PolyForm Shield 1.0.0 for the app, `dn`, the Node and the shared crates | Accepted |
| [0018](0018-connect-catalogue.md) | Connect: a curated catalogue of tool servers, with no connector code to maintain | Accepted |
| [0019](0019-iphone-app.md) | The iPhone app: a companion for approvals and add-on views, paired with a Node | Accepted |
| [0020](0020-agent-runtime.md) | One agent runtime: harness, context and memory for every surface | Accepted |
| [0021](0021-skill-scripts.md) | Running skill scripts: an OS sandbox per run, managed runtimes, no silent fallback | Accepted (amended A, B) |
| [0022](0022-data-origin-and-retention.md) | Data origin and retention: data read from a connected service carries its origin, expires, and goes when access goes | Accepted |
| [0023](0023-skill-scanner.md) | A skill and tool-server scanner in Rust, ported from SkillSpector | Accepted |
| [0024](0024-artifacts-target-architecture.md) | Artifacts target architecture: React by default, a fixed offline library set, a permission bridge, and installed apps | Accepted (Amendment A, typed documents with PDF and Office exports, accepted 2026-12-11) |
| [0025](0025-node-is-a-role.md) | The Node is a role: every desktop can be the Node, and the role can move | Accepted |
| [0026](0026-voice.md) | Voice: local speech by default, push-to-talk first, the Node as the voice engine for the phone and the gadget | Accepted |
| [0027](0027-storage-housekeeping-and-retention-limits.md) | Storage housekeeping and retention limits: what grows, what trims it, and what must never be trimmed | Accepted |
| [0028](0028-browser-control.md) | Browser control: Almend drives a browser of its own, with page text treated as data and irreversible steps always asked | Accepted |
| [0029](0029-setup-helper.md) | Setup helper: a small built-in model and a hardware check on first run | Accepted |
| [0030](0030-open-model-link-host.md) | Almend as an Open Model Link host: other apps use the person's own models, with consent per app | Accepted |
| [0031](0031-audio-artifacts.md) | Audio artifacts: audiobooks and podcasts as editable sources, rendered per segment on the Node | Proposed |
| [0032](0032-inference-queue.md) | The inference queue on the Node: one in-process scheduler for the person, paired apps and long jobs | Accepted |
| [0033](0033-roles.md) | Roles: who does the work, with its own skills, tools and model, inline or isolated | Accepted |
| [0034](0034-inline-blocks-a2ui.md) | Inline blocks in chat as data: A2UI v1.0 with our own catalog | Accepted |
| [0035](0035-shared-spaces.md) | Shared spaces: team sharing over the Relay, end-to-end encrypted, with a full copy on every member's device | Accepted |
| [0036](0036-app-language.md) | App language: a Language setting, the whole app translated in phases, right to left throughout | Accepted (decisions 2 and 5 amended by [0048](0048-localization-without-native-speakers.md): native review becomes community and paid review for the listed pages) |
| [0037](0037-more-connectors-brokers-and-registry.md) | More connectors: a larger signed catalogue | Accepted |
| [0038](0038-local-data-encryption.md) | Encrypting Almend's own local data: what it would protect against, and what we would build | Accepted |
| [0039](0039-curated-local-model-catalogue.md) | Local models come from a curated, tested catalogue; every other model comes by connection | Accepted |
| [0040](0040-artifact-design-spec.md) | A design spec before the build: DESIGN.md per artifact, a UI kit, a deterministic check and live design settings | Accepted |
| [0041](0041-licence-service.md) | The licence service: trials, purchases and renewals, with a short-lived issuing key | Accepted |
| [0042](0042-two-licences-one-repository.md) | Two licences in one repository: free code under PolyForm Shield, paid code under the Elastic License 2.0, unlocked by the licence key | Accepted |
| [0043](0043-automations.md) | Automations: flows the person describes in words and reviews as a diagram, run under the same approvals as chat | Accepted (Amendment A, reliability of runs, accepted 2027-01-01) |
| [0045](0045-shared-load.md) | Shared load: a person's own computers share model work | Accepted |
| [0046](0046-source-linked-memory.md) | Source-linked memory: every memory points at the words it came from, and recall cites the message | Accepted |
| [0047](0047-files-in-chat.md) | Files in the chat: a request for a file gives a file card with Download, made from typed data | Accepted |
| [0048](0048-localization-without-native-speakers.md) | Localization without in-house native speakers: Fluent, machine translation with guardrails, automatic QA, community corrections | Proposed |
| [0049](0049-compatible-interface.md) | Other programs use the person's models through OpenAI- and Ollama-compatible endpoints, as Open Model Link's compatibility profile | Accepted |
