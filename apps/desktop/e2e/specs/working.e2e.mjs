// What the chat shows while an answer hasn't started (the fake model loads for ALMEND_FAKE_LOAD_MS
// before each answer, and "take your time" holds its first word back), that an answer that goes
// quiet after it began says so ("go quiet", #1541), and that a retry after a
// stream that died starts at once and leaves the chat free. Runs against the dev fake model.

import { $, $$, browser, expect } from "@wdio/globals";

const byTestId = (id) => $(`[data-testid="${id}"]`);
const allByTestId = (id) => $$(`[data-testid="${id}"]`);
const textOf = (el) => browser.execute((e) => e.textContent ?? "", el);

async function send(text) {
  const box = await byTestId("composer-input");
  await box.waitForEnabled({ timeout: 30_000, timeoutMsg: "composer stayed disabled (no model?)" });
  await box.click();
  await box.setValue(text);
  await browser.keys("Enter");
}

async function lastAssistant() {
  const list = await allByTestId("message-assistant");
  return list.at(-1);
}

async function stage() {
  const row = await byTestId("run-progress");
  return (await row.isExisting()) ? row.getAttribute("data-stage") : null;
}

// The loading state lasts as long as the fake's load delay (ALMEND_FAKE_LOAD_MS), and a slow
// driver can poll right past it. Watch from inside the page instead: an observer notes the
// moment a row is in that stage, however long the driver takes to ask.
async function watchStage(name) {
  await browser.execute((n) => {
    const seen = (window.__stagesSeen ??= {});
    seen[n] = false;
    const check = () => {
      if (document.querySelector(`[data-testid="run-progress"][data-stage="${n}"]`)) seen[n] = true;
    };
    new MutationObserver(check).observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["data-stage"],
    });
  }, name);
}

async function sawStage(name) {
  return browser.execute((n) => window.__stagesSeen?.[n] === true, name);
}

async function waitForStatus(status, timeout = 60_000) {
  await browser.waitUntil(async () => (await (await lastAssistant())?.getAttribute("data-status")) === status, {
    timeout,
    timeoutMsg: `the answer never became ${status}`,
  });
}

describe("what the chat shows before an answer starts", () => {
  it("shows the turn at once, says Loading then Thinking, and Stop is the message box's", async () => {
    await (await byTestId("new-chat")).waitForExist({ timeout: 60_000 });
    await (await byTestId("new-chat")).click();
    await send("Hello, take your time");
    // The user's message and the answer's row are there before the model is, and the message
    // box already offers Stop; the row has none of its own.
    await browser.waitUntil(async () => (await allByTestId("message-user")).length === 1, { timeout: 5_000 });
    await browser.waitUntil(async () => (await stage()) === "loading", {
      timeout: 5_000,
      timeoutMsg: "the row never said the model is loading",
    });
    expect(await textOf(await byTestId("run-progress"))).toContain("Loading");
    await (await byTestId("stop-button")).waitForExist({ timeout: 2_000 });
    expect(await (await byTestId("run-stop")).isExisting()).toBe(false);
    // Loaded; the first word is held back for seconds: Thinking, with the time so far.
    await browser.waitUntil(async () => (await stage()) === "waiting", {
      timeout: 10_000,
      timeoutMsg: "the row never moved on to Thinking",
    });
    expect(await textOf(await byTestId("run-progress"))).toContain("Thinking…");
    expect(await textOf(await byTestId("run-progress"))).toContain("so far");
    await waitForStatus("complete");
  });

  it("an answer that has started and then goes quiet says what is happening (#1541)", async () => {
    // The fake says a few words, then sends nothing for 8 seconds, as a model does while it writes a long tool call.
    await send("Please go quiet");
    const note = await byTestId("stream-note");
    await note.waitForExist({ timeout: 15_000, timeoutMsg: "the answer that went quiet showed nothing about it" });
    expect(await note.getAttribute("data-stage")).toBe("quiet");
    expect(await textOf(note)).toContain("Waiting for the model…");
    expect(await textOf(note)).toContain("Nothing new for");
    // The words that did arrive are still there, and the answer finishes; the note goes.
    expect(await textOf(await lastAssistant())).toContain("Dev fake model");
    await waitForStatus("complete");
    await browser.waitUntil(async () => !(await (await byTestId("stream-note")).isExisting()), {
      timeout: 10_000,
      timeoutMsg: "the note stayed after the answer finished",
    });
  });

  it("a retry after a stream that died starts at once and leaves the chat free", async () => {
    await send("Please drop the stream");
    await waitForStatus("error");
    const before = (await allByTestId("message-assistant")).length;
    // Retry: the new answer's row is there at once (it shows Loading), not nothing.
    await watchStage("loading");
    await (await $("button=Retry")).click();
    try {
      await browser.waitUntil(async () => await sawStage("loading"), {
        timeout: 10_000,
        interval: 100,
      });
    } catch (e) {
      // Say what the screen showed instead, so a failure here can be read from the log.
      const shown = await browser.execute(() => {
        const rows = [...document.querySelectorAll('[data-testid="message-assistant"]')];
        const alerts = [...document.querySelectorAll('[role="alert"], .dn-inline-message')];
        return {
          rows: rows.map((r) => `${r.getAttribute("data-status")}: ${(r.textContent ?? "").slice(0, 120)}`),
          alerts: alerts.map((a) => (a.textContent ?? "").slice(0, 160)),
        };
      });
      throw new Error(`the retry showed nothing while the model loaded: ${JSON.stringify(shown)}`, { cause: e });
    }
    expect((await allByTestId("message-assistant")).length).toBe(before);
    // The fake drops this stream again; the chat is free afterwards, never "already streaming".
    await waitForStatus("error");
    await send("Hello again");
    await waitForStatus("complete");
    expect(await textOf(await lastAssistant())).toContain("Hello again");
  });
});
