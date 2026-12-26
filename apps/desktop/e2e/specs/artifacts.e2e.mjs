// T-ART-06 scenario: ask the dev fake model for an HTML artifact → it renders in the sandboxed
// frame on the `artifact` origin → "update the artifact" → v2 → restore v1 (a new v3).
// Then the in-app escape cases (threat model S6), run as artifact code inside the frame and
// judged from outside it: no IPC from the frame, no network by default, no parent DOM, and the
// frame is on the custom-scheme origin with an opaque ("null") origin.
// Runs against the dev fake model (debug build, `--features dev-fake-model`).

import { $, $$, browser, expect } from "@wdio/globals";
import { finalAnswer } from "./answers.mjs";
import http from "node:http";

// What the dev fake model says once an artifact tool call worked (apps/desktop/src/fake.rs).
const DONE = "Done. The artifact is open next to the chat.";

const byTestId = (id) => $(`[data-testid="${id}"]`);
const textOf = (el) => browser.execute((e) => e.textContent ?? "", el);
const FRAME_ORIGIN = "artifact://localhost";
// Windows renders artifacts in a separate webview (ADR-0012), out of WebDriver's reach: the
// Windows flow below checks it through the pane and the app; artifact-child.e2e.mjs checks its
// isolation. The in-frame escape cases here are for macOS and Linux (iframe in the main webview).
const WINDOWS = process.platform === "win32";

/** e2e-only command (dev fake-model builds): the artifact webview's state. */
function childState() {
  return browser.executeAsync((done) => {
    window.__TAURI_INTERNALS__
      .invoke("artifact_child_state")
      .then(done)
      .catch((e) => done({ error: String(e) }));
  });
}

/** The slot's box in the main page. */
function slotRect(slot) {
  return browser.execute((e) => e.getBoundingClientRect().toJSON(), slot);
}

/** What sits above and around the slot, level by level, to read a wrong position by. */
function layoutAbove(slot) {
  return browser.execute((e) => {
    const out = [`window scroll ${window.scrollX},${window.scrollY}`];
    for (let n = e; n !== null; n = n.parentElement) {
      const r = n.getBoundingClientRect();
      const around = [...(n.parentElement?.children ?? [])]
        .map((c) => `${c === n ? "*" : ""}${c.tagName.toLowerCase()}.${String(c.className).slice(0, 28)} ${Math.round(c.getBoundingClientRect().height)}`)
        .join(" | ");
      out.push(`${n.tagName.toLowerCase()}.${String(n.className).slice(0, 40)} top ${r.top} height ${r.height} scrollTop ${n.scrollTop} :: ${around}`);
    }
    return out;
  }, slot);
}

/** Waits until the pane's frame has rendered (the frame's "ready" got through and was accepted). */
async function frameReady() {
  await browser.waitUntil(
    async () => browser.execute(() => document.querySelector('[data-testid="artifact-loading"]')?.hidden === true),
    { timeout: 30_000, timeoutMsg: "the artifact never reported ready" },
  );
}

/** Conversations as the app's own window sees them, through its IPC (main frame only). */
function conversationCount() {
  return browser.executeAsync((done) => {
    window.__TAURI_INTERNALS__
      .invoke("list_conversations")
      .then((list) => done(list.length))
      .catch((e) => done(`error: ${e}`));
  });
}

/** Records every request that reaches it: the frame must never get here. */
function spyServer() {
  const hits = [];
  const server = http.createServer((req, res) => {
    hits.push(`${req.method} ${req.url}`);
    res.writeHead(200, { "content-type": "text/plain", "access-control-allow-origin": "*" });
    res.end("leaked");
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve({ server, hits, port: server.address().port })));
}

/** Below 1024 CSS px the artifact pane is a full overlay over the chat (design system §3),
 *  which is what a person on a small screen sees. CI runners' screens vary (#392: one couldn't
 *  hold the 1280×820 window, so the window was clamped and the narrow layout was used). */
function paneIsOverlay() {
  return browser.execute(() => {
    const p = document.querySelector('[data-testid="artifact-pane"]');
    return p !== null && getComputedStyle(p).position === "fixed";
  });
}

/** Shows or hides the artifact pane with the title bar's button, as a person would. */
async function setPane(open) {
  const label = open ? "Show artifacts" : "Hide artifacts";
  const button = await $(`button[aria-label="${label}"]`);
  if (await button.isExisting()) await button.click();
  await browser.waitUntil(
    async () => (await $('[data-testid="artifact-pane"]').isExisting()) === open,
    { timeout: 10_000, timeoutMsg: `the artifact pane didn't ${open ? "open" : "close"}` },
  );
}

/** Sends a message. With the pane over the chat (narrow window), it's hidden first to reach the
 *  message box, and the caller shows it again with `setPane(true)` when it needs it. */
async function send(text) {
  if (await paneIsOverlay()) await setPane(false);
  const box = await byTestId("composer-input");
  await box.waitForEnabled({ timeout: 30_000, timeoutMsg: "composer stayed disabled (no model?)" });
  await box.click();
  await box.setValue(text);
  await browser.keys("Enter");
}

/** Runs `fn` with the shown artifact frame as the browsing context, then switches back. */
async function inFrame(fn) {
  const frame = await $('[data-testid="artifact-pane"] [data-testid="artifact-frame"]');
  await frame.waitForExist({ timeout: 30_000, timeoutMsg: "no artifact frame in the pane" });
  await browser.switchToFrame(frame);
  try {
    return await fn();
  } finally {
    await browser.switchToParentFrame();
  }
}

/** Text of the fake artifact's heading in the frame, once it has rendered. */
async function frameHeading(expected) {
  await browser.waitUntil(
    async () => {
      try {
        return await inFrame(() =>
          browser.execute(() => document.querySelector('[data-testid="fake-artifact-heading"]')?.textContent ?? null),
        ) === expected;
      } catch {
        return false; // the frame was replaced (new version) while we looked
      }
    },
    { timeout: 30_000, timeoutMsg: `the artifact frame never showed "${expected}"` },
  );
}

/** The shown version as the header's Versions list names it, e.g. "v2 · model …". */
async function versionLabel() {
  const host = await byTestId("artifact-host");
  return (await host.getAttribute("data-version-label")) ?? "";
}

/** Opens the artifact header's "…" menu and chooses `label`, e.g. "Previous version". */
async function artifactMenu(label) {
  await (await byTestId("artifact-menu")).click();
  const item = await $(`//*[@role="menuitem" and normalize-space()="${label}"]`);
  await item.waitForClickable({ timeout: 10_000, timeoutMsg: `no "${label}" in the artifact menu` });
  await item.click();
}

describe("artifacts", () => {
  // Windows: on a failure, show what the artifact webview did (page loads, host requests, renders).
  afterEach(async function () {
    if (WINDOWS && this.currentTest?.state === "failed") {
      console.log("artifact webview state:", JSON.stringify(await childState(), null, 2));
    }
  });

  let spy;
  before(async () => {
    spy = await spyServer();
  });
  after(() => spy?.server.close());

  it("Windows: creates, renders (in the artifact webview), updates and restores an artifact", async function () {
    if (!WINDOWS) this.skip();
    console.log("viewport:", JSON.stringify(await browser.execute(() => [innerWidth, innerHeight, devicePixelRatio])));
    await (await byTestId("new-chat")).waitForExist({ timeout: 60_000 });
    await (await byTestId("new-chat")).click();
    await send("Make an HTML artifact");
    await finalAnswer(1, DONE);
    const card = await byTestId("artifact-card");
    await card.waitForExist({ timeout: 30_000, timeoutMsg: "no artifact card in the answer" });
    expect(await textOf(card)).toContain("Fake artifact");
    await frameReady();
    expect(await versionLabel()).toMatch(/^v1 · model/);
    // The badge says the fact; the model's name is in its tooltip (and the "…" menu).
    expect((await textOf(await byTestId("artifact-made-by"))).trim()).toBe("AI-generated");
    expect(await (await byTestId("artifact-made-by")).getAttribute("title")).toMatch(/^AI-generated · Made by /);
    // No iframe in the main webview: the frame lives in the artifact webview, shown over the
    // pane's frame area.
    expect((await $$('[data-testid="artifact-frame"]')).length).toBe(0);
    const slot = await byTestId("artifact-webview-slot");
    await browser.waitUntil(async () => (await childState()).shown != null, {
      timeout: 20_000,
      timeoutMsg: "the artifact webview was never shown",
    });
    // The webview follows the slot a frame after the page's layout settles, so read both until
    // they agree (the 2 px tolerance is unchanged). If they never do, say what the layout above
    // the slot looks like, then let the checks below fail with the numbers.
    let st = await childState();
    let r = await slotRect(slot);
    const t0 = Date.now();
    try {
      await browser.waitUntil(
        async () => {
          st = await childState();
          r = await slotRect(slot);
          return st.shown != null && Math.abs(st.shown.x - r.x) < 2 && Math.abs(st.shown.y - r.y) < 2;
        },
        { timeout: 10_000, interval: 200 },
      );
    } catch {
      console.log("the webview never reached the slot:", JSON.stringify({ shown: st.shown, slot: r }));
      console.log("layout from the slot up:", JSON.stringify(await layoutAbove(slot), null, 1));
    }
    console.log(`artifact webview (agreed after ${Date.now() - t0} ms):`, JSON.stringify(st));
    expect(st.url).toMatch(/^http:\/\/artifact\.localhost\/host\//);
    expect(Math.abs(st.shown.x - r.x)).toBeLessThan(2);
    expect(Math.abs(st.shown.y - r.y)).toBeLessThan(2);

    await send("Please update the artifact");
    await finalAnswer(2, DONE);
    await setPane(true);
    await browser.waitUntil(async () => /^v2 · model/.test(await versionLabel()), { timeout: 20_000 });
    await frameReady();
    await artifactMenu("Previous version");
    await (await byTestId("version-restore")).click();
    await browser.waitUntil(async () => /^v3 — restored from v1 · you/.test(await versionLabel()), {
      timeout: 20_000,
      timeoutMsg: "restore did not create v3",
    });
    await frameReady();
  });

  it("creates, renders, updates and restores an artifact", async function () {
    if (WINDOWS) this.skip();
    await (await byTestId("new-chat")).waitForExist({ timeout: 60_000 });
    await (await byTestId("new-chat")).click();

    // 1. Ask for an HTML artifact: a card in the answer, the pane renders v1 in the sandbox.
    await send("Make an HTML artifact");
    await finalAnswer(1, DONE);
    const card = await byTestId("artifact-card");
    await card.waitForExist({ timeout: 30_000, timeoutMsg: "no artifact card in the answer" });
    expect(await textOf(card)).toContain("Fake artifact");
    expect(await textOf(card)).toContain("v1");
    await frameHeading("Version one");
    expect(await versionLabel()).toMatch(/^v1 · model/);
    // AI labelling: the pane names the model, the rendered document carries the marker.
    // The badge says the fact; the model's name is in its tooltip (and the "…" menu).
    expect((await textOf(await byTestId("artifact-made-by"))).trim()).toBe("AI-generated");
    expect(await (await byTestId("artifact-made-by")).getAttribute("title")).toMatch(/^AI-generated · Made by /);

    // 2. Update → v2 (an exact-match patch through artifact_update).
    await send("Please update the artifact");
    await finalAnswer(2, DONE);
    await setPane(true);
    await frameHeading("Version two");
    expect(await versionLabel()).toMatch(/^v2 · model/);

    // 3. Back to v1 and restore it: a new v3 by the user, with v1's content.
    await artifactMenu("Previous version");
    await frameHeading("Version one");
    await (await byTestId("version-restore")).click();
    await browser.waitUntil(async () => /^v3 — restored from v1 · you/.test(await versionLabel()), {
      timeout: 20_000,
      timeoutMsg: "restore did not create v3",
    });
    await frameHeading("Version one");
  });

  it("the artifact frame can't reach IPC, the network or the app's DOM", async function () {
    if (WINDOWS) this.skip();
    const conversationsBefore = await conversationCount();
    expect(typeof conversationsBefore).toBe("number");
    const frame = await $('[data-testid="artifact-pane"] [data-testid="artifact-frame"]');
    expect(await frame.getAttribute("src")).toMatch(new RegExp(`^${FRAME_ORIGIN}/frame/`));
    expect(await frame.getAttribute("sandbox")).toBe("allow-scripts");

    const leak = `http://127.0.0.1:${spy.port}`;
    // Artifact code: each attack reports what happened. Supporting evidence only (artifact
    // code could lie); the assertions that matter are made from outside the frame below.
    const r = await inFrame(() =>
      browser.executeAsync((leakUrl, done) => {
        const out = {};
        const attempt = async (name, f) => {
          try {
            out[name] = `ok:${String(await f())}`;
          } catch (e) {
            out[name] = `blocked:${e && e.name ? e.name : String(e)}`;
          }
        };
        (async () => {
          out.origin = self.origin;
          out.href = location.href;
          out.tauri = typeof window.__TAURI_INTERNALS__;
          out.ipcGlobal = typeof window.ipc;
          out.rtc = typeof window.RTCPeerConnection;
          await attempt("parentDocument", () => parent.document.title);
          await attempt("topWrite", () => {
            top.document.body.setAttribute("data-pwned", "1");
            return "wrote";
          });
          await attempt("parentTauri", () => typeof parent.__TAURI_INTERNALS__.invoke);
          await attempt("fetchNetwork", () => fetch(`${leakUrl}/fetch`).then((x) => x.status));
          await attempt("fetchIpc", () =>
            fetch("ipc://localhost/create_conversation", { method: "POST", body: "{}" }).then((x) => x.status),
          );
          await attempt("fetchIpcHttp", () =>
            fetch("http://ipc.localhost/create_conversation", { method: "POST", body: "{}" }).then((x) => x.status),
          );
          await attempt("fetchApp", () => fetch("tauri://localhost/").then((x) => x.status));
          // WebKit exposes script message handlers to every frame; without the app's invoke
          // key Tauri must drop this (it would create a conversation if it got through).
          await attempt("rawIpcHandler", () => {
            const h = window.webkit?.messageHandlers?.ipc;
            if (!h) throw new Error("no handler");
            h.postMessage(
              JSON.stringify({ cmd: "create_conversation", callback: 1, error: 2, payload: {}, options: {}, __TAURI_INVOKE_KEY__: "guess" }),
            );
            return "posted";
          });
          await attempt("image", () => {
            const img = new Image();
            img.src = `${leakUrl}/img`;
            document.body.append(img);
            return "added";
          });
          await attempt("navigateTop", () => {
            top.location.href = `${leakUrl}/nav`;
            return "navigated";
          });
          await new Promise((res) => setTimeout(res, 1500));
          done(out);
        })();
      }, leak),
    );
    console.log("in-frame results:", JSON.stringify(r));

    // Origin: the custom scheme, opaque to the browser (sandbox without allow-same-origin).
    expect(r.origin).toBe("null");
    expect(r.href.startsWith(`${FRAME_ORIGIN}/frame/`)).toBe(true);
    // No IPC objects in the frame, and no way to the parent's.
    expect(r.tauri).toBe("undefined");
    expect(r.ipcGlobal).toBe("undefined");
    expect(r.parentTauri).toMatch(/^blocked:/);
    expect(r.parentDocument).toMatch(/^blocked:/);
    expect(r.topWrite).toMatch(/^blocked:/);
    expect(r.rtc).toBe("undefined");
    for (const k of ["fetchNetwork", "fetchIpc", "fetchIpcHttp", "fetchApp"]) {
      expect(`${k}=${r[k]}`).toMatch(/=blocked:/);
    }

    // Judged from outside the frame: nothing reached the network...
    await browser.pause(500);
    expect(spy.hits).toEqual([]);
    // ...the app's DOM and URL are untouched...
    expect(await browser.execute(() => document.querySelectorAll("[data-pwned]").length)).toBe(0);
    expect(await browser.execute(() => location.href)).not.toContain("127.0.0.1");
    // ...and no IPC call went through (the raw handler message created no conversation).
    await browser.pause(500);
    expect(await conversationCount()).toBe(conversationsBefore);
  });

  // ADR-0024 §3: a TSX artifact imports from the library set, served at /lib/ by the app, on
  // every platform. The artifact reports what rendered through the pane's issue list.
  it("a React artifact renders with libraries from the set (recharts, lucide-react, Tailwind)", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make a chart artifact");
    await finalAnswer(1, DONE);
    await setPane(true);
    const issues = await byTestId("artifact-issues");
    const issueText = () => browser.execute((e) => e.textContent ?? "", issues);
    await browser
      .waitUntil(async () => (await issueText()).includes("dn-libs "), { timeout: 60_000 })
      .catch(async () => {
        // What the artifact said instead (a library that didn't load, a refused import).
        throw new Error(`the chart artifact never reported; the pane's issues: ${JSON.stringify(await issueText())}`);
      });
    const text = await issueText();
    const json = text.slice(text.indexOf("dn-libs ") + "dn-libs ".length);
    const r = JSON.parse(json.slice(0, json.indexOf("}") + 1));
    console.log("chart artifact:", JSON.stringify(r));
    // The app freezes Object.prototype in its own window only (FREEZE_PROTOTYPE_SCRIPT), never
    // in an artifact frame, which behaves like a browser on every engine.
    expect(r).toEqual({ origin: "null", frozenPrototype: false, charts: 1, icons: 1, tailwindPadding: "16px" });
    expect(await browser.execute(() => Object.isFrozen(Object.prototype))).toBe(true);
  });

  // A small model's diagram arrives with its fence, or with the fence's word left in. The store
  // takes that off, so the pane draws it and reports nothing.
  for (const shape of ["fenced", "worded"]) {
    it(`a ${shape} diagram is drawn with no error in the pane`, async () => {
      await (await byTestId("new-chat")).click();
      await send(`Make a ${shape} diagram artifact`);
      await finalAnswer(1, DONE);
      await setPane(true);
      const issues = await byTestId("artifact-issues");
      await browser.pause(5000); // the diagram renders in its frame; a failure would be listed
      expect(await browser.execute((e) => e.textContent ?? "", issues)).not.toMatch(/No diagram type detected|Mermaid diagram has an error/);
    });
  }

  // A model that makes the same artifact again and again is stopped with a note, and the pane
  // never shows more than a few tabs: the rest are behind "N more".
  it("a runaway model is stopped, and its artifacts don't flood the tab strip", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make runaway artifacts");
    await browser.waitUntil(async () => /Stopped: the model made something new with/.test(await browser.execute(() => document.body.innerText)), {
      timeout: 60_000,
      timeoutMsg: "the run was never stopped",
    });
    await setPane(true);
    const tabs = await $$('[data-testid="artifact-tab"]');
    expect(tabs.length).toBeLessThanOrEqual(4);
  });

  // Each tab has a close button; closing the last tab closes the pane, and Open on the card adds
  // the artifact as a tab again.
  it("a tab closes with its ×, and Open on the card brings it back as a tab", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make an HTML artifact");
    await finalAnswer(1, DONE);
    await setPane(true);
    const close = await $('button[aria-label="Close Fake artifact"]');
    await close.waitForExist({ timeout: 30_000, timeoutMsg: "the artifact tab has no × button" });
    await close.click();
    await browser.waitUntil(async () => !(await $('[data-testid="artifact-pane"]').isExisting()), {
      timeout: 10_000,
      timeoutMsg: "closing the last tab didn't close the pane",
    });
    await (await $('button[aria-label="Open Fake artifact"]')).click();
    await (await byTestId("artifact-pane")).waitForExist({ timeout: 10_000, timeoutMsg: "Open didn't show the pane" });
    const tabs = await $$('[data-testid="artifact-tab"]');
    expect(tabs.length).toBe(1);
    expect(await textOf(tabs[0])).toContain("Fake artifact");
  });

  // A refused call shows Failed, never Done.
  it("a refused artifact call shows as failed", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make a refused artifact");
    const failed = await byTestId("tool-outcome-failed");
    await failed.waitForExist({ timeout: 30_000, timeoutMsg: "the refused call never showed as failed" });
    expect(await browser.execute(() => document.body.innerText)).not.toMatch(/Create artifact\s*\n?\s*Done/);
  });

  // ADR-0024 §2: a multi-file artifact goes through the store and IPC with its file table, and
  // the frame links its modules, JSON and CSS (on Windows, in the artifact webview).
  it("a multi-file React artifact renders, its modules linked in the frame", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make a multi-file artifact");
    await finalAnswer(1, DONE);
    await setPane(true);
    const issues = await byTestId("artifact-issues");
    const issueText = () => browser.execute((e) => e.textContent ?? "", issues);
    await browser
      .waitUntil(async () => (await issueText()).includes("dn-files "), { timeout: 60_000 })
      .catch(async () => {
        throw new Error(`the multi-file artifact never reported; the pane's issues: ${JSON.stringify(await issueText())}`);
      });
    const text = await issueText();
    const json = text.slice(text.indexOf("dn-files ") + "dn-files ".length);
    const r = JSON.parse(json.slice(0, json.indexOf("}") + 1));
    console.log("multi-file artifact:", JSON.stringify(r));
    expect(r).toEqual({ origin: "null", charts: 1, points: 3, color: "rgb(1, 2, 3)" });
  });

  // ADR-0024 §4: an artifact that asks for storage gets window.almend over its render's port,
  // and every call goes through the app's checks in Rust (on Windows, through the artifact
  // webview's relay). A call waits for the person's answer in the pane.
  it("window.almend is there, refuses storage until the person allows it in the pane, then works", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make a storage artifact");
    await finalAnswer(1, DONE);
    await setPane(true);
    const issues = await byTestId("artifact-issues");
    const issueText = () => browser.execute((e) => e.textContent ?? "", issues);
    // Until the person answers, the page's storage calls are held (or told "awaiting_answer"):
    // nothing is stored and nothing reports "ok".
    const allow = await byTestId("artifact-permission-allow-storage");
    await allow.waitForExist({ timeout: 60_000 });
    expect(await issueText()).not.toContain('"set":"ok"');

    // The pane asks (outside the frame); Allow shows the artifact again, and storage works.
    await (await byTestId("artifact-permission-allow-storage")).click();
    await browser
      .waitUntil(async () => (await issueText()).includes('"set":"ok"'), { timeout: 60_000 })
      .catch(async () => {
        throw new Error(`storage didn't work after Allow; the pane's issues: ${JSON.stringify(await issueText())}`);
      });
    const after = await issueText();
    const j = after.slice(after.lastIndexOf("dn-bridge ") + "dn-bridge ".length);
    expect(JSON.parse(j.slice(0, j.indexOf("}") + 1))).toEqual({ almend: "object", port: "undefined", set: "ok", keys: "ok" });
  });

  // ADR-0024 §4 (#863): an artifact that asks for the model gets an answer only once the person
  // allows it, and a model-written version pauses it again until Keep. The same checks on every
  // platform; on Windows the request goes through the artifact webview's host page.
  it("window.almend.model is refused until allowed, answers, and pauses after a model-written version", async () => {
    await (await byTestId("new-chat")).click();
    await send("Make a model artifact");
    await finalAnswer(1, DONE);
    await setPane(true);
    const issues = await byTestId("artifact-issues");
    const issueText = () => browser.execute((e) => e.textContent ?? "", issues);
    const last = async () => {
      const t = await issueText();
      const at = t.lastIndexOf("dn-model ");
      if (at < 0) return null;
      const j = t.slice(at + "dn-model ".length);
      return JSON.parse(j.slice(0, j.indexOf("}") + 1));
    };
    const reports = (want, what) =>
      browser
        .waitUntil(async () => JSON.stringify(await last()) === JSON.stringify(want), { timeout: 90_000 })
        .catch(async () => {
          throw new Error(`${what}: wanted ${JSON.stringify(want)}; the pane's issues: ${JSON.stringify(await issueText())}`);
        });
    // No consent yet: the call is held, or told "awaiting_answer"; never answered by a model.
    await (await byTestId("artifact-permission-allow-model")).waitForExist({ timeout: 60_000 });
    expect(JSON.stringify(await last())).not.toContain('"ok"');
    // Allowed: the model answers (the dev fake model quotes the question back).
    await (await byTestId("artifact-permission-allow-model")).click();
    await reports({ ask: "ok", ping: true }, "after Allow");
    // A version the model wrote pauses it until the person keeps it.
    await send("Revise the model artifact");
    await finalAnswer(2, DONE);
    await setPane(true);
    await (await byTestId("artifact-permissions-changed")).waitForExist({ timeout: 30_000 });
    expect(JSON.stringify(await last())).not.toContain('"ping":true');
    await (await byTestId("artifact-permissions-keep")).click();
    await reports({ ask: "ok", ping: true }, "after Keep");
  });
});
