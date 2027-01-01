# Getting started

## Install

### Download the preview

A preview build of Almend Desktop 0.1.0 is available for macOS (Apple silicon and Intel), Windows 10 and 11, and Linux (AppImage, `.deb` and `.rpm`). Download it from [almend.ai/download](https://almend.ai/download/) or from the [GitHub release](https://github.com/mimshavandi/almend-desktop/releases/tag/v0.1.0-preview.8cd482c). The release notes say which file is for your system.

The preview isn't signed, so your system warns you the first time you open it. The current preview, 0.1.0-preview, was built under the app's earlier name: that is the name on its download files and in your system's warning. The next preview is called Almend Desktop.

- **macOS:** open the `.dmg` and drag **Almend Desktop** to Applications. Open the app once and close the warning. Then go to **System Settings → Privacy & Security**, find "Almend Desktop was blocked" and select **Open Anyway**.
- **Windows:** run the `-setup.exe`. It installs for you only and doesn't need an administrator. If SmartScreen says "Windows protected your PC", select **More info**, then **Run anyway**.
- **Linux:** make the AppImage executable (`chmod +x`) and run it, or install the `.deb` with `sudo apt install ./<file>.deb`, or the `.rpm` with `sudo dnf install ./<file>.rpm`. On openSUSE, add `--allow-unsigned-rpm` to `zypper install`. If your computer is set to Japanese, the app needs a Japanese font: the `.deb` and `.rpm` recommend Noto Sans CJK (about 55 MB to download), so a normal install fetches it. If you skip recommended packages or use the AppImage and see empty boxes, install `fonts-noto-cjk` (Debian, Ubuntu) or `google-noto-sans-cjk-ttc-fonts` (Fedora).

**Settings → About** shows "Preview build (unsigned)" and the commit it was built from. A preview doesn't update itself. To get a newer one, install it over the old one; your chats and settings are kept.

### Or build it from source

#### What you need

- **Rust** 1.89 or newer. If you use rustup, the repository picks the right toolchain for you.
- **Node.js** 22 and npm.
- **CMake and a C/C++ compiler.** llama.cpp, which runs models on your computer, is built from source.
- **System libraries for the app window:**
  - macOS: Xcode Command Line Tools (`xcode-select --install`).
  - Linux (Debian or Ubuntu): `sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev`
  - Windows: the WebView2 runtime (included in Windows 10 and 11) and the Visual Studio C++ build tools.

#### Build and open the app

```sh
git clone https://github.com/mimshavandi/almend-desktop.git
cd almend-desktop/apps/desktop
npm ci
npm run tauri dev
```

The first build takes a while because it compiles llama.cpp. For a faster, optimised app, run `npm run tauri build`; the result is in `target/release/bundle` at the root of the repository.

## Take the tour

The first time Almend opens, a card says what Almend is and offers a short tour of the real app. Select **Take the tour**, or **Not now**: both count as having read that answers come from the AI model you choose and can be wrong.

The tour points at a real control and waits for you to use it. Almend never picks a model, sends a message or starts a download for you, and nothing is sent anywhere. **Getting started** in the sidebar lists the steps:

- **Essentials:** get a model, choose it for chat, send your first message, open the artifact it makes.
- **Explore:** chats and projects, tools and approvals, memory, skills, dictation, and your Node (it needs a licence; Almend works fully without it). A tool's approval shows up in the list the first time one asks.

A step that needs a model waits until you have one. A download keeps running in the background, and the list shows its progress. Press Esc or select the × on a step to stop the tour; the checklist stays. Use the arrow in **Getting started** to collapse it and the × to hide it. Almend remembers how far you got, on this computer only.

To play it again, or to bring the checklist back, go to **Settings → About → Help and legal → Replay the tour**.

The tour speaks your computer's language when Almend has it: English, Deutsch, Français, Español, Italiano, العربية and فارسی. Arabic and Persian read right to left. In any other language it is in English. The rest of the app is in English for now, so the tour names each control as the app labels it, such as **Download model** or **Use for Chat**. See [Language](language.md).

## Send your first message

You can do these steps yourself or follow the tour.

1. When the app opens, you'll see a card that includes a short notice: answers come from the AI model you choose, and they can be wrong. Select **Take the tour** or **Not now**.
2. Until a model is set up, the message box says "Connect a model to start chatting". Select **Connect a model**. This opens **Settings → Models → On this device**. You can also get there any time with **Settings** at the bottom of the sidebar.
3. Add a model in one of two ways (details in [Adding a model](models.md)):
   - **On this device:** pick a model that shows **Ready** and select **Download model**.
   - **Your own key:** paste an Anthropic, OpenAI, Google Gemini or Moonshot (Kimi) API key on the **Providers** tab and select **Save key**.
4. Go back to the chat, type a message and press Enter. Or select one of the example prompts: it goes into the message box, and nothing is sent until you press Enter.

The model in use is shown at the top right of the window and under each answer.

## Finding your way around

- **Settings** at the bottom of the sidebar, or ⌘, (Ctrl+, on Windows and Linux), opens Settings on the page you had open last. Its sections are listed on the left:
  - **General**: your activity and **Delete local data**.
  - **Models**: which model does each task, then **On this device** (download models; the folder they're stored in) and **Providers** (your API keys).
  - **Tools**: tool servers (MCP).
  - **Skills**: built-in skills and your own.
  - **About**: the app version, **Privacy** (where your data goes, with the folder your chats are stored in) and **Help and legal** (reporting a problem, replaying the tour, the privacy policy, the accessibility statement and **Open-source licences**: every package shipped with the app, searchable, with its full licence text). In a copy downloaded from GitHub, **Check for updates** looks for a new version when you select it. You can also turn on **Check for updates when Almend starts**; it's off unless you do.

## Next

- [Chats](chats.md): stop, retry, copy and delete
- [Keyboard shortcuts](keyboard-shortcuts.md)
- [Privacy and your data](privacy.md)
