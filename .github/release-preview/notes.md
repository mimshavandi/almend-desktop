**Preview build.**
<!-- mac:signed -->
The macOS installers are signed and notarized.
<!-- /mac:signed -->
<!-- mac:unsigned -->
The macOS installers are not signed.
<!-- /mac:unsigned -->
<!-- win:signed -->
The Windows installer is signed.
<!-- /win:signed -->
<!-- win:unsigned -->
The Windows installer is not signed.
<!-- /win:unsigned -->
The Linux packages are not signed.
Almend Desktop {{VERSION}}, from commit {{COMMIT}}. Settings › About shows "Preview build (unsigned), commit {{SHORT}}".

These installers are for trying the app early. Please know that:
<!-- mac:unsigned -->
- **The macOS installers are not signed or notarized.** macOS will warn you before the first launch; see "Opening the app" below.
<!-- /mac:unsigned -->
<!-- mac:signed -->
- **The macOS installers are signed with a Developer ID and notarized by Apple**, so macOS opens them without a warning.
<!-- /mac:signed -->
<!-- win:unsigned -->
- **The Windows installer is not signed.** Windows will warn you before the first launch; see "Opening the app" below.
<!-- /win:unsigned -->
<!-- win:signed -->
- **The Windows installer, the app and the programs next to it are signed** with the publisher's code-signing certificate. Windows shows the publisher's name, and may still ask you to confirm the first launch until enough people have installed this app; see "Opening the app" below.
<!-- /win:signed -->
- **The Linux packages are not signed.** Your system may warn you when you install them.
- **They don't update themselves.** A preview build never checks for updates. To get a newer preview, download it and install it over this one.
- **Reinstall once signed builds arrive.** Signed releases will be able to update themselves; a preview can't move to them on its own. When they are out, install the signed build over the preview.
- **Your chats and settings are kept** when you install a newer preview or a signed build over this one, on every OS (tested on each installer before this release). They live outside the app:
  - macOS: `~/Library/Application Support/ai.almend.app`
  - Windows: `%LOCALAPPDATA%\ai.almend.app`
  - Linux: `~/.local/share/ai.almend.app`

  Uninstalling also keeps them (on Windows, unless you tick "Delete the application data" in the uninstaller). To remove everything, use Settings › General › **Delete all local data** first. Provider keys are in your system keychain, not in that folder.
- **Almend Desktop is a new app id.** Chats, settings and downloaded models from the earlier Demios Desktop preview aren't carried over. Remove the old app (and its data folder) when you no longer need it. The old app keeps its data here:
  - macOS: `~/Library/Application Support/io.demios.app` (chats and settings) and `~/Library/Application Support/demios/models` (models); remove the old app by dragging "Demios Desktop" from Applications to the Trash.
  - Windows: `%LOCALAPPDATA%\io.demios.app` and `%LOCALAPPDATA%\demios\models`; remove the old app in Settings › Apps › Demios Desktop › Uninstall (ticking "Delete the application data" there deletes the old chats and settings).
  - Linux: `~/.local/share/io.demios.app` and `~/.local/share/demios/models`; the `.deb` and `.rpm` replace the old `demios-desktop` package.
  - API keys saved by the old app stay in your system keychain under "io.demios.app"; add them again in Almend Desktop, then remove the old entries.
- Answers come from the AI model you choose and can be wrong. Check important facts.

## Downloads
| OS | File |
|---|---|
| macOS, Apple silicon | `Almend-Desktop-{{VERSION}}-preview-macos-arm64.dmg` |
| macOS, Intel | `Almend-Desktop-{{VERSION}}-preview-macos-x64.dmg` |
| Windows 10/11 (x64) | `Almend-Desktop-{{VERSION}}-preview-windows-x64-setup.exe` |
| Linux (x86_64), any distro | `Almend-Desktop-{{VERSION}}-preview-linux-x86_64.AppImage` |
| Debian, Ubuntu (amd64) | `Almend-Desktop-{{VERSION}}-preview-linux-amd64.deb` |
| Fedora, openSUSE (x86_64) | `Almend-Desktop-{{VERSION}}-preview-linux-x86_64.rpm` |

Check a download against `SHA256SUMS.txt`:
- macOS: `shasum -a 256 -c SHA256SUMS.txt --ignore-missing`
- Linux: `sha256sum -c SHA256SUMS.txt --ignore-missing`
- Windows (PowerShell): `Get-FileHash <file>`, then compare the hash with the file's line.

## Opening the app
**macOS** (11 Big Sur or later)
1. Open the `.dmg` and drag **Almend Desktop** to Applications.
<!-- mac:unsigned -->
2. Open it once. macOS says it can't check the app for malicious software. Click **Done** (or Cancel).
3. Open **System Settings › Privacy & Security**, scroll down to "Almend Desktop was blocked", click **Open Anyway** and confirm. On macOS 14 and earlier you can also right-click (Control-click) the app › **Open** › **Open**.

Or, in Terminal: `xattr -dr com.apple.quarantine "/Applications/Almend Desktop.app"`
<!-- /mac:unsigned -->
<!-- mac:signed -->
2. Open it. macOS checks the app with Apple and opens it; it may ask you once to confirm opening an app downloaded from the internet.
<!-- /mac:signed -->

**Windows**
1. Run the `-setup.exe`. It installs for you only and doesn't need an administrator.
<!-- win:unsigned -->
2. If SmartScreen says "Windows protected your PC", click **More info › Run anyway**.
<!-- /win:unsigned -->
<!-- win:signed -->
2. The installer shows the publisher's name. If SmartScreen still says "Windows protected your PC" (it can for an app few people have installed), click **More info › Run anyway**.
<!-- /win:signed -->

The app needs Microsoft Edge WebView2, which Windows 10 and 11 already have. The installer gets it if it's missing.

**Linux**
- **AppImage:** make it executable (`chmod +x Almend-Desktop-*.AppImage`) and run it. If it says FUSE is missing, install `libfuse2` (Ubuntu 24.04: `libfuse2t64`).
- **.deb** (Debian, Ubuntu): `sudo apt install ./Almend-Desktop-{{VERSION}}-preview-linux-amd64.deb`, then start **Almend Desktop** from your apps.
- **.rpm** (Fedora): `sudo dnf install ./Almend-Desktop-{{VERSION}}-preview-linux-x86_64.rpm`. On openSUSE: `sudo zypper install --allow-unsigned-rpm ./Almend-Desktop-{{VERSION}}-preview-linux-x86_64.rpm`. The package is not signed, so zypper needs that flag.
