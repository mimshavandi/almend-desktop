import { expect, test } from "@playwright/test";
import { frame, openDemo, show } from "./helpers";

// A page that listens for keys on `window`, as a model-written game does. After one click into
// the frame, plain arrow keys, Space and letters must reach it: the host forwards only Escape
// and Ctrl/⌘ combinations and takes nothing else.
test("plain arrow keys reach the artifact after a click into it", async ({ page }) => {
  await openDemo(page);
  await show(
    page,
    { kind: "html" },
    `<body style="height:300px"><p id="log"></p><script>
      const log = document.getElementById("log");
      window.addEventListener("keydown", (e) => { log.textContent += e.key + ","; });
    </script></body>`,
  );
  const f = frame(page);
  await expect(f.locator("#log")).toBeAttached();
  await f.locator("body").click();
  for (const k of ["ArrowRight", "ArrowLeft", "ArrowUp", "ArrowDown", "Space", "a"]) await page.keyboard.press(k);
  await expect(f.locator("#log")).toHaveText("ArrowRight,ArrowLeft,ArrowUp,ArrowDown, ,a,");
});

// The frame says once that the page listens for keys, so the pane can tell the person to click
// the page; a page without a key listener says nothing.
async function frameMessages(page: import("@playwright/test").Page): Promise<void> {
  await page.evaluate(() => {
    const seen: string[] = [];
    (window as unknown as Record<string, unknown>)["__frameTypes"] = seen;
    window.addEventListener("message", (e) => {
      const d = e.data as { channel?: string; type?: string } | null;
      if (d && d.channel === "dn-artifact" && typeof d.type === "string") seen.push(d.type);
    });
  });
}
const types = (page: import("@playwright/test").Page): Promise<string[]> =>
  page.evaluate(() => [...((window as unknown as Record<string, string[]>)["__frameTypes"] ?? [])]);

test("a page that listens for keys tells the host once", async ({ page }) => {
  await openDemo(page);
  await frameMessages(page);
  await show(
    page,
    { kind: "html" },
    `<body><p id="x">x</p><script>
      window.addEventListener("keydown", () => {});
      document.addEventListener("keyup", () => {});
    </script></body>`,
  );
  await expect(frame(page).locator("#x")).toBeAttached();
  await expect.poll(async () => (await types(page)).includes("keys")).toBe(true);
  expect((await types(page)).filter((t) => t === "keys")).toHaveLength(1);
});

test("a page with no key listener says nothing about keys", async ({ page }) => {
  await openDemo(page);
  await frameMessages(page);
  await show(page, { kind: "html" }, `<body><p id="x">x</p><button onclick="1">b</button></body>`);
  await expect(frame(page).locator("#x")).toBeAttached();
  await expect.poll(async () => (await types(page)).includes("ready")).toBe(true);
  expect(await types(page)).not.toContain("keys");
});
