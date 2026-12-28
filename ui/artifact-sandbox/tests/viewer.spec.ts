import { expect, test, type FrameLocator } from "@playwright/test";
import { frame, openDemo, show } from "./helpers";

const small = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><text x="10" y="50" font-size="16">small</text></svg>';
// 3000 × 1500 with 14-unit text: fitting to the pane would draw the text under 10 px.
const big = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3000 1500"><text x="10" y="50" font-size="14">big</text></svg>';
// A wide diagram whose text still reads when fitted (text 40 units, scale ≈ 0.3 → 12 px).
const wide = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3000 1500"><text x="10" y="50" font-size="40">wide</text></svg>';

/** Waits until the diagram stops moving: its position is the same on two frames in a row. */
const settled = (f: FrameLocator): Promise<void> =>
  f.locator(".dn-vw-stage svg").evaluate(
    (e) =>
      new Promise<void>((done) => {
        let last = "";
        let same = 0;
        const tick = (): void => {
          const r = e.getBoundingClientRect();
          const k = `${r.x},${r.y},${r.width}`;
          same = k === last ? same + 1 : 0;
          last = k;
          if (same >= 3) done();
          else requestAnimationFrame(tick);
        };
        requestAnimationFrame(tick);
      }),
  );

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
  await settled(f);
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

test("the bar and the overview are half see-through on a big diagram, fully visible on hover and on focus", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect(f.locator(".dn-vw-mini")).toBeVisible();
  const opacity = (sel: string): Promise<number> => f.locator(sel).evaluate((e) => Number(getComputedStyle(e).opacity));
  await expect.poll(() => opacity(".dn-vw-ctl")).toBe(0.5);
  expect(await opacity(".dn-vw-mini")).toBe(0.5);
  await f.locator(".dn-vw-mini").hover();
  await expect.poll(() => opacity(".dn-vw-mini")).toBe(1);
  await page.mouse.move(2, 2);
  await expect.poll(() => opacity(".dn-vw-mini")).toBe(0.5);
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

test("a drag that starts on empty space pans", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBe(1);
  await settled(f);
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

const wideFont = (px: number): string =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3000 1500"><text x="10" y="50" font-size="${px}">t</text></svg>`;

test("the 10 px rule: text that would be just under 10 px opens at 100%, just over opens fitted", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wideFont(40));
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect.poll(() => scale(f)).toBeLessThan(1);
  const fitted = await scale(f);
  const { cw, ch } = await f.locator(".dn-vw-view").evaluate((e) => ({ cw: e.clientWidth, ch: e.clientHeight }));
  const s = Math.min((cw - 48) / 3000, (ch - 48) / 1500, 1);
  expect(Math.abs(fitted - s)).toBeLessThan(0.01);
  await show(page, { kind: "svg" }, wideFont(Math.ceil((10 / s) * 1.03)));
  await expect.poll(() => scale(f)).toBeLessThan(1);
  await show(page, { kind: "svg" }, wideFont(Math.floor((10 / s) * 0.97)));
  await expect.poll(() => scale(f)).toBe(1);
});

test("text is counted once for the viewBox and once for its groups: the boundary is at the drawn size", async ({ page }) => {
  await openDemo(page);
  // Drawn at 6000 × 3000 from a 3000 × 1500 viewBox (×2), text in a group scaled ×2: a font of f units is 4f px at 100%.
  const doc = (f: number): string =>
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 3000 1500" width="6000" height="3000"><g transform="scale(2)"><text x="1" y="9" font-size="${f}">t</text></g></svg>`;
  await show(page, { kind: "svg" }, doc(20));
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  const { cw, ch } = await f.locator(".dn-vw-view").evaluate((e) => ({ cw: e.clientWidth, ch: e.clientHeight }));
  const s = Math.min((cw - 48) / 6000, (ch - 48) / 3000, 1);
  // At the fit scale s, 4f px becomes 4fs px. Just over 10 px: fitted. Just under: 100%.
  await show(page, { kind: "svg" }, doc(Math.ceil((10 / (4 * s)) * 1.05)));
  await expect.poll(() => scale(f)).toBeLessThan(1);
  await show(page, { kind: "svg" }, doc(Math.floor((10 / (4 * s)) * 0.95)));
  await expect.poll(() => scale(f)).toBe(1);
});

test("the zoom is one eased movement: width and position pass through values between start and end", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  await settled(f);
  // The movement is read from the transition itself, paused and set to points along it, not
  // sampled on animation frames: a slow renderer (WebKit on Linux in CI) draws so few frames
  // in 150 ms that sampling can see only the start and the end.
  const r = await f.locator(".dn-vw-stage svg").evaluate(
    (e) =>
      new Promise<{ count: number; property: string; w: number[]; x: number[] } | string>((done) => {
        const stage = e.closest<HTMLElement>(".dn-vw-stage")!;
        const before = getComputedStyle(stage).transform;
        document.querySelector<HTMLButtonElement>('button[aria-label="Zoom in"]')!.click();
        const t0 = performance.now();
        const look = (): void => {
          // The viewer sets the transform in an animation frame; the transition starts when
          // the style is read after that.
          const now = getComputedStyle(stage).transform;
          const anims = stage.getAnimations();
          if (now === before && anims.length === 0) {
            if (performance.now() - t0 < 2000) requestAnimationFrame(look);
            else done("the transform never changed");
            return;
          }
          if (anims.length === 0) return done("the transform changed with no transition");
          anims.forEach((a) => a.pause());
          const a = anims[0]!;
          const end = Number(a.effect!.getComputedTiming().endTime);
          const w: number[] = [];
          const x: number[] = [];
          for (const k of [0, 0.25, 0.5, 0.75, 1]) {
            a.currentTime = end * k;
            const b = e.getBoundingClientRect();
            w.push(b.width);
            x.push(b.x);
          }
          anims.forEach((n) => n.finish());
          done({ count: anims.length, property: (a as CSSTransition).transitionProperty, w, x });
        };
        requestAnimationFrame(look);
      }),
  );
  if (typeof r === "string") throw new Error(r);
  // One transition, of the transform: scale and position move together.
  expect(r.count).toBe(1);
  expect(r.property).toBe("transform");
  const w0 = r.w[0]!;
  const w1 = r.w[r.w.length - 1]!;
  expect(w1).toBeGreaterThan(w0 * 1.2);
  // Every point along the way is between start and end, and the width grows at each one.
  for (let k = 1; k < r.w.length - 1; k++) {
    expect(r.w[k]!).toBeGreaterThan(w0 + 1);
    expect(r.w[k]!).toBeLessThan(w1 - 1);
    expect(r.w[k]!).toBeGreaterThan(r.w[k - 1]!);
  }
  // The left edge moves from where it started to where it ends and never past either.
  const lo = Math.min(r.x[0]!, r.x[r.x.length - 1]!);
  const hi = Math.max(r.x[0]!, r.x[r.x.length - 1]!);
  for (const v of r.x) {
    expect(v).toBeGreaterThanOrEqual(lo - 0.5);
    expect(v).toBeLessThanOrEqual(hi + 0.5);
  }
});

test("with reduced motion the zoom is not animated", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  await settled(f);
  const widths = await f.locator(".dn-vw-stage svg").evaluate(
    (e) =>
      new Promise<number[]>((done) => {
        const w: number[] = [];
        document.querySelector<HTMLButtonElement>('button[aria-label="Zoom in"]')!.click();
        const tick = (): void => {
          w.push(e.getBoundingClientRect().width);
          if (w.length < 12) requestAnimationFrame(tick);
          else done(w);
        };
        requestAnimationFrame(tick);
      }),
  );
  expect(new Set(widths.map((v) => Math.round(v))).size).toBe(1);
});

test("the diagram refits when the pane is resized, until the person has moved it", async ({ page }) => {
  await openDemo(page);
  await page.setViewportSize({ width: 1300, height: 900 });
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  await settled(f);
  const before = await scale(f);
  await page.setViewportSize({ width: 900, height: 900 });
  await expect.poll(() => scale(f)).toBeLessThan(before);
  await f.locator(".dn-vw-view").focus();
  await page.keyboard.press("+");
  await expect.poll(() => scale(f)).toBeGreaterThan(await scale(f) - 1);
  const zoomed = await scale(f);
  await settled(f);
  await page.setViewportSize({ width: 1300, height: 900 });
  await settled(f);
  expect(await scale(f)).toBe(zoomed);
});

test("a plain click does not stop the refit", async ({ page }) => {
  await openDemo(page);
  await page.setViewportSize({ width: 1300, height: 900 });
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  await settled(f);
  const before = await scale(f);
  const box = (await f.locator(".dn-vw-view").boundingBox())!;
  await page.mouse.click(box.x + 40, box.y + 40);
  await page.setViewportSize({ width: 900, height: 900 });
  await expect.poll(() => scale(f)).toBeLessThan(before);
});

test("the Fit, 100% and full screen buttons", async ({ page, browserName }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  const fitted = await scale(f);
  await f.getByRole("button", { name: "Actual size" }).click();
  await expect.poll(() => scale(f)).toBe(1);
  await expect(f.getByRole("button", { name: "Actual size" })).toHaveAttribute("aria-disabled", "true");
  await f.getByRole("button", { name: "Fit to pane" }).click();
  await expect.poll(() => scale(f)).toBe(fitted);
  test.skip(browserName === "webkit", "WebKit has no element fullscreen in headless runs");
  const full = f.getByRole("button", { name: "Full screen" });
  await full.click();
  await expect(f.getByRole("button", { name: "Exit full screen" })).toHaveAttribute("aria-pressed", "true");
  await f.getByRole("button", { name: "Exit full screen" }).click();
  await expect(f.getByRole("button", { name: "Full screen" })).toHaveAttribute("aria-pressed", "false");
});

test("the overview shows the part in view and a click on it moves the view", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect(f.locator(".dn-vw-mini")).toBeVisible();
  await settled(f);
  const vp0 = (await f.locator(".dn-vw-vp").boundingBox())!;
  const mini = (await f.locator(".dn-vw-mini").boundingBox())!;
  expect(vp0.x).toBeGreaterThanOrEqual(mini.x - 1);
  expect(vp0.x + vp0.width).toBeLessThanOrEqual(mini.x + mini.width + 1);
  const x0 = (await f.locator(".dn-vw-stage svg").boundingBox())!.x;
  await f.locator(".dn-vw-mini").click({ position: { x: 130, y: 80 } });
  await expect.poll(async () => (await f.locator(".dn-vw-stage svg").boundingBox())!.x).toBeLessThan(x0);
  const vp1 = (await f.locator(".dn-vw-vp").boundingBox())!;
  expect(vp1.x).toBeGreaterThan(vp0.x);
});

test("the keys work with focus on the toolbar, and a button at its limit keeps focus", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  const zin = f.getByRole("button", { name: "Zoom in" });
  await zin.focus();
  const s0 = await scale(f);
  await page.keyboard.press("-");
  await expect.poll(() => scale(f)).toBeLessThan(s0);
  await page.keyboard.press("1");
  await expect.poll(() => scale(f)).toBe(1);
  await zin.focus();
  for (let i = 0; i < 12; i++) await page.keyboard.press("Enter");
  await expect.poll(() => scale(f)).toBe(4);
  await expect(zin).toHaveAttribute("aria-disabled", "true");
  await expect(zin).toBeFocused();
});

test("the viewer is a labelled group with the diagram's title and description, and the zoom is an output", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><title>Release flow</title><desc>Draft goes to review.</desc><text x="10" y="50" font-size="16">a</text></svg>');
  const f = frame(page);
  const vw = f.locator(".dn-vw");
  await expect(vw).toHaveAttribute("role", "group");
  await expect(vw).toHaveAttribute("aria-roledescription", "diagram viewer");
  await expect(vw).toHaveAttribute("aria-label", "Release flow");
  await expect(f.locator("#dn-vw-help")).toContainText("Draft goes to review.");
  await expect(f.locator("output.dn-vw-pct")).toHaveText("100%");
});

test("a page with more than one drawing, or text around it, is kept as it is, not put in the viewer", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, `${small}${small}`);
  const f = frame(page);
  await expect(f.locator("#root > svg")).toHaveCount(2);
  await expect(f.locator(".dn-vw")).toHaveCount(0);
});

test("an svg without a viewBox whose drawing is away from the origin is not clipped", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, '<svg xmlns="http://www.w3.org/2000/svg"><circle cx="560" cy="560" r="40" fill="red"/></svg>');
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  const c = (await f.locator(".dn-vw-stage circle").boundingBox())!;
  const v = (await f.locator(".dn-vw-view").boundingBox())!;
  expect(c.x).toBeGreaterThanOrEqual(v.x);
  expect(c.x + c.width).toBeLessThanOrEqual(v.x + v.width);
  expect(c.width).toBeGreaterThan(40);
});

test("the overview holds no id twice", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "mermaid" }, "flowchart LR\n  A --> B --> C");
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage > svg")).toBeVisible({ timeout: 15_000 });
  const dup = await f.locator("body").evaluate(() => {
    const count = new Map<string, number>();
    for (const e of document.querySelectorAll("[id]")) count.set(e.id, (count.get(e.id) ?? 0) + 1);
    return [...count].filter(([, n]) => n > 1).map(([id]) => id);
  });
  expect(dup).toEqual([]);
});

test("a mermaid diagram is drawn again, in the new colours, when the system theme changes", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await openDemo(page);
  await show(page, { kind: "mermaid" }, "flowchart LR\n  A --> B");
  const f = frame(page);
  const fill = (): Promise<string> => f.locator(".dn-vw-stage > svg .node rect, .dn-vw-stage > svg .node polygon").first().evaluate((e) => getComputedStyle(e).fill);
  await expect(f.locator(".dn-vw-stage > svg")).toBeVisible({ timeout: 15_000 });
  const light = await fill();
  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(fill, { timeout: 15_000 }).not.toBe(light);
});

// The stub is a script inside the SVG: it runs before the viewer does, in the frame, on every engine.
const withScript = (js: string): string =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><script>${js}</script><text x="10" y="50" font-size="16">s</text></svg>`;

test("where full screen is not available, there is no button", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, withScript('Object.defineProperty(Document.prototype, "fullscreenEnabled", { get: function () { return false; } });'));
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage svg")).toBeVisible();
  await expect(f.getByRole("button", { name: "Full screen" })).toBeHidden();
});

test("a refused full screen request hides the button", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, withScript('Object.defineProperty(Document.prototype, "fullscreenEnabled", { get: function () { return true; } }); Element.prototype.requestFullscreen = function () { return Promise.reject(new TypeError("refused")); };'));
  const f = frame(page);
  const full = f.getByRole("button", { name: "Full screen" });
  await expect(full).toBeVisible();
  await full.click();
  await expect(full).toBeHidden();
});

test("a pinch zooms: Safari's gesture events and a trackpad pinch (Ctrl + wheel)", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, wide);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBeLessThan(0.5);
  await settled(f);
  const s0 = await scale(f);
  await f.locator(".dn-vw-view").evaluate((v) => {
    const send = (type: string, scale: number): void => {
      const e = new Event(type, { cancelable: true, bubbles: true });
      Object.assign(e, { scale, clientX: 300, clientY: 200 });
      v.dispatchEvent(e);
    };
    send("gesturestart", 1);
    send("gesturechange", 1.6);
  });
  await expect.poll(() => scale(f)).toBeGreaterThan(s0 * 1.4);
  await f.getByRole("button", { name: "Fit to pane" }).click();
  await expect.poll(() => scale(f)).toBe(s0);
  const box = (await f.locator(".dn-vw-view").boundingBox())!;
  await page.mouse.move(box.x + 200, box.y + 100);
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, -120);
  await page.keyboard.up("Control");
  await expect.poll(() => scale(f)).toBeGreaterThan(s0);
});

test("mermaid runs at securityLevel strict: click directives and HTML in labels do nothing", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "mermaid" }, 'flowchart LR\n  A["x"] --> B["<b onmouseover=alert(1)>y</b>"]\n  click A href "javascript:alert(1)"\n  click B call alert()');
  const f = frame(page);
  await expect(f.locator(".dn-vw-stage > svg")).toBeVisible({ timeout: 15_000 });
  expect(await f.locator('.dn-vw-stage a[href^="javascript"], .dn-vw-stage a[*|href^="javascript"]').count().catch(() => 0)).toBe(0);
  const html = await f.locator(".dn-vw-stage").innerHTML();
  expect(html).not.toMatch(/javascript:/i);
  expect(html).not.toMatch(/onmouseover|<b[ >]/i);
});

test("the arrow keys on a toolbar button move between the buttons and do not pan", async ({ page }) => {
  await openDemo(page);
  await show(page, { kind: "svg" }, big);
  const f = frame(page);
  await expect.poll(() => scale(f)).toBe(1);
  await settled(f);
  const x = async (): Promise<number> => (await f.locator(".dn-vw-stage svg").boundingBox())!.x;
  const before = await x();
  await f.getByRole("button", { name: "Zoom out" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(f.getByRole("button", { name: "Zoom in" })).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(f.getByRole("button", { name: "Zoom out" })).toBeFocused();
  await page.keyboard.press("ArrowDown");
  expect(await x()).toBe(before);
});
