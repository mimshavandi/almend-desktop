// T-PRV-05: an OpenAI-compatible server (a local mock that answers like Ollama) is added
// in Settings › Models, its model reports tool calls, chat streams from it, and a tool call
// it makes (`artifact_create`) runs and opens an artifact.

import { $, $$, browser, expect } from "@wdio/globals";
import http from "node:http";
import { finalAnswer } from "./answers.mjs";

const byTestId = (id) => $(`[data-testid="${id}"]`);
const textOf = (el) => browser.execute((e) => e.textContent ?? "", el);
/** What the page shows, for failure messages. */
const onScreen = () =>
  browser.execute(() => (document.querySelector("main") ?? document.body).innerText.replace(/\s+/g, " ").slice(0, 600));

/** Streams `chunks` as OpenAI chat-completion SSE events, then `[DONE]`. */
function sse(res, chunks, finish) {
  res.writeHead(200, { "content-type": "text/event-stream" });
  const ev = (delta, finish_reason = null) =>
    `data: ${JSON.stringify({ id: "c1", object: "chat.completion.chunk", choices: [{ index: 0, delta, finish_reason }] })}\n\n`;
  let out = ev({ role: "assistant", content: "" });
  for (const c of chunks) out += ev(c);
  out += ev({}, finish);
  out += `data: ${JSON.stringify({ id: "c1", choices: [], usage: { prompt_tokens: 5, completion_tokens: 5 } })}\n\n`;
  out += "data: [DONE]\n\n";
  res.end(out);
}

/** A mock Ollama: `/v1/models`, `/api/version`, `/api/show`, `/api/ps` (the model is loaded,
 * so Almend knows its context size, ADR-0020 §2.1), streaming chat with a tool call. */
function mockServer() {
  const chats = [];
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const json = body ? JSON.parse(body) : null;
      if (req.method === "GET" && req.url === "/v1/models") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ object: "list", data: [{ id: "mock-chat", object: "model", owned_by: "library" }] }));
      } else if (req.method === "GET" && req.url === "/api/version") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ version: "0.12.0" }));
      } else if (req.method === "GET" && req.url === "/api/ps") {
        res.writeHead(200, { "content-type": "application/json" });
        // 16K, not 8K: the chat's own prompt and tool definitions already take about 3.9K of the 4K an
        // 8K model leaves (budget = size - 4096 reserved), so an 8K server refuses every chat with
        // "too long" as soon as a built-in tool is added. Real tool-calling servers report more.
        res.end(JSON.stringify({ models: [{ name: "mock-chat", model: "mock-chat", context_length: 16384 }] }));
      } else if (req.method === "POST" && req.url === "/api/show") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ capabilities: ["completion", "tools"] }));
      } else if (req.method === "POST" && req.url === "/v1/chat/completions") {
        chats.push(json);
        const last = json.messages.at(-1);
        const offered = (json.tools ?? []).map((t) => t.function?.name);
        const user = [...json.messages].reverse().find((m) => m.role === "user");
        const userText = typeof user?.content === "string" ? user.content : JSON.stringify(user?.content ?? "");
        if (last.role === "tool") {
          sse(res, [{ content: "Done. " }, { content: "The artifact is open." }], "stop");
        } else if (/artifact/i.test(userText) && offered.includes("artifact_create")) {
          const args = JSON.stringify({
            type: "html",
            title: "Mock server artifact",
            content: "<!doctype html><html><body><h1>From the mock server</h1></body></html>",
          });
          sse(
            res,
            [
              { content: "Making it. " },
              { tool_calls: [{ index: 0, id: "call_mock_1", type: "function", function: { name: "artifact_create", arguments: "" } }] },
              { tool_calls: [{ index: 0, function: { arguments: args } }] },
            ],
            "tool_calls",
          );
        } else {
          sse(res, ["Hello ", "from ", "the ", "mock ", "server."].map((content) => ({ content })), "stop");
        }
      } else {
        res.writeHead(404, { "content-type": "text/plain" });
        res.end("not found");
      }
    });
  });
  return new Promise((resolve) =>
    server.listen(0, "127.0.0.1", () => resolve({ server, chats, base: `http://127.0.0.1:${server.address().port}` })),
  );
}

async function send(text) {
  const box = await byTestId("composer-input");
  await box.waitForEnabled({ timeout: 30_000, timeoutMsg: "composer stayed disabled (no model?)" });
  await box.click();
  await box.setValue(text);
  await browser.keys("Enter");
}

describe("OpenAI-compatible server", () => {
  let mock;
  before(async () => {
    mock = await mockServer();
  });
  after(() => mock?.server.close());

  it("adds a server, chats with streaming and runs its tool calls", async () => {
    await (await byTestId("new-chat")).waitForExist({ timeout: 60_000 });

    // Settings › Models › Model servers: add the mock by address.
    const settings = await $(".sidebar-foot button");
    await settings.waitForExist({ timeout: 30_000, timeoutMsg: "no Settings button in the sidebar" });
    await settings.click();
    const models = await $('.settings-nav button[data-section="models"]');
    await models.waitForExist({ timeout: 30_000, timeoutMsg: "Settings has no Models section" });
    await models.click();
    // The tabs show once the model catalog has loaded (a keychain that never answers keeps it
    // loading): say what the page shows instead.
    const tab = await $("#models-tab-servers");
    try {
      await tab.waitForExist({ timeout: 30_000 });
    } catch {
      throw new Error(`Settings › Models has no Model servers tab. On screen: ${await onScreen()}`);
    }
    await tab.click();
    // The form opens in a dialog from "Add model server" (an empty state while there are no servers).
    const open = await byTestId("add-model-server");
    await open.waitForExist({ timeout: 30_000, timeoutMsg: "the Model servers tab has no Add model server button" });
    await open.scrollIntoView();
    await open.click();
    const url = await byTestId("server-url");
    // waitForExist, not waitForDisplayed: WebKitWebDriver's visibility check fails for
    // fields below the fold of the long Models page. Scroll it in before typing.
    await url.waitForExist({
      timeout: 30_000,
      timeoutMsg: "Settings › Models has no Model servers card (server-url field)",
    });
    await url.scrollIntoView();
    await url.setValue(mock.base);
    await (await byTestId("server-name")).setValue("Mock");
    expect(await byTestId("add-server-dialog")).toBeExisting();
    await (await byTestId("add-server")).click();
    const listed = await byTestId("remote-server");
    try {
      await listed.waitForExist({ timeout: 30_000 });
    } catch {
      // Say why (for example the error under the Address field, in the dialog).
      const dialog = await byTestId("add-server-dialog");
      const why = (await dialog.isExisting()) ? await textOf(dialog) : await onScreen();
      throw new Error(`the server was not added. On screen: ${why}`);
    }
    // Adding closes the dialog.
    await (await byTestId("add-server-dialog")).waitForExist({ reverse: true, timeout: 10_000 });
    // The models open in a dialog from the row's Models icon.
    await (await $('button[aria-label="Models of Mock"]')).click();
    const row = await $('[data-testid="server-models-dialog"] [data-testid="remote-model"][data-model="mock-chat"]');
    await row.waitForExist({ timeout: 10_000, timeoutMsg: "the server's models dialog doesn't list mock-chat" });
    // The server said "tools" in /api/show: no switch, a "Tool calls" badge.
    expect(await textOf(row)).toContain("Tool calls");
    await (await $('[data-testid="server-models-dialog"] button[aria-label="Close"]')).click();
    await (await byTestId("server-models-dialog")).waitForExist({ reverse: true, timeout: 10_000 });

    // Providers: Add provider opens the free-plan chooser in a dialog, each plan with its terms.
    await (await $("#models-tab-providers")).click();
    await (await byTestId("add-provider")).click();
    const plans = await $('[data-testid="add-provider-dialog"] [role="radiogroup"]');
    await plans.waitForExist({ timeout: 10_000, timeoutMsg: "Add provider doesn't show the free plans" });
    expect(await textOf(await byTestId("add-provider-dialog"))).toContain("Their terms");
    await (await $('[data-testid="add-provider-dialog"] button[aria-label="Close"]')).click();
    await (await byTestId("add-provider-dialog")).waitForExist({ reverse: true, timeout: 10_000 });
    await (await $("#models-tab-servers")).click();
    // The status check lists the models again: the badge says Connected.
    const server = await byTestId("remote-server");
    await browser.waitUntil(async () => (await textOf(server)).includes("Connected"), {
      timeout: 15_000,
      timeoutMsg: "the server never showed Connected",
    });

    // The server's model is chosen in the chat's own model menu (Settings has no task pickers).
    await (await byTestId("new-chat")).click();
    await (await $('button[aria-label^="Model for this chat"]')).click();
    const search = await $('input[aria-label="Search models"]');
    await search.waitForExist({ timeout: 10_000, timeoutMsg: "the chat's model menu didn't open" });
    await search.setValue("mock-chat");
    let option;
    await browser.waitUntil(
      async () => {
        for (const o of await $$('[role="menuitemradio"]')) {
          if ((await textOf(o)).includes("mock-chat")) {
            option = o;
            return true;
          }
        }
        return false;
      },
      { timeout: 10_000, timeoutMsg: "the server's model is not in the chat's model menu" },
    );
    await option.click();
    await browser.waitUntil(
      async () => (await $('button[aria-label^="Model for this chat"]').getAttribute("aria-label")).includes("mock-chat"),
      { timeout: 10_000, timeoutMsg: "the chat did not change to the server's model" },
    );

    // Chat streams from the server.
    await send("Hello there");
    await finalAnswer(1, "Hello from the mock server.");
    const first = mock.chats[0];
    expect(first.model).toBe("mock-chat");
    expect(first.stream).toBe(true);
    const offered = (first.tools ?? []).map((t) => t.function.name);
    expect(offered).toContain("artifact_create");

    // A tool call from the server runs: the artifact opens, and the result goes back.
    await send("Please make an artifact");
    await finalAnswer(1, "The artifact is open.");
    const card = await byTestId("artifact-card");
    await card.waitForExist({ timeout: 30_000, timeoutMsg: "no artifact card for the server's tool call" });
    expect(await textOf(card)).toContain("Mock server artifact");
    const followUp = mock.chats.at(-1);
    const toolMsg = followUp.messages.find((m) => m.role === "tool");
    expect(toolMsg?.tool_call_id).toBe("call_mock_1");
  });
});
