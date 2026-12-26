import { expect, test } from "@playwright/test";
import { frame, openDemo, show } from "./helpers";

// Markdown is drawn on the same light paper page as a typed document, also when the system is dark.
test("markdown is a light paper page in a dark system", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await openDemo(page);
  await show(page, { kind: "markdown" }, "# Title\n\nText with a [link](https://example.com).\n\n- one\n- two\n");
  const f = frame(page);
  await expect(f.locator("article h1")).toHaveText("Title");
  const [page_bg, card_bg, h1_size] = await f.locator("article").evaluate((el) => [
    getComputedStyle(document.body).backgroundColor,
    getComputedStyle(el).backgroundColor,
    getComputedStyle(el.querySelector("h1")!).fontSize,
  ]);
  const light = (c: string): boolean => (c.match(/\d+/g) ?? []).slice(0, 3).every((n) => Number(n) > 200);
  expect(light(page_bg)).toBe(true);
  expect(light(card_bg)).toBe(true);
  expect(Number.parseFloat(h1_size!)).toBeGreaterThan(20);
});
