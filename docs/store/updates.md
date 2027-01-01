# Signed updates (direct downloads)

Direct downloads from GitHub Releases (macOS DMG, Windows MSI/NSIS, Linux AppImage) can update themselves with the Tauri updater. Microsoft Store (MSIX) and Flathub builds can't: their store updates them, so they are built without the updater. This page is for maintainers: how it works, the one-time key setup, and what a release has to publish.

## How it works

- **Only when asked, or at launch if turned on.** The app contacts GitHub when someone selects **Settings › About › Check for updates**. **Check for updates when Almend starts** is a setting that is **off by default**. It's offered once, after the first successful manual check ("Turn on" / "Not now"), and not asked again after either answer. When it's on, the app checks once per launch (a reloaded window doesn't check again). A newer version shows a notice with **View update**, which opens About › Updates. A failed or offline launch check is silent, and the next launch tries again. Nothing downloads in the background, either way. Store, Flathub and builds without the `updater` feature never check: `launch_update_check` returns nothing unless the mode is `self_update`.
- **Only after a confirm.** A newer version shows its number, date and release notes. **Install and restart** asks first. Then the app downloads the update, checks its signature against the public key built into the app, installs it and restarts. If the signature doesn't match, nothing is installed.
- **The signature covers the version.** `requireSignedVersion` is on, so the signature names the version it was made for. Someone who changes `latest.json` can't pass an older, validly signed release off as a newer one. `tauri build` writes the version into the signature on its own.
- **Where it looks:** `https://github.com/mimshavandi/almend-desktop/releases/latest/download/latest.json`. GitHub redirects `releases/latest/download/<file>` to that file on the newest release that isn't a draft or a pre-release. The endpoint is set in `apps/desktop/tauri.conf.json` (`plugins.updater.endpoints`); `updates::ENDPOINT` in the app must match it, and a test checks that.

## Which builds have it

| Build | How it's built | Updates |
|---|---|---|
| Direct download (DMG, MSI/NSIS, AppImage) | `--features updater` and `--config tauri.updater.conf.json`, with the public key | Checks and installs signed updates, when asked |
| Microsoft Store (MSIX) | `ALMEND_DISTRIBUTION=msix`, without `updater` | The Store updates it |
| Flathub | `ALMEND_DISTRIBUTION=flatpak`, without `updater` | Flatpak updates it |
| Development and source builds | no `updater` feature | None. About says so |

`apps/desktop/build.rs` fails the build if the `updater` feature is on and `ALMEND_DISTRIBUTION` is `msix` or `flatpak`, or if `ALMEND_DISTRIBUTION` has any other unknown value. The MSIX (T-STORE-04) and Flatpak (T-STORE-06) packaging must set `ALMEND_DISTRIBUTION`.

A direct build with the updater but no public key shows "This build has no update key" and doesn't check.

## One-time setup (owner)

Run this **on your own computer**, never in CI and never in this repository. Use the Tauri CLI version the app pins (`@tauri-apps/cli` 2.11):

```bash
npx @tauri-apps/cli signer generate -w ~/.tauri/almend.key
```

From `apps/desktop` this is the same thing: `npm run tauri signer generate -- -w ~/.tauri/almend.key`. It asks for a password. Use a long one and keep it in your password manager. It writes two files:

- `~/.tauri/almend.key`: the **private key**. Keep it out of every repository, and keep an offline backup, such as an encrypted copy in your password manager. If it's lost, installed apps can't take updates any more: users have to download a new build by hand. If it leaks, someone else could sign updates that installed apps accept.
- `~/.tauri/almend.key.pub`: the **public key**. It isn't secret.

A key made earlier may still have the old file name. The name doesn't matter to the tools, so keep using it or rename it.

Then:

1. Add two repository secrets in GitHub (Settings › Secrets and variables › Actions):
   - `TAURI_SIGNING_PRIVATE_KEY`: the contents of `~/.tauri/almend.key`.
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: its password.
2. Give the release build the public key, either way:
   - commit the contents of `almend.key.pub` as `plugins.updater.pubkey` in `apps/desktop/tauri.conf.json`, or
   - set it as the build environment variable `ALMEND_UPDATER_PUBKEY` (for example a repository *variable*, not a secret). It wins over the config in the app. The Tauri CLI reads only the config, to check the update signature's key, so a build with the variable also writes it into a config first (`scripts/release/updater-config.mjs`, below).

## What a release publishes

Each platform's release workflow (`.github/workflows/release-macos.yml`, `release-windows.yml`, `release-linux.yml`; see [Releasing](../releasing.md#the-release-workflows)) builds its direct-download installers with the updater on:

```bash
node ../../scripts/release/updater-config.mjs tauri.updater-key.conf.json
ALMEND_FEATURES=updater npm run tauri build -- --features updater --config tauri.updater.conf.json --config tauri.updater-key.conf.json
```

`ALMEND_DISTRIBUTION` stays unset (a direct download). `ALMEND_FEATURES=updater` makes the open-source licences list (`scripts/licenses.mjs`) include the updater's crates. The build runs with `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` and `ALMEND_UPDATER_PUBKEY` in the step's environment, from the secrets above; nothing is passed on a command line. `tauri.updater.conf.json` turns on `bundle.createUpdaterArtifacts`, so the build also writes the update bundle and its `.sig` file. After signing it, the Tauri CLI checks the signature's key against `plugins.updater.pubkey`; that is empty in `tauri.conf.json`, so `updater-config.mjs` writes `ALMEND_UPDATER_PUBKEY` into `tauri.updater-key.conf.json` (not committed) and the build passes it too. On macOS that's the `.app.tar.gz`, on Windows the `-setup.exe`, on Linux the `.AppImage`. A release has no build without the updater key.

The draft release holds:

- the installers and update bundles, with their `.sig` files, named `Almend-Desktop-<version>-<os>-<arch>.<ext>`;
- `latest.json`, written by `scripts/release/latest-json.mjs`, in the shape the Tauri updater reads:

```json
{
  "version": "0.2.0",
  "notes": "The version's section of CHANGELOG.md",
  "pub_date": "2027-01-15T10:00:00Z",
  "platforms": {
    "darwin-aarch64": { "signature": "<contents of the .sig>", "url": "https://github.com/mimshavandi/almend-desktop/releases/download/v0.2.0/Almend-Desktop-0.2.0-macos-arm64.app.tar.gz" },
    "darwin-x86_64": { "signature": "…", "url": "…" },
    "windows-x86_64": { "signature": "…", "url": "…" },
    "linux-x86_64-appimage": { "signature": "…", "url": "…" }
  }
}
```

- macOS and Windows are listed only when their installers are code-signed, so an installed, signed app is never offered an unsigned update.
- Each platform's pipeline makes its own draft for now, and its `latest.json` lists only that platform: the macOS release lists `darwin-aarch64` and `darwin-x86_64`. The example above is the shape with every platform.
- The Linux key names the package. The updater looks for `linux-x86_64-<appimage|deb|rpm>` first and then plain `linux-x86_64`; only the AppImage is listed, so a `.deb` or `.rpm` install is never offered a package it can't install. Those users download the new package by hand.
- `SHA256SUMS.txt`.

The MSIX and Flatpak jobs use neither the feature nor the signing secrets. Never print the key or the password in a log, and never pass them on a command line; use the environment variables.
