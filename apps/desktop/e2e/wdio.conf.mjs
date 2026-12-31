// Real-app e2e (T-SHELL-05): WebdriverIO talks to tauri-driver, which launches the
// built app through the platform's WebDriver (WebKitWebDriver on Linux, msedgedriver on
// Windows). macOS has no WKWebView WebDriver: see README.md for the manual checklist.
//
// Env:
//   ALMEND_E2E_APP   path to the built app (default: target/debug/almend-desktop[.exe])
//   TAURI_DRIVER     path to tauri-driver (default: ~/.cargo/bin/tauri-driver[.exe])
//   MSEDGEDRIVER     Windows: path to msedgedriver matching the installed WebView2

import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const win = process.platform === "win32";
const exe = win ? ".exe" : "";

const application =
  process.env.ALMEND_E2E_APP ?? path.resolve(here, "../../../target/debug", `almend-desktop${exe}`);
const tauriDriver =
  process.env.TAURI_DRIVER ?? path.join(os.homedir(), ".cargo", "bin", `tauri-driver${exe}`);

// One data dir for the whole run, so the relaunched app sees the same history. The app
// inherits this environment through tauri-driver and the native driver.
const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "almend-e2e-"));
process.env.ALMEND_DATA_DIR = dataDir;
// Models too (#448): the default is the person's real models folder, which a spec that
// deletes models or all local data would empty.
process.env.DN_MODELS_DIR = path.join(dataDir, "models");
// Slow the dev fake model down so Stop lands mid-answer.
process.env.ALMEND_FAKE_DELAY_MS ??= "80";

let driver;

/** The size the specs are written for (the app's default window size). */
const WIDE = 1280;

/**
 * Sizes the window and waits until it stays that size. The app places and shows its window
 * itself at startup (#172: it fits it to the screen's work area, 1024x768 on windows-latest),
 * and that can land after the first resize, putting the window back at the narrow size. The
 * specs then run in the narrow layout, where the artifact pane overlays the sidebar and
 * intercepts clicks (#768). So the size is set again until it has held, and a window that
 * never holds fails the run with the sizes it saw.
 */
async function sizeWindow() {
  const { browser } = await import("@wdio/globals");
  await browser.waitUntil(async () => browser.execute(() => document.readyState === "complete"), {
    timeout: 60_000,
  });
  await browser.setWindowSize(WIDE, 820);
  const inner = () => browser.execute(() => [window.innerWidth, window.innerHeight]);
  const seen = [];
  const deadline = Date.now() + 30_000;
  let held = 0;
  while (held < 5) {
    if (Date.now() > deadline) {
      throw new Error(
        `the window never held ${WIDE}px wide; inner sizes seen: ${JSON.stringify(seen.slice(-10))}`,
      );
    }
    const [w, h] = await inner();
    seen.push([w, h]);
    if (w >= WIDE - 100) {
      held += 1;
    } else {
      held = 0;
      await browser.setWindowSize(WIDE, 820);
    }
    await browser.pause(300);
  }
  console.log(`window held at ${JSON.stringify(seen[seen.length - 1])} inner`);
}

/**
 * The first start on a new data dir opens the recovery key's dialog by itself (ADR-0038): it
 * covers the whole window until the person chooses Not now (or saves the key). The specs are
 * about everything else, so this does what a person who isn't saving a key does. If anything
 * else still covers the sidebar's New chat button, it is logged, so a run says what it was.
 */
async function settleStart() {
  const { browser } = await import("@wdio/globals");
  const shown = () =>
    browser.execute(
      () =>
        document.querySelector('[data-testid="new-chat"]') !== null ||
        document.querySelector('[data-testid="recovery-key-dialog"]') !== null ||
        document.querySelector('[data-testid="getting-ready"]') !== null,
    );
  await browser.waitUntil(shown, {
    timeout: 60_000,
    timeoutMsg: "the app showed neither its sidebar, the recovery key dialog nor Getting ready",
  });
  // A new data dir has no search model yet, so the app opens on Getting ready. The specs run
  // without it (they never download a model), so this presses Skip for now, as a person would.
  const skipped = await browser.execute(() => {
    const skip = document.querySelector('[data-testid="getting-ready-skip"]');
    skip?.click();
    return skip !== null;
  });
  if (skipped) {
    console.log("getting ready: chose Skip for now");
    await browser.waitUntil(
      async () =>
        browser.execute(
          () =>
            document.querySelector('[data-testid="new-chat"]') !== null ||
            document.querySelector('[data-testid="recovery-key-dialog"]') !== null,
        ),
      { timeout: 60_000, timeoutMsg: "the app showed neither its sidebar nor the recovery key dialog after Skip for now" },
    );
  }
  const dismissed = await browser.execute(() => {
    const dialog = document.querySelector('[data-testid="recovery-key-dialog"]');
    const notNow = dialog && [...dialog.querySelectorAll("button")].find((b) => b.textContent.trim() === "Not now");
    notNow?.click();
    return notNow !== undefined && notNow !== null;
  });
  if (dismissed) {
    await browser.waitUntil(
      async () => browser.execute(() => document.querySelector('[data-testid="recovery-key-dialog"]') === null),
      { timeout: 10_000, timeoutMsg: "the recovery key dialog stayed open after Not now" },
    );
    console.log("recovery key dialog: chose Not now");
  }
  const covered = await browser.execute(() => {
    const b = document.querySelector('[data-testid="new-chat"]');
    if (!b) return null;
    const r = b.getBoundingClientRect();
    const e = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    return e && !b.contains(e) ? e.outerHTML.slice(0, 400) : null;
  });
  if (covered !== null) console.log(`New chat is covered by: ${covered}`);
}

export const config = {
  runner: "local",
  // Explicit order: the chat scenario counts conversations from an empty data dir.
  specs: ["./specs/chat.e2e.mjs", "./specs/working.e2e.mjs", "./specs/window.e2e.mjs", "./specs/artifacts.e2e.mjs", "./specs/artifact-child.e2e.mjs", "./specs/remote-server.e2e.mjs", "./specs/skills.e2e.mjs", "./specs/layout.e2e.mjs"],
  maxInstances: 1,
  hostname: "127.0.0.1",
  port: 4444,
  capabilities: [
    {
      maxInstances: 1,
      // tauri-driver speaks classic WebDriver only.
      "wdio:enforceWebDriverClassic": true,
      "tauri:options": { application },
    },
  ],
  logLevel: "warn",
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: { ui: "bdd", timeout: 180_000 },
  waitforTimeout: 30_000,

  onPrepare() {
    if (!fs.existsSync(application)) {
      throw new Error(
        `App not built at ${application}. Build it with: npm --prefix apps/desktop run build && cargo build -p almend-desktop --features dev-fake-model,custom-protocol`,
      );
    }
    console.log(`e2e data dir: ${dataDir}`);
  },

  // tauri-driver stays up for the whole worker, so reloadSession() relaunches the app
  // against the same data dir.
  async beforeSession(_config, _caps, specs) {
    // Only the spec about the chat's working state wants the fake to "load" before each answer,
    // as a local model's weights do; the others run without that wait.
    process.env.ALMEND_FAKE_LOAD_MS = specs.some((f) => f.includes("working.e2e")) ? "1200" : "0";
    const args = [];
    if (win && process.env.MSEDGEDRIVER) args.push("--native-driver", process.env.MSEDGEDRIVER);
    driver = spawn(tauriDriver, args, { stdio: [null, process.stdout, process.stderr] });
    await new Promise((r) => setTimeout(r, 1500));
  },

  // The app now fits its window to the screen's work area (#172). CI desktops are small
  // (1024×768 on windows-latest), which would put the app in its narrow layout, where the
  // artifact pane overlays the sidebar. The specs are written for the desktop layout, so set
  // the size every session starts with, and again after reloadSession() relaunches the app.
  async before() {
    await sizeWindow();
    await settleStart();
  },

  async onReload() {
    await sizeWindow();
    await settleStart();
  },

  afterSession() {
    driver?.kill();
  },

  onComplete() {
    fs.rmSync(dataDir, { recursive: true, force: true });
  },
};
