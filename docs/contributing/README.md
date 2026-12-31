# Contributing: the developer docs

Start with [CONTRIBUTING.md](../../CONTRIBUTING.md) for how to work (branches, commits, the checks to run before a PR) and [CLAUDE.md](../../CLAUDE.md) for the rules that apply to every change. These pages say how the code is built.

| Page | What it covers |
|---|---|
| [Architecture overview](architecture.md) | How the app, the CLI and the Node share one engine; one chat turn from the UI to the model and back; where state lives; the parts that need the most care |
| [Crate map](crate-map.md) | Each crate in a line or two, and what it depends on |
| [Adding a provider, a tool or an artifact type](extending.md) | The files each change touches, in order |
| [Testing guide](testing.md) | Which suites exist, how to run them, and what CI runs |
| [Moving a screen's text into a catalogue](translating-screens.md) | The steps and the CI ratchet that keep a translated screen from getting hard-coded words again |

Elsewhere:

- [Architecture decision records](../adr/README.md): why each part is the way it is. A change to a `dn-core` type or to what leaves the computer starts with one.
- [apps/desktop/README.md](../../apps/desktop/README.md): the desktop app's layout, dev commands and IPC rules. The root [README](../../README.md#build-from-source) has the prerequisites and the build commands.
- [Design system](../design/design-system.md): tokens, components, states, writing and accessibility rules for anything the person sees.
- [Dependencies](../dependencies.md): every direct dependency, why it is there and its licence. A new one needs a row and a maintainer's OK.
- [Security docs](../security/mcp-tools.md) for tools and for the [artifact sandbox](../security/artifact-sandbox.md).

## Release process

Releases are described in [docs/releasing.md](../releasing.md): how a changelog line is written while you work, how the changelog becomes the release notes, the owner's signing steps (the Connect catalogue and the blocked-models list), and the signed release build. This page doesn't repeat it. Two things for contributors:

- A pull request that changes something people using the app or `dn` can notice adds one line under **Unreleased** in [CHANGELOG.md](../../CHANGELOG.md), ending with the pull request link. Internal changes aren't listed.
- Never add a line to a released section; the `changelog` check fails the PR. Releases are cut by a maintainer.
