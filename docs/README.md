# Documentation

Docs for people who use, build or contribute to Almend Desktop. Start with the [project README](../README.md) and [CONTRIBUTING.md](../CONTRIBUTING.md).

## Using the app

| Doc | What it covers |
|---|---|
| [user/](user/README.md) | User guide: getting started, adding a model, chats, tools and approvals, privacy, reporting a problem, shortcuts, troubleshooting, the `dn` tool |
| [../CHANGELOG.md](../CHANGELOG.md) | What changed in each version |

## Building and testing

| Doc | What it covers |
|---|---|
| [apps/desktop/README.md](../apps/desktop/README.md) | The desktop app: layout, dev commands, the test model, IPC rules |
| [apps/desktop/e2e/README.md](../apps/desktop/e2e/README.md) | Real-app end-to-end tests, the manual macOS release checklist and the unsigned macOS preview build |
| [dependencies.md](dependencies.md) | Every direct dependency, why it is used and its licence |
| [releasing.md](releasing.md) | How changelog entries are written and how a release turns them into release notes |
| [benchmarks/](benchmarks/README.md) | How local models perform on 8, 16 and 32 GB machines, how to run the benchmark suite, and how the mistral.rs decision will be made |
| [eval/](eval/README.md) | `dn eval`: parity on golden prompts, LongMemEval through Almend's own pipeline, and the speed suite (ADR-0020 R0) |
| [models/tuning-log.md](models/tuning-log.md) | Per-model tuning: problems, what was changed, the prediction written before each run and what was observed. Read before tuning a model; add to it before changing a per-model setting |

## Architecture

| Doc | What it covers |
|---|---|
| [contributing/](contributing/README.md) | Developer docs: architecture overview, crate map, adding a provider, a tool or an artifact type, the testing guide and the release process |
| [localization/](localization/README.md) | The style guide and glossary of each language, and the step that drafts a screen's text with a model on this computer |
| [adr/](adr/README.md) | Architecture decision records: crate layout, desktop shell, inference, artifacts, agents and skills, MCP tools, storage and secrets, security baseline, design system, model sources |

## Design

| Doc | What it covers |
|---|---|
| [design/design-system.md](design/design-system.md) | Tokens, components, states, writing and accessibility rules |
| [design/preview.html](design/preview.html) | A preview of the tokens and components |
| [design/dn-sync.md](design/dn-sync.md) | How devices and an Almend Node keep one data set: records, clock, deletes, conflicts, the group key, and Relay mailboxes (draft) |
| [design/data-origin.md](design/data-origin.md) | How content from a connected service carries its origin, expires after 30 days and is purged when access ends; the contract each storing crate implements |
| [design/ag-ui-event-stream.md](design/ag-ui-event-stream.md) | Research note: our chat and agent events next to AG-UI 1.0, where it could matter after v1, and the ideas worth borrowing |
| [design/connect-on-node.md](design/connect-on-node.md) | How a Node runs the person's Connect servers for its jobs: a desktop-signed server config, a sign-in relayed through the desktop, held calls answered from a paired device (accepted) |

## Security and privacy

| Doc | What it covers |
|---|---|
| [../SECURITY.md](../SECURITY.md) | How to report a vulnerability |
| [security/mcp-tools.md](security/mcp-tools.md) | Threat model for MCP tools and approvals |
| [security/artifact-sandbox.md](security/artifact-sandbox.md) | Threat model for the artifact sandbox |
| [security/aisvs-1.01-assessment.md](security/aisvs-1.01-assessment.md) | Self-assessment against OWASP AISVS v1.01, Level 1 and 2 |

## Distribution

| Doc | What it covers |
|---|---|
| [store/](store/README.md) | Store and signing readiness: the audit, its findings and the proposed fixes. Store submissions are deferred; the first releases are installers on GitHub Releases and almend.ai |
| [store/review-notes.md](store/review-notes.md) | Draft notes for store reviewers |
| [store/updates.md](store/updates.md) | Signed updates for direct downloads: how they work, the key setup and what a release publishes |
| [../packaging/msix/README.md](../packaging/msix/README.md) | Building the Microsoft Store (MSIX) package (submission deferred) |
