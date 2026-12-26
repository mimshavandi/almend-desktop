# Release notes

Release notes come from [CHANGELOG.md](../CHANGELOG.md). Nobody writes them from scratch at release time.

## While working

- A pull request that changes something people using the app or `dn` can notice adds one line under **Unreleased**, in the group that fits: Added, Changed, Deprecated, Removed, Fixed or Security.
- Write the line for users, not for contributors: what they can now do or what behaves differently, in their words ("Download a model", not "`HubClient::pull`"). Follow the writing rules in the [design system](design/design-system.md) §6.
- End the line with a link to the pull request.
- Describe only what is on `main`. A feature that isn't reachable in the app yet isn't listed until it is.
- Internal changes (refactors, tests, CI, docs) aren't listed.
- Never add a line to a released version's section. A branch made before a release can merge its line into that section without a conflict, so after merging `main`, check that your line is still under **Unreleased**. The `changelog` check fails a pull request that changes a released section.

If a pull request misses its line, a maintainer adds it in a follow-up pull request.

## At release time

1. Pick the version. Before 1.0, a minor bump (0.1 → 0.2) for new features or breaking changes, a patch bump for fixes only.
2. In `CHANGELOG.md`, rename **Unreleased** to the version and date, for example `## [0.2.0] - 2027-01-15`, and add a new empty **Unreleased** section above it. This pull request, and any later correction to a released section, needs the label `changelog: edit released`, or the `changelog` check fails. The same check fails when a pull request removes more than half of `CHANGELOG.md`.
3. Update the links at the bottom of the file: the new version compares against the previous tag, and **Unreleased** compares the new tag against `main`.
4. Set the same version in the workspace `Cargo.toml`, `apps/desktop/tauri.conf.json` and `apps/desktop/package.json`. Add a `<release>` for it at the top of `packaging/flatpak/ai.almend.app.metainfo.xml` (`type="stable"`, same date, a short summary of the CHANGELOG section).
5. **Check the published context sizes.** Run `cargo test -p dn-providers --lib published_sizes_are_recent -- --ignored`. It fails, naming them, for entries of the table of model context sizes (`crates/dn-providers/src/limits.rs`, `PUBLISHED`) last checked more than six months ago. For each one, open its `source`, correct the size if the page says otherwise, and set `checked` to today. Add a new model only from the page that states its size, never by analogy with a sibling: a model that isn't in the table stays unknown, and the app asks the person for its size. OpenAI's sizes aren't in that table: to update them, set `COMMIT` in `scripts/models/openai_context.py` to a newer LiteLLM commit, run the script once to see the file's new SHA-256, set `SHA256` to it, run it again, review the diff of `crates/dn-providers/src/openai_context.rs`, and update the commit named in `crates/dn-providers/NOTICE`.
6. **Check the Linux tool-server sandbox's network path.** A tool server with allowed hosts gets its own network namespace on Linux (ADR-0021 Amendment A3). Where the system restricts user namespaces (Ubuntu 23.10 and later, and maybe CI's Linux runner) and the launcher isn't covered by its AppArmor profile, the tests check only that the run is refused, with the reason. So run the full path yourself, once per release:
   - On Ubuntu 22.04 with the HWE kernel, or Debian 12 with the bookworm-backports kernel (Linux 6.2 or later, where user namespaces aren't restricted):

     ```sh
     DN_SANDBOX_REQUIRE_NETWORK=1 cargo test -p dn-sandbox --test service_linux
     DN_SANDBOX_REQUIRE_NETWORK=1 cargo test -p dn-tools --test sandboxed_stdio
     ```

   - On Ubuntu 24.04, with the release's .deb installed and the sandbox's permission given in the app (so the profile is loaded for `/usr/bin/dn-sandbox-launch`):

     ```sh
     DN_SANDBOX_REQUIRE_NETWORK=1 DN_SANDBOX_LAUNCHER=/usr/bin/dn-sandbox-launch cargo test -p dn-sandbox --test service_linux
     ```

   With `DN_SANDBOX_REQUIRE_NETWORK` set, a test that would only check the refusal fails instead. All must pass: the allowed host is reached through the proxy, and every probe the server must not do is refused.

   **The sandbox permission, in a desktop session** (ADR-0021 Amendment B). This needs a person: the password goes into the system's own prompt, so neither CI nor an assistant can do this step. Use an Ubuntu 24.04 **desktop** session, for example the UTM VM with a display and GNOME, logged in as an administrator, with the release's `.deb` installed. Then:
   - In **Settings → Tools**, **Sandbox on this computer** says "Tool servers that need the internet can't run here until you allow it."
   - Select **Allow…**. The dialog shows "What changes" and "What to know". Select **Allow**. GNOME's password prompt names the action, with the message "Almend wants to add a rule that lets its sandbox program create a private network for each tool server." Enter the password.
     - The row shows **Allowed** with today's date.
     - `aa-status` lists `dn-sandbox-launch`.
     - A sandboxed tool server with allowed hosts connects.
   - Select **Remove permission** and enter the password.
     - The row shows **Not allowed**.
     - `dn-sandbox-launch` is gone from `aa-status`.
     - That server stops, and its row shows **Needs permission**.
   - Select **Allow…** again and cancel the password prompt. The dialog says "Password cancelled. Nothing was changed."
   - Without `pkexec` installed (`sudo apt remove pkexec`, then reinstall it), **Allow** says "your system has no way to ask for your password here".
7. **Sign the Connect catalogue (owner).** If `apps/desktop/connect/catalogue.json` changed since it was last signed, sign it on your own computer with your catalogue key, in the release pull request:

   ```sh
   node scripts/connect/sign-catalogue.mjs ~/path/to/almend-catalogue-key.pem
   git add apps/desktop/connect/catalogue.json.sig
   ```

   The script checks that the key matches `apps/desktop/connect/catalogue.pub`. The release workflows run `node scripts/connect/check-signature.mjs` first and stop the release if the signature is missing, stale or made with another key; no secret is involved. While `catalogue.pub` is empty, releases go ahead and show Connect as not available (see [Connect catalogue key](#connect-catalogue-key-owner)).
   **Also sign the list of blocked models (owner).** If `apps/desktop/models/denylist.json` changed since it was last signed, sign it the same way, with its own key:

   ```sh
   node scripts/models/denylist.mjs sign ~/path/to/almend-denylist-key.pem
   git add apps/desktop/models/denylist.json.sig
   ```

   The release workflow runs `node scripts/models/denylist.mjs check` beside the catalogue's check (it needs no secret). While `apps/desktop/models/denylist.pub` is empty, releases go ahead and the Models page says "This version of Almend doesn't block any models yet" (see [Blocked-models key](#blocked-models-key-owner)). Raise `serial` and set `issued` to the day you sign: a list more than 30 days old shows a warning on the Models page, so every release is a reason to re-issue it.
8. Merge that pull request, then tag the merge commit `v<version>` and push the tag. The release workflow builds, signs and tests the installers and creates a **draft** release (see [Signed releases](#signed-releases)).
9. **Check dictation's first use on macOS, before publishing** (ADR-0026 stage 1). This needs a person: macOS shows its microphone prompt only to someone at the computer, so no test can answer it. On a Mac where the release's build has never been given the microphone (or after `tccutil reset Microphone ai.almend.app`), install the signed build from the draft release, then:
   - In **Settings › Voice**, download the recommended speech model. Nothing downloads before the click.
   - Press the mic in the composer. The macOS prompt shows "Almend uses the microphone only when you press the mic button." Select **Allow**.
     - Dictation keeps listening after the prompt closes (the prompt taking focus doesn't stop it), and the pill shows the time.
     - Say a short sentence, then press **Stop dictation**. The text appears in the composer, selected, and nothing is sent.
   - Start again and switch to another app: the mic closes with "Microphone off: window lost focus".
   - Start again and press Esc: "Dictation cancelled", nothing added.
   - Quit Almend, then check in Activity Monitor that no `almend-whisper` is left running.
   - In System Settings › Privacy & Security › Microphone, turn Almend off and press the mic: the composer says "Almend can't use the microphone. Allow it in System Settings › Privacy & Security › Microphone".
10. Check the draft: the assets, the "-unsigned" labels if any, and the notes. Its notes are the version's section of `CHANGELOG.md`, copied as written. Then select **Publish release**. Publishing makes it the latest release, and installed apps that check for updates are offered it.

## Connect catalogue key (owner)

The Connect list (ADR-0018) is used only if the catalogue is signed with the owner's key. The key stays on the owner's own hardware: it is never in the repository, in CI or in repo secrets. To make it, once:

```sh
node scripts/connect/new-key.mjs ~/path/outside/the/repo/almend-catalogue-key.pem
```

It writes the private key where you say (it refuses a path inside the repository) and the public key to `apps/desktop/connect/catalogue.pub`, which you commit; release builds compile it in. Then sign the catalogue (step 7 above). Anyone who edits the catalogue signs it again with the test key (`node scripts/connect/sign-catalogue.mjs --test`) so debug builds with the `connect-test-key` feature can read it; a test fails until they do.

## Blocked-models key (owner)

Almend's list of blocked models (`apps/desktop/models/denylist.json`, see the Models page) is read only if it is signed with its own owner key, separate from the catalogue's. The key stays on the owner's own hardware: never in the repository, in CI or in repo secrets. To make it, once:

```sh
node scripts/models/denylist.mjs new-key ~/path/outside/the/repo/almend-denylist-key.pem
```

It writes the private key where you say (it refuses a path inside the repository) and the public key to `apps/desktop/models/denylist.pub`, which you commit; release builds compile it in. Then sign the list (step 7 above). Anyone who edits the list signs it with the test key (`node scripts/models/denylist.mjs sign --test`) so tests and debug builds with the `connect-test-key` feature can read it; a test fails until they do. An entry is a Hugging Face repo and, optionally, one file's SHA-256 (without it the whole repo is blocked), with a one-sentence reason and the day it was added. A blocked model that is already on a computer stays listed and can be removed; it can't be used or downloaded.

## Signed releases

Two workflows build installers, and both call the same build workflows (`build-macos.yml`, `build-windows.yml`, `build-linux.yml` in `.github/workflows/`):

- **`release.yml`** runs for a `v<version>` tag and makes the release (see [The release workflow](#the-release-workflow)).
- **`release-preview.yml`** makes preview builds, signed only in a run started by hand from `main`. Its published pre-release is tagged `preview-v<version>.<short commit>`, outside `v*`, so it is never mistaken for a release tag (older previews keep their `v<version>-preview.<short>` tags).

Signing in both (the jobs `macos-signed` and `windows-signed` run in the Environment `release`; in the release workflow they always run):

- **macOS, run by hand from `main`** (or for a release tag; job `macos-signed`): the job uses the GitHub Environment **`release`**, which only `main` and release tags may use. If the environment has every Apple secret and variable in the table below, Tauri imports the certificate into a temporary keychain, signs the app and its external binaries (`dn-sandbox-launch`, `almend-whisper`) with the Developer ID, the hardened runtime and `Entitlements.plist`, and notarizes and staples the app. The workflow then notarizes and staples the `.dmg`. The smoke tests also run `spctl --assess --type execute -vv` on the app, `xcrun stapler validate` on the app and the `.dmg`, and `codesign --verify --strict` on both external binaries, and check that they carry the app's team and the hardened runtime.
- **If the environment has none of the Apple secrets**, the build keeps its ad-hoc signature, and the run summary says "not notarized".
- **If it has only some of them**, the run fails and names the missing ones, never their values (`scripts/release/signing-check.mjs`).
- **A `release-preview-check-*` tag, or a run from another branch** (job `macos`), never uses the environment and always builds with an ad-hoc signature.
- **Windows, run by hand from `main`** (or for a release tag; job `windows-signed`): with every eSigner secret in the table below, the app, the speech helper (`almend-whisper.exe`), the Vulkan loader (`vulkan-1.dll`) and the NSIS installer are signed with the owner's SSL.com certificate and time-stamped. See [Windows code signing](#windows-code-signing-owner). The smoke tests run `signtool verify /pa /v` on the installer and on the installed app, helper and loader, and fail if one isn't signed or has no timestamp.
- **Windows, without any eSigner secret in the environment**: a preview build is unsigned, and the run summary and the release notes say so. A release (`release.yml`) fails at once, before building: there is no unsigned Windows release. In `release-preview`, a `release-preview-check-*` tag or a run from another branch (job `windows`) never uses the environment and is always unsigned.
- **Windows, with only some eSigner secrets**: the run fails and names the missing ones, never their values.

The App Store Connect key for notarization is written to the runner's temporary folder with mode 600 and deleted at the end of the job, whatever its result. Linux preview builds stay unsigned.

### The release workflow

Tag the merge commit of the release pull request `v<version>` and push the tag (step 8). `release.yml` then:

1. **Checks the tag, before building anything** (`scripts/release/tag-check.mjs`): it is `v` and the version in `apps/desktop/tauri.conf.json`, `apps/desktop/package.json` and the workspace `Cargo.toml`, `CHANGELOG.md` has a section for it, and the tagged commit is on `main`. It also runs the catalogue and blocked-models signature checks (step 7). A version with a `-` part (`0.2.0-rc.1`) is a pre-release.
2. **Checks the updater key** (job `updater-key`, in the Environment `release`): without `TAURI_SIGNING_PRIVATE_KEY`, its password and `ALMEND_UPDATER_PUBKEY`, no release is built, because every release has to be able to update itself.
3. **Builds, signs and tests** macOS (arm64 and x64), Windows and Linux, with the self-updater on, in the Environment `release`. The smoke tests are the same as the preview's. A platform's signing is decided from the environment as described under [What happens without them](#what-happens-without-them).
4. **Creates a draft GitHub release** (job `draft`, only if every build passed) with the installers, the update bundles and their `.sig` files, `latest.json` and `SHA256SUMS.txt`. Its notes are the version's section of `CHANGELOG.md`, as written. Before it creates the draft, it checks that the tag still points at the commit the run built, and that every `.sig` file is a signature, made with the key pair of `ALMEND_UPDATER_PUBKEY`, of the file beside it (`scripts/release/verify-sigs.mjs`): a key pair that doesn't match fails the run here, not on every installed app. The draft's tag is the built commit. A pre-release version makes a draft marked as pre-release. The workflow **never publishes**: you check the draft (step 10) and select **Publish release**.

The release names its files `Almend-Desktop-<version>-<os>-<arch>.<ext>`. Without the Apple secrets the Mac files get `-unsigned` before the extension (`…-macos-arm64-unsigned.dmg`) and have no update bundle. `latest.json` lists macOS only when it is signed, Windows always (a release without Windows signing doesn't get this far), and the Linux AppImage (`linux-x86_64-appimage`). Linux packages aren't code-signed; deb and rpm installs aren't offered updates, and the AppImage's update is signed with the updater key.

**Owner settings the workflow needs**, in GitHub (not in the repository):

- **Settings › Environments › release › Deployment branches and tags:** add a rule of type **Tag** with the pattern `v*` beside `main` (a branch rule named `v*` would let a branch called `v…` reach the environment). Without it a tag run is refused by the environment.
- **A tag ruleset for `v*`** (Settings › Rules › Rulesets, target tags): only you may create them, and nobody may update or delete one. A pushed `v*` tag runs the workflow file of the tagged commit with the signing secrets, so who can create such a tag decides who can sign: the check that the commit is on `main` catches mistakes, not someone who edits the workflow.
- The variable `ALMEND_UPDATER_PUBKEY` (repository or environment) and the updater secrets, see below.

### Secrets and variables (owner)

Set these in **Settings › Environments › release**, or with `gh secret set <NAME> --env release` and `gh variable set <NAME> --env release`:

| Platform | Secrets | Variables |
|---|---|---|
| macOS (Developer ID + notarization) | `APPLE_CERTIFICATE` (base64 `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_API_KEY_P8` (contents of the App Store Connect `.p8`), `APPLE_API_KEY` (its Key ID), `APPLE_API_ISSUER` | `APPLE_SIGNING_IDENTITY` (`Developer ID Application: … (TEAMID)`), `APPLE_TEAM_ID` |
| Windows (SSL.com eSigner, through jsign) | `ES_USERNAME`, `ES_PASSWORD`, `ES_CREDENTIAL_ID`, `ES_TOTP_SECRET` | none |
| Updater (all platforms) | `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | `ALMEND_UPDATER_PUBKEY` |

The updater secrets and `ALMEND_UPDATER_PUBKEY` are for the release workflow. Keep the two secrets in the `release` environment only: a repository-level secret can be read by a workflow on any branch. The release workflows pass no secret to the build workflows they call (no `secrets: inherit`): only the jobs that name the Environment `release` read its secrets. (The public key is not secret and may be a repository variable.) See [Signed updates](store/updates.md) for how to make the updater key.

### Windows code signing (owner)

The certificate is an SSL.com individual-validation ("Personal ID") code-signing certificate, valid until 2027-12-23, used through eSigner cloud signing: the private key stays at SSL.com and each signing is an API call. The certificate's yearly signing allowance is 240 signings, with one credential. Put these four secrets in the `release` environment (Settings › Environments › release, or `gh secret set <NAME> --env release`). Nobody but you needs to see their values, and the workflow never prints them.

| Secret | What it is |
|---|---|
| `ES_USERNAME` | Your SSL.com account user name (it can't contain `\|`). |
| `ES_PASSWORD` | Your SSL.com account password. |
| `ES_CREDENTIAL_ID` | The credential ID of the certificate's eSigner credential (a UUID). |
| `ES_TOTP_SECRET` | The base64 secret SSL.com shows when you set up the authenticator app for eSigner (the text under the QR code). It is the secret itself, not a six-digit code: jsign makes the codes. Copy it when SSL.com shows it. |

To get them, once, after SSL.com has issued the certificate:

1. In your SSL.com account, activate eSigner for the certificate's order, and set up its authenticator. Copy the TOTP secret it shows, for `ES_TOTP_SECRET`.
2. Open the order again. The eSigner section lists the credential ID, for `ES_CREDENTIAL_ID`. If you can't find it there, SSL.com support can tell you, or you can list your credentials with SSL.com's eSigner API (`credentials/list`).
3. Create the four secrets. Then run **release-preview** by hand from `main`: the run summary says "N eSigner signings in this run", and the Windows smoke test lists each signed file. Without all four, the Windows installer is built unsigned and labelled so; with only some of them the run fails and names the missing ones.

**What is signed, and how often.** One signed build makes 10 signings: the app, the speech helper, the Vulkan loader and the installer, plus six files Tauri signs while it builds the installer (five NSIS plugin DLLs and the uninstaller). The certificate's yearly allowance is 240 signings, so about 24 signed builds a year. Only a build started by hand from `main`, or a release tag, signs, so start one for a release or a check that needs a signed build, not for a look. A preview tag or another branch never signs and never counts; a release tag signs, so tag only a release. The signing command (`scripts/release/sign-windows.mjs`) writes each signing to a log and never signs a file it already signed in the same run; the count is in the run summary and in `smoke-windows-signing.txt` in the artifact. The uninstaller `uninstall.exe` is reported in the smoke text, not required.

**How it signs.** jsign (Apache-2.0, `JSIGN_VERSION` and `JSIGN_SHA256` in the workflow) runs on the runner's Java and calls SSL.com's eSigner API at `https://cs.ssl.com`. The password and the TOTP secret reach jsign only through environment variables, not its command line. Each signature is time-stamped by SSL.com's RFC 3161 server (`http://ts.ssl.com`), so it stays valid after the certificate expires. To move to a newer jsign, change the two values together: the SHA-256 is the one GitHub shows next to `jsign-<version>.jar` on [the release page](https://github.com/ebourg/jsign/releases).

**Renewal.** The certificate ends on 2027-12-23. Before then, get the new certificate, activate eSigner for it, and replace `ES_CREDENTIAL_ID` (and `ES_TOTP_SECRET` if SSL.com gives a new one).

### What happens without them

- **A platform with all its secrets** is signed: notarized and stapled on macOS, Authenticode-signed (the exe inside and the installer) on Windows.
- **A platform with none of its secrets** is built unsigned and labelled so in a preview. In a release, macOS is labelled the same way (its file names end in `-unsigned`, the run summary says so, and it isn't listed in `latest.json`, so an installed app is never offered an unsigned update); Windows fails the run.
- **A platform with only some of them** fails the run and names the missing ones (never their values). A half-set-up account never ships unsigned by accident.
- **Without the updater key** no release is built: every release must be able to update itself.

`scripts/release/signing-check.mjs` makes these decisions, `scripts/release/tag-check.mjs` checks the tag, `scripts/release/latest-json.mjs` writes the updater manifest from the signed bundles, and `scripts/release/verify-sigs.mjs` checks the update signatures against the public key. All four have tests in CI.
### The sandbox launcher

Local tool servers and skill scripts run through `dn-sandbox-launch` (ADR-0021, Amendment A). Every release build stages it first, with `node scripts/package/stage-sandbox-launcher.mjs`, and passes `--config tauri.sandbox.conf.json` to `tauri build`. Tauri then puts the launcher next to the app's own executable:

- **macOS:** `Contents/MacOS/dn-sandbox-launch`, signed with the app's identity and hardened runtime and notarized with it. A launcher left unsigned would fail notarization, so check it with `codesign --verify --strict` after a build.
- **Linux:** `/usr/bin/dn-sandbox-launch` in the `.deb` and `.rpm`, `usr/bin/` in the AppImage.
- **Linux `.deb`:** the same overlay adds the launcher's AppArmor profile, inactive, at `/usr/share/almend/apparmor/usr.bin.dn-sandbox-launch`, and the `postinst`/`postrm` from `packaging/linux/deb/`. The package never loads the profile: only the app's consent flow does, after the person agrees (ADR-0021 Amendment B). On upgrade `postinst` refreshes a profile the person already agreed to. After a build, check the package with `dpkg-deb -c` (the profile is listed) and `dpkg-deb -e` (the scripts are there and executable).
- **Windows:** no launcher yet. A local tool server there says the sandbox isn't available; it never runs without one unless the person chose "Run without sandbox".

Development builds don't list the launcher in `tauri.conf.json`, so they, `cargo test` and clippy never need the staged file. Run `cargo build -p dn-sandbox` to put a launcher next to a debug app. Every workflow that builds a release must run the same stage step before it builds.

### The speech helper

Dictation turns speech into text in `almend-whisper`, a separate program shipped next to the app (ADR-0026 §2.1, amended): whisper.cpp can't share llama.cpp's ggml in one binary. Every release build stages it with `node scripts/package/stage-whisper.mjs` (macOS and Linux next to the launcher, Windows before its `tauri build`). It is listed in `bundle.externalBin` of `tauri.sandbox.conf.json` (macOS, Linux) and `tauri.vulkan-windows.conf.json` (Windows), so Tauri puts it next to the app's executable and, on macOS, signs it with the app's identity and hardened runtime and notarises it with the app. Check it with `codesign --verify --strict Almend.app/Contents/MacOS/almend-whisper` after a build.

The microphone permission comes from `Info.plist` (`NSMicrophoneUsageDescription`, merged by Tauri) and `Entitlements.plist` (`com.apple.security.device.audio-input`, which the hardened runtime needs). Flatpak and MSIX don't carry the helper yet (#829).

Development builds find the one `cargo build -p almend-whisper-helper` puts in the same `target` folder.

### The document reader

PDF and Word files attached to a chat are read in `almend-docs`, a second program of the `dn-docs` package shipped next to the app (#1190): a crafted file can make a parser use gigabytes or run for minutes, and that must cost one process, not the app. Every release build stages it with `node scripts/package/stage-docs.mjs` next to `stage-whisper.mjs`, and it is listed in `bundle.externalBin` of the same two configs, so Tauri puts it next to the app's executable and, on macOS, signs and notarises it with the app. Check it with `codesign --verify --strict Almend.app/Contents/MacOS/almend-docs`. The app starts one per file, kills it at 33 seconds and at 1 GiB of memory, and on macOS runs it under a deny-by-default sandbox profile; with the helper missing, attaching a document says so instead of reading it in the app. Flatpak and MSIX don't carry it yet (#829), so documents can't be attached there. Development builds find the one `cargo build -p dn-docs` puts in the same `target` folder. A local `tauri build` without `--config tauri.sandbox.conf.json` (or `tauri.vulkan-windows.conf.json` on Windows) has no helper. That build can't attach documents, and says so each time one is attached. On Windows the release build signs `almend-docs.exe` before `tauri build`, as it does the speech helper, and the install check verifies its signature. The macOS check verifies it next to the launcher and the speech helper.
