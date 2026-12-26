// Waiting for a chat answer (shared by the specs; not a spec itself).
//
// A turn that calls a tool makes more than one assistant message: the step that calls the
// tool ("Making it.", complete once its step ends) and the answer after the tool result. So
// "the Nth assistant message is complete" can match a step and race the final answer. Wait
// for the answer by what it says instead.

import { $$, browser } from "@wdio/globals";

const textOf = (el) => browser.execute((e) => e.textContent ?? "", el);

/**
 * Waits until `n` complete assistant answers contain `expected`, and returns the text of
 * the `n`th. Fails after `timeout` ms with what the last complete answer said, and what a failed answer
 * said (a request that does not fit the model's context ends as a failed answer, not an empty one).
 */
export async function finalAnswer(n, expected, timeout = 60_000) {
  let found = [];
  let last = "";
  let failed = "";
  await browser
    .waitUntil(
      async () => {
        found = [];
        const list = await $$('[data-testid="message-assistant"]');
        for (const m of list) {
          const status = await m.getAttribute("data-status");
          if (status === "error") failed = await textOf(m);
          if (status !== "complete") continue;
          const text = await textOf(m);
          last = text;
          if (text.includes(expected)) found.push(text);
        }
        return found.length >= n;
      },
      { timeout, interval: 250 },
    )
    .catch(() => {
      throw new Error(
        `answer ${n} with "${expected}" never completed; the last complete answer said: ${JSON.stringify(last.slice(0, 300))}` +
          (failed ? `; an answer failed with: ${JSON.stringify(failed.slice(0, 300))}` : ""),
      );
    });
  return found[n - 1];
}
