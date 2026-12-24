// #1537: a reply with a code line, a table and a link wider than the chat column must not
// make the message list scroll sideways. Only the code block and the table scroll, each in its
// own box. Checked with the artifact pane open, at 1280 and at 1024 CSS pixels wide.
// Runs against the dev fake model, whose "wide reply" is a 300-character code line, a table of
// twelve columns and a long link (apps/desktop/src/fake.rs).

import { $, $$, browser, expect } from "@wdio/globals";
import { finalAnswer } from "./answers.mjs";

const DONE = "Done. The artifact is open next to the chat.";
const END = "The end of the wide reply.";
const WIDE = 1280;
const SLACK = 4;

/** WebdriverIO's `expect` takes no message, so a failed check says what it was about here. */
function check(condition, message) {
  if (!condition) throw new Error(message);
}

const byTestId = (id) => $(`[data-testid="${id}"]`);

async function send(text) {
  const box = await byTestId("composer-input");
  await box.waitForEnabled({ timeout: 30_000, timeoutMsg: "composer stayed disabled (no model?)" });
  await box.click();
  await box.setValue(text);
  await browser.keys("Enter");
}

/**
 * Sizes the window until the page is at least `min` CSS pixels wide (never narrower: below
 * 1024 the artifact pane overlays the chat and the check would be about another layout). The
 * window frame can make the page a few pixels narrower than the window, so the window grows
 * a little at a time.
 */
async function resizeTo(width, min = width) {
  let last = 0;
  for (const extra of [0, 8, 16, 32, 64]) {
    await browser.setWindowSize(width + extra, 820);
    await browser.waitUntil(
      async () => {
        last = await browser.execute(() => window.innerWidth);
        return last >= min;
      },
      { timeout: 3_000, interval: 100 },
    ).catch(() => {});
    if (last >= min) return last;
  }
  throw new Error(`asked for ${width}px (at least ${min}); the page is ${last}px wide`);
}

/** What the message list and the wide parts of the last answer measure, in CSS pixels. */
function measure() {
  return browser.execute(() => {
    const list = document.querySelector('[data-testid="messages"]');
    const answers = document.querySelectorAll('[data-testid="message-assistant"]');
    const answer = answers[answers.length - 1];
    const box = (el) =>
      el === null ? null : { scrollWidth: el.scrollWidth, clientWidth: el.clientWidth, right: el.getBoundingClientRect().right };
    return {
      list: box(list),
      code: box(answer.querySelector("pre.code")),
      table: box(answer.querySelector(".md-table")),
      link: box(answer.querySelector("a")),
      pane: document.querySelector('[data-testid="artifact-pane"]') !== null,
      // "fixed" is the narrow layout, where the pane covers the chat.
      paneLayout: (() => {
        const pane = document.querySelector('[data-testid="artifact-pane"]');
        return pane === null ? null : getComputedStyle(pane.closest(".artifacts") ?? pane).position;
      })(),
    };
  });
}

describe("a wide reply (#1537)", () => {
  // The suite holds the window at 1280 (wdio.conf.mjs allows 100px less for a window frame).
  after(async () => resizeTo(WIDE, WIDE - 100));

  it("keeps the message list from scrolling sideways, with the artifact pane open", async () => {
    await (await byTestId("new-chat")).waitForExist({ timeout: 60_000 });
    await (await byTestId("new-chat")).click();
    await send("Make an HTML artifact");
    await finalAnswer(1, DONE);
    await (await byTestId("artifact-card")).waitForExist({ timeout: 30_000, timeoutMsg: "no artifact card in the answer" });
    await send("Give me a wide reply");
    await finalAnswer(1, END);
    expect((await $$('[data-testid="message-assistant"]')).length).toBeGreaterThan(1);

    for (const [width, min] of [[WIDE, WIDE - 100], [1024, 1024]]) {
      const inner = await resizeTo(width, min);
      const m = await measure();
      const at = `at ${inner}px: ${JSON.stringify(m)}`;
      for (const part of ["list", "code", "table", "link"]) {
        check(m[part] !== null, `no ${part} in the last answer (is it the wide reply?) ${at}`);
      }
      check(m.pane, `the artifact pane is not open ${at}`);
      check(m.paneLayout !== "fixed", `the pane covers the chat instead of sitting next to it ${at}`);
      // The message list does not scroll sideways.
      check(m.list.scrollWidth <= m.list.clientWidth, `the message list scrolls sideways ${at}`);
      // The code block and the table are each wider inside than they are shown, and stay in the list.
      check(m.code.scrollWidth > m.code.clientWidth, `the code block does not scroll ${at}`);
      check(m.code.right <= m.list.right + SLACK, `the code block leaves the list ${at}`);
      check(m.table.scrollWidth > m.table.clientWidth, `the table does not scroll ${at}`);
      check(m.table.right <= m.list.right + SLACK, `the table leaves the list ${at}`);
      // The long link wraps inside the answer.
      check(m.link.right <= m.list.right + SLACK, `the link leaves the list ${at}`);
    }
  });
});
