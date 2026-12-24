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

const byTestId = (id) => $(`[data-testid="${id}"]`);

async function send(text) {
  const box = await byTestId("composer-input");
  await box.waitForEnabled({ timeout: 30_000, timeoutMsg: "composer stayed disabled (no model?)" });
  await box.click();
  await box.setValue(text);
  await browser.keys("Enter");
}

/** Sizes the window and waits until the page is that wide. */
async function resizeTo(width) {
  await browser.setWindowSize(width, 820);
  let last = 0;
  await browser.waitUntil(
    async () => {
      last = await browser.execute(() => window.innerWidth);
      return Math.abs(last - width) <= SLACK;
    },
    { timeout: 10_000, interval: 100, timeoutMsg: `asked for ${width}px; the page is ${last}px wide` },
  );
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
    };
  });
}

describe("a wide reply (#1537)", () => {
  after(async () => resizeTo(WIDE));

  it("keeps the message list from scrolling sideways, with the artifact pane open", async () => {
    await (await byTestId("new-chat")).waitForExist({ timeout: 60_000 });
    await (await byTestId("new-chat")).click();
    await send("Make an HTML artifact");
    await finalAnswer(1, DONE);
    await (await byTestId("artifact-card")).waitForExist({ timeout: 30_000, timeoutMsg: "no artifact card in the answer" });
    await send("Give me a wide reply");
    await finalAnswer(1, END);
    expect((await $$('[data-testid="message-assistant"]')).length).toBeGreaterThan(1);

    for (const width of [WIDE, 1024]) {
      await resizeTo(width);
      const m = await measure();
      const at = `at ${width}px: ${JSON.stringify(m)}`;
      expect(m.pane, `the artifact pane is open ${at}`).toBe(true);
      // The message list does not scroll sideways.
      expect(m.list.scrollWidth, `the message list scrolls sideways ${at}`).toBeLessThanOrEqual(m.list.clientWidth);
      // The code block and the table are each wider inside than they are shown, and stay in the list.
      expect(m.code.scrollWidth, `the code block does not scroll ${at}`).toBeGreaterThan(m.code.clientWidth);
      expect(m.code.right, `the code block leaves the list ${at}`).toBeLessThanOrEqual(m.list.right + SLACK);
      expect(m.table.scrollWidth, `the table does not scroll ${at}`).toBeGreaterThan(m.table.clientWidth);
      expect(m.table.right, `the table leaves the list ${at}`).toBeLessThanOrEqual(m.list.right + SLACK);
      // The long link wraps inside the answer.
      expect(m.link.right, `the link leaves the list ${at}`).toBeLessThanOrEqual(m.list.right + SLACK);
    }
  });
});
