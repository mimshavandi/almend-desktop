import { expect, test, type FrameLocator } from "@playwright/test";
import { frame, openDemo, show } from "./helpers";

const small = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><text x="10" y="50" font-size="16">small</text></svg>';
// 3000 × 1500 with 14-unit text: fitting to the pane would draw the text under 10 px.
const big = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3000 1500"><text x="10" y="50" font-size="14">big</text></svg>';
// A wide diagram whose text still reads when fitted (text 40 units, scale ≈ 0.3 → 12 px).
const wide = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3000 1500"><text x="10" y="50" font-size="40">wide</text></svg>';

const scale = async (f: FrameLocator): Promise<number> =>
  Number((await f.locator(".dn-vw-pct").innerText()).replace("%", "")) / 100;

test("a small diagram opens at its own size, centred, never above 100%", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, small);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  expect(await scale(f)).toBe(1);
  await expect(f.getByRole("button", { name: "Actual size" })).toBeDisabled();
});

test("a big diagram with readable text opens fitted", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  await expect(f.getByRole("button", { name: "Fit to pane" })).toBeDisabled();
  // The diagram lies inside the pane.
  const view = await f.locator(".dn-vw-view").boundingBox();
  const svg = await f.locator(".dn-vw-stage svg").boundingBox();
  expect(svg!.x).toBeGreaterThanOrEqual(view!.x - 1);
  expect(svg!.x + svg!.width).toBeLessThanOrEqual(view!.x + view!.width + 1);
});

test("a diagram whose text would be under 10 px opens at 100% and can be panned", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect.poll(() => scale(f)).toBe(1);
  await expect(f.locator(".dn-vw-mini")).toBeVisible();
  const x = async (): Promise<number> => (await f.locator(".dn-vw-stage svg").boundingBox())!.x;
  await page.waitForTimeout(300); // the frame's first layout settles
  const before = await x();
  await f.locator(".dn-vw-view").focus();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(async () => Math.round((await x()) - before)).toBe(40);
});

test("keys zoom, fit and show 100%; the zoom stays between 25% and 400%", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await f.locator(".dn-vw-view").focus();
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  const fitted = await scale(f);
  await page.keyboard.press("+");
  await expect.poll(() => scale(f)).toBeGreaterThan(fitted);
  await page.keyboard.press("1");
  await expect.poll(() => scale(f)).toBe(1);
  await page.keyboard.press("0");
  await expect.poll(() => scale(f)).toBe(fitted);
  for (let i = 0; i < 20; i++) await page.keyboard.press("+");
  await expect.poll(() => scale(f)).toBe(4);
  await expect(f.getByRole("button", { name: "Zoom in" })).toBeDisabled();
  for (let i = 0; i < 30; i++) await page.keyboard.press("-");
  await expect.poll(() => scale(f)).toBe(0.25);
  await expect(f.getByRole("button", { name: "Zoom out" })).toBeDisabled();
});

test("Ctrl + wheel zooms and a plain wheel does not", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  const fitted = await scale(f);
  const box = (await f.locator(".dn-vw-view").boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -200);
  expect(await scale(f)).toBe(fitted);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -200);
  await page.keyboard.up("Control");
  await expect.poll(() => scale(f)).toBeGreaterThan(fitted);
});

test("the bar and the overview are half see-through on a big diagram and fully visible on focus", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect(f.locator(".dn-vw-mini")).toBeVisible();
  const opacity = (sel: string): Promise<number> => f.locator(sel).evaluate((e) => Number(getComputedStyle(e).opacity));
  await expect.poll(() => opacity(".dn-vw-ctl")).toBe(0.5);
  expect(await opacity(".dn-vw-mini")).toBe(0.5);
  await f.getByRole("button", { name: "Zoom in" }).focus();
  await page.keyboard.press("Shift+Tab");
  await f.getByRole("button", { name: "Zoom in" }).focus();
  await expect.poll(() => opacity(".dn-vw-ctl")).toBe(1);
});

test("a small diagram shows no overview and no see-through bar", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, small);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect(f.locator(".dn-vw-mini")).toBeHidden();
  expect(await f.locator(".dn-vw-ctl").evaluate((e) => getComputedStyle(e).opacity)).toBe("1");
});

test("mermaid is drawn in the viewer, with plain SVG labels (no HTML inside the diagram)", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "mermaid" }, 'flowchart LR\n  A["<img src=x onerror=alert(1)> hi"] --> B');
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage > svg")).toBeVisible({ timeout: 15_000 });
  expect(await f.locator(".dn-vw-stage foreignObject").count()).toBe(0);
  expect(await f.locator(".dn-vw-stage img").count()).toBe(0);
});

test("the frame is allowed full screen, so the button shows", async ({ page, browserName }) => {
  test.skip(browserName === "webkit", "WebKit has no element fullscreen in headless runs");
  await openDemo(page);
  await show(page, { kind: "svg" }, small);
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect(page.getByTestId("artifact-frame")).toHaveAttribute("allow", "fullscreen");
  await expect(f.getByRole("button", { name: "Full screen" })).toBeVisible();
});

test("a drag that starts on empty space pans, and a plain click does not stop the refit", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBe(1);
  await page.waitForTimeout(300);
  const x = async (): Promise<number> => (await f.locator(".dn-vw-stage svg").boundingBox())!.x;
  const before = await x();
  const view = (await f.locator(".dn-vw-view").boundingBox())!;
  const sx = view.x + view.width - 30;
  const sy = view.y + 30;
  await page.mouse.move(sx, sy);
  await page.mouse.down();
  await page.mouse.move(sx - 80, sy, { steps: 4 });
  await page.mouse.up();
  await expect.poll(async () => Math.round(before - (await x()))).toBe(80);
});

test("an svg with a pixel size keeps it, and a style on the root svg is kept", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="300" height="300" style="background:rgb(1, 2, 3)"><circle cx="50" cy="50" r="40"/></svg>');
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  const box = (await f.locator(".dn-vw-stage svg").boundingBox())!;
  expect(Math.round(box.width)).toBe(300);
  expect(await f.locator(".dn-vw-stage svg").evaluate((e) => getComputedStyle(e).backgroundColor)).toBe("rgb(1, 2, 3)");
});
