# Almend Desktop

A source-available desktop app for chatting with AI models you choose: one running on your own computer, or a provider you reach with your own API key. No account needed.

Website: [almend.ai](https://almend.ai/)

## Why Almend Desktop

- **Local first.** Chats and settings stay in a database on your computer. Models from the catalogue run on your machine, and nothing leaves it.
- **Your keys stay yours.** Provider API keys are stored in your operating system's keychain, not in a file.
- **Nothing is sent to us.** There is no Almend account, server, analytics or crash reporting.
- **Source available.** PolyForm Shield 1.0.0 licence: read the code, build it yourself, change it and use it, for anything except a product that competes with Almend. Versions up to v0.1.0-preview.8cd482c stay under Apache-2.0.

## What it does

Each feature is marked by how far it has come:

- **Available now:** in the latest release, 0.2.1.
- **Next release (0.2.2):** merged into `main` or in review, not released yet. What is merged is listed under "Unreleased" in the [changelog](CHANGELOG.md).
- **Planned:** designed or wanted, not built.

### Available now (0.2.1)

**Chat**

- Streamed answers with Markdown and highlighted code blocks. Links in answers open in your browser after a system dialog shows the full address.
- Stop an answer mid-way (Ctrl+. or ⌘.) and retry it.
- Keep conversations between launches, pin chats, and delete them with Undo. An incognito chat is not remembered, searched or synced.
- Search (⌘K, Ctrl+K) finds chats, projects, message text and your projects' files, on your computer.
- Attach PDF and Word documents, spreadsheets and data files with the paperclip. Answers cite the passages they used.
- Dictation: turn your speech into text on this computer, after you download a speech model.
- Export a chat as a folder with its messages and artifacts.

**Models**

- Run models on your computer: download from a built-in catalogue of open models. Each row shows whether the model fits your machine ("Won't fit" when it doesn't), its licence, and download progress. Downloads can be paused, resume after an interruption, and are checked against their SHA-256.
- Add GGUF models from Hugging Face: search, see each version's size, whether it fits and its licence before downloading, and add a Hugging Face token for gated models. GGUF models already in your Hugging Face cache are used where they are, never changed or deleted. An `almend://models/add` link opens the same check in the app; nothing downloads until you choose to.
- Use your own key for Anthropic, OpenAI or Google Gemini.
- Use models from a server you run, such as Ollama, LM Studio, llama.cpp's `llama-server` or vLLM, or any OpenAI-compatible server, in **Settings → Models → Model servers**.
- Choose the model for each chat, for new chats and for background jobs, and set how much a model thinks where it has levels.

**Artifacts**

- Web pages, small apps, diagrams, slide decks and documents the model makes open in a side pane, where they run sealed off from your files, the app and the network. Go back to earlier versions, ask the model to fix errors, and allow network access per artifact if you need it. An **Artifacts** page lists every artifact of every chat.

**Projects, skills and memory**

- Group chats in projects, with instructions that apply to every chat in the project and files you add to it. Answers in a project use passages from its files, and each answer lists its sources.
- Choose a skill for a chat, such as Summarize or Write email, or write your own. A skill adds instructions and can only narrow which tools the model may use; it never skips an approval.
- Memory: Almend keeps what you ask it to remember. Suggestions wait for your OK, and every memory shows where it came from. Turn it off in **Settings → Memory**.

**Tools**

- Add tool servers (MCP) in **Settings → Tools**: a program on this computer, which starts only after you allow its exact command, or a remote HTTPS server, with sign-in in your browser. Tools that change something show their exact arguments and wait for you to allow or deny them. See each server's tools and their risk, choose per tool whether it asks, and review new or changed tools before they run without asking.
- The `dn` command-line tool: run a model, check whether it fits, browse and download models from Hugging Face, and open `almend://` add-model links.

**Privacy and data**

- Your database is encrypted on this computer, with a key in your system keychain and a recovery key you can save.
- See where your data goes in **Settings → About**, and remove everything with **Settings → General → Delete all local data**, after a confirmation that lists what will go.
- Report a problem, or a single answer, through a prefilled form on GitHub. Nothing from your chats is sent.
- Read the licence of every package shipped with the app, and open the privacy policy and the accessibility statement, from **Settings → About → Help and legal**.

**App**

- Light and dark appearance that follows your system, and keyboard shortcuts for the main actions.
- A first-run tour. The tour and the notes that say why an answer stopped are translated into German, French, Spanish, Italian, Arabic, Persian and Japanese; the rest of the app is in English. There is no Language setting yet.

**Paid features, in [`commercial/`](commercial/README.md)**

These need a licence key. The code is readable and is under the Elastic License 2.0 (see [Licence](#licence)).

- **Almend Node (early preview):** Almend running as a service on a machine you own. Pair your computers with it and your projects, chats and messages sync through it, with no Almend server in between. [User guide](docs/user/node.md).
- **Settings → Devices:** pair a device, and see this computer's sync state and your Node.
- **Settings → Plan:** shows your plan, and lets you start a trial, enter a licence or manage a subscription.
- **Almend for iPhone (early, build from source):** pair your phone with your Node and see what's waiting for your OK. It is read-only for now.

### Next release (0.2.2)

Merged into `main`:

- Models from your Hugging Face cache can be stopped from use in Almend, or deleted with the file, after a choice that says what happens.
- The search model has its own row, and removing it says what stops working.
- Nomic Embed Text v1.5 and v2 (8-bit) are no longer offered for download. A copy you already downloaded stays listed and can be removed.
- In Settings → Models, each of a provider's models has its own switch. A model you turn off isn't offered in the chat's model menu.

In review:

- Use your own key for Moonshot (Kimi) ([#1666](https://github.com/mimshavandi/almend-desktop/pull/1666)).
- The chat follows the last line while the assistant writes, and a **Jump to latest** button shows while you are scrolled up ([#2052](https://github.com/mimshavandi/almend-desktop/pull/2052), [#2054](https://github.com/mimshavandi/almend-desktop/pull/2054)).
- Drag files onto the chat to attach them. This is the first of three steps; pictures are not part of it yet ([#2055](https://github.com/mimshavandi/almend-desktop/pull/2055)).
- Artifacts: a model's fix that would turn a page into bare JavaScript is refused, and the artifact's card says "Not tested". The model testing its own artifact before handing it over is not built yet ([#2056](https://github.com/mimshavandi/almend-desktop/pull/2056), [#2048](https://github.com/mimshavandi/almend-desktop/issues/2048)).
- **Settings → Plan** checks itself when it opens and after you come back from the subscription page, and has a **Check now** button ([#2047](https://github.com/mimshavandi/almend-desktop/pull/2047)).

### Planned

- A Language setting, with the app translated one language at a time and only complete languages offered ([ADR-0036](docs/adr/0036-app-language.md), [ADR-0048](docs/adr/0048-localization-without-native-speakers.md)).
- Automations: tasks that start on their own and ask first. Not built; see [the design](docs/user/automations.md).
- A signed Windows installer. The 0.2.1 installer is unsigned.

Versions in app stores (Mac App Store, Microsoft Store, Flathub) are not planned for the first releases.

## Screenshots

![A chat in Almend with an answer about Rust's Option type that includes a highlighted code block. The sidebar lists earlier chats.](docs/images/chat.png)

![A weekend packing list, an HTML artifact the model made, open in the side pane next to the chat. Some boxes are ticked. The pane marks it as AI-generated and names the model.](docs/images/artifact.png)

![A tool approval prompt. The model wants to write a file, and the prompt shows the tool, a warning that it can delete or overwrite, and the exact arguments it will receive, with the choices Allow once and Deny.](docs/images/tool-approval.png)

Screenshots: gpt-oss 20B running on this computer.

## Install

Almend Desktop 0.2.1 is available for macOS, Windows and Linux. Download it from [almend.ai/download](https://almend.ai/download/) or from the [GitHub release](https://github.com/mimshavandi/almend-desktop/releases/tag/v0.2.1).

| System | File |
|---|---|
| macOS 11 or later, Apple silicon | `…-macos-arm64.dmg` |
| macOS 11 or later, Intel | `…-macos-x64.dmg` |
| Windows 10 or 11 (x64) | `…-windows-x64-unsigned-setup.exe` |
| Linux (x86_64), any distribution | `…-linux-x86_64.AppImage` |
| Debian, Ubuntu (amd64) | `…-linux-amd64.deb` |
| Fedora, openSUSE (x86_64) | `…-linux-x86_64.rpm` |

**The Windows installer isn't signed**, so Windows shows "Windows protected your PC" the first time you run it. **Check for updates** in that build, and in the `.deb` and `.rpm`, says it couldn't get the update information; download newer versions from the releases page. The AppImage updates itself. The Linux packages aren't code-signed. The release notes have the details for each system.

- **macOS:** open the `.dmg` and drag the app to Applications. If macOS says it can't check the app, open **System Settings → Privacy & Security** and choose **Open Anyway**.
- **Windows:** run the `-unsigned-setup.exe`; it installs for you only, without an administrator. If SmartScreen says "Windows protected your PC", select **More info → Run anyway**.
- **Linux:**
  - AppImage: `chmod +x Almend-Desktop-*.AppImage`, then run it. If it says FUSE is missing, install `libfuse2` (`libfuse2t64` on Ubuntu 24.04).
  - `.deb`: `sudo apt install ./Almend-Desktop-0.2.1-linux-amd64.deb`.
  - `.rpm`: `sudo dnf install ./Almend-Desktop-0.2.1-linux-x86_64.rpm`. On openSUSE, use `sudo zypper install --allow-unsigned-rpm ./Almend-Desktop-0.2.1-linux-x86_64.rpm`.

The release lists every file's SHA-256 in `SHA256SUMS.txt`. To update by hand, install the newer version over the old one; your chats and settings are kept.

### Build from source

To build Almend Desktop yourself instead:

#### Prerequisites

- **Rust** 1.89 or newer (stable toolchain with `rustfmt` and `clippy`; `rust-toolchain.toml` selects it if you use rustup).
- **Node.js** 22 and npm.
- **CMake and a C/C++ compiler**: llama.cpp, which runs local models, is compiled from source.
- **Platform webview libraries:**
  - macOS: Xcode Command Line Tools (`xcode-select --install`).
  - Linux (Debian/Ubuntu): `sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev`
  - Windows: the WebView2 runtime (included with Windows 10 and 11) and the Visual Studio C++ build tools.

#### Build and run

```sh
git clone https://github.com/mimshavandi/almend-desktop.git
cd almend-desktop/apps/desktop
npm ci

npm run dev:app      # app window with a built-in test model, no key or download needed
npm run tauri dev    # app window with no model: connect one in Settings
npm run tauri build  # optimised build; the output is in target/release/bundle
```

The test model in `dev:app` gives canned answers. It exists only in debug builds and is never part of an optimised build.

To try the app without touching your normal data, use a throwaway data folder: `ALMEND_DATA_DIR=/tmp/almend-profile npm run dev:app`.

## Getting started

The [user guide](docs/user/README.md) covers everything below in more detail.

Open **Settings → Models** (select **Settings** at the bottom of the sidebar, then **Models**) and pick one of these:

- **On this device:** choose a model from the catalogue and select **Download model**. Check the fit status first: it tells you whether the model fits this computer's memory. When the download finishes, the app picks a ready model for chat unless you choose one for the Chat slot.
- **Your own key:** add an Anthropic, OpenAI or Google Gemini API key. The key goes into your system keychain; macOS may ask you to allow keychain access.

### The `dn` command-line tool

Build it from the repository root with `cargo install --path apps/cli`, or run it with `cargo run -p dn -- <command>`.

```sh
dn models list                                   # catalogue models and which are downloaded
dn models search qwen                            # search Hugging Face for GGUF models
dn models pull qwen3-4b-q4_k_m                   # download a catalogue model (resumable, verified)
dn fit qwen3-4b-q4_k_m                           # will it fit this machine, and with which settings
dn run -m qwen3-4b-q4_k_m "Explain DNS briefly"  # chat from the terminal
dn run --endpoint http://localhost:11434/v1 -m llama3.2 "Hi"   # an OpenAI-compatible server
```

Models downloaded with `dn`, from the catalogue or from Hugging Face, show up in the app too. See [the dn guide](docs/user/dn-cli.md), or run `dn --help` for every option.

## Privacy and safety

When you chat with a model on this device, nothing leaves your computer. When you use a provider key, your messages in that chat go to that provider under your own account with them. Browsing and downloading models contacts Hugging Face. A tool server you add receives what its tools are asked to do, which can include text from your chat. Tools that change something ask first: the call shows its exact arguments and waits for you to allow or deny it. Tools a server marks as read-only run without asking. More detail: [Tools and approvals](docs/user/tools-and-approvals.md), [the MCP threat model](docs/security/mcp-tools.md) and the [store readiness audit](docs/store/readiness-audit.md) (data-collection section).

## Project status

Early, version 0.2.1. Expect rough edges and changes between versions. What changed is in the [changelog](CHANGELOG.md). CI builds and tests it on macOS, Linux and Windows; the end-to-end app tests run on Linux.

## Contributing

Contributions are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), then the [architecture decisions](docs/adr/README.md) and the [design system](docs/design/design-system.md). The [docs index](docs/README.md) lists everything else.

## Security

Please report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md). Don't open public issues for security problems.

## Licence

Two licences, split by folder. Everything outside `commercial/` is under [PolyForm Shield 1.0.0](LICENSE). The paid features in `commercial/` are under the [Elastic License 2.0](commercial/LICENSE): you may read, use and change them, but not offer a substantial set of their features to others as a hosted service, or get around the licence key that switches them on. Packagers can build without the paid code. [docs/licensing.md](docs/licensing.md) explains what each licence allows, with examples, and [TRADEMARKS.md](TRADEMARKS.md) covers the name and logo. Versions up to and including v0.1.0-preview.8cd482c were published under Apache-2.0 and stay under it.
