// window.almend (ADR-0024 §4): the frame gets a MessagePort with its content, once, and its
// requests reach the host's session for that render only. The demo host stands in for the
// desktop app's Rust checks (apps/desktop/src/artifact_bridge.rs).
import { expect, test, type Page } from "@playwright/test";
import { parseBridgeRequest } from "../src/protocol";
import { openDemo, show } from "./helpers";

async function probes(page: Page, count: number): Promise<Record<string, string>> {
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __probes?: unknown[] }).__probes?.length ?? 0), { timeout: 10_000 })
    .toBeGreaterThanOrEqual(count);
  const all = (await page.evaluate(() => (window as unknown as { __probes: unknown[] }).__probes)) as [string, string][];
  return Object.fromEntries(all);
}

test.beforeEach(async ({ page }) => {
  await openDemo(page);
  await page.evaluate(() => {
    const w = window as unknown as { __probes: unknown[] };
    w.__probes = [];
    window.addEventListener("message", (e) => {
      const d = e.data as { probe?: unknown } | null;
      if (d && typeof d === "object" && "probe" in d) w.__probes.push(d.probe);
    });
  });
});

const run = (steps: Record<string, string>): string =>
  `<script>(async () => {${Object.entries(steps)
    .map(
      ([name, code]) =>
        `{ let r; try { r = "ok:" + JSON.stringify(await (async () => { ${code} })()); } catch (e) { r = "err:" + (e && e.code ? e.code : String(e)); } parent.postMessage({ probe: [${JSON.stringify(name)}, r] }, "*"); }`,
    )
    .join("\n")}})();</script>`;

test("every call is refused until the host allows it", async ({ page }) => {
  await show(page, { kind: "html" }, run({ set: `return window.almend.storage.set("k", "v");`, keys: `return window.almend.storage.keys();` }));
  const r = await probes(page, 2);
  expect(r).toEqual({ set: "err:not_allowed", keys: "err:not_allowed" });
});

test("with the host's allow, storage round-trips as data", async ({ page }) => {
  await page.evaluate(() => {
    window.dnDemo.bridge.state.allow = true;
  });
  await show(
    page,
    { kind: "html" },
    run({
      set: `return window.almend.storage.set("habits", JSON.stringify([1, 2]));`,
      get: `return window.almend.storage.get("habits");`,
      keys: `return window.almend.storage.keys();`,
      missing: `return window.almend.storage.get("nope");`,
      del: `return window.almend.storage.delete("habits");`,
      notText: `return window.almend.storage.set("k", 1);`,
      frozen: `window.almend.storage.get = () => "forged"; return window.almend.storage.get("k");`,
    }),
  );
  const r = await probes(page, 7);
  expect(r["set"]).toBe("ok:null");
  expect(r["get"]).toBe(`ok:${JSON.stringify("[1,2]")}`);
  expect(r["keys"]).toBe('ok:["habits"]');
  expect(r["missing"]).toBe("ok:null");
  expect(r["del"]).toBe("ok:true");
  expect(r["notText"]).toMatch(/^err:TypeError/);
  expect(r["frozen"]).toBe("ok:null");
});

test("model.complete sends turns and gets text back as data, refused until allowed", async ({ page }) => {
  const ask = `return window.almend.model.complete([{ role: "user", content: "hi" }], { max_tokens: 8 });`;
  await show(page, { kind: "html" }, run({ before: ask }));
  expect((await probes(page, 1))["before"]).toBe("err:not_allowed");
  await page.evaluate(() => {
    window.dnDemo.bridge.state.allow = true;
  });
  await show(
    page,
    { kind: "html" },
    run({
      ok: ask,
      notAList: `return window.almend.model.complete("hi");`,
      notText: `return window.almend.model.complete([{ role: "user", content: 1 }]);`,
      frozen: `window.almend.model.complete = () => "forged"; return typeof window.almend.model.complete;`,
    }),
  );
  const r = await probes(page, 5);
  expect(r["ok"]).toBe('ok:{"text":"echo: hi"}');
  expect(r["notAList"]).toMatch(/^err:TypeError/);
  expect(r["notText"]).toMatch(/^err:TypeError/);
  expect(r["frozen"]).toBe('ok:"function"');
});

test("files.open gives name and bytes, files.save sends bytes and a name", async ({ page }) => {
  await page.evaluate(() => {
    window.dnDemo.bridge.state.allow = true;
  });
  await show(
    page,
    { kind: "html" },
    run({
      open: `const f = await window.almend.files.open(); return f.name + ":" + (f.bytes instanceof Uint8Array) + ":" + new TextDecoder().decode(f.bytes);`,
      saved: `return JSON.stringify(await window.almend.files.save("ok.txt", "hello"));`,
      saveBytes: `return JSON.stringify(await window.almend.files.save("ok.txt", new Uint8Array([1, 2, 3])));`,
      notBytes: `return window.almend.files.save("ok.txt", 5);`,
      noName: `return window.almend.files.save(1, "x");`,
    }),
  );
  const r = await probes(page, 5);
  expect(r["open"]).toBe('ok:"a.txt:true:hi"');
  expect(r["saved"]).toBe('ok:"{\\"saved\\":true}"');
  expect(r["saveBytes"]).toBe('ok:"{\\"saved\\":true}"');
  expect(r["notBytes"]).toMatch(/^err:TypeError/);
  expect(r["noName"]).toMatch(/^err:TypeError/);
});

test("each render has its own session, and a new render ends the one before", async ({ page }) => {
  await show(page, { kind: "html" }, "<p>one</p>");
  await show(page, { kind: "html" }, "<p>two</p>");
  const state = await page.evaluate(() => ({ count: window.dnDemo.bridge.state.sessions, open: [...window.dnDemo.bridge.state.open] }));
  expect(state.count).toBe(2);
  expect(state.open).toEqual([2]);
});

test("a frame that navigates itself gets no port, so its window.almend is refused", async ({ page }) => {
  // The frame reloads its shell; the shell asks for content again and gets none (and no port).
  await show(page, { kind: "html" }, `<script>setTimeout(() => { location.reload(); }, 50);</script>`);
  await page.waitForTimeout(1500);
  const log = await page.evaluate(() => window.dnDemo.bridge.log.length);
  expect(log).toBe(0);
});

test("the port's requests are checked for shape and size before the host sees them", () => {
  expect(parseBridgeRequest({ id: 1, method: "storage.keys", params: {} })).toEqual({ id: 1, method: "storage.keys", params: {} });
  for (const bad of [
    null,
    "x",
    { id: "1", method: "m", params: {} },
    { id: 1.5, method: "m", params: {} },
    { id: 1, method: 2, params: {} },
    { id: 1, method: "m".repeat(65), params: {} },
    { id: 1, method: "m", params: [] },
    { id: 1, method: "m", params: null },
    { id: 1, method: "m", params: { v: "x".repeat(5 * 1024 * 1024 + 9000) } },
  ]) {
    expect(parseBridgeRequest(bad), JSON.stringify(bad)?.slice(0, 60)).toBeNull();
  }
});
