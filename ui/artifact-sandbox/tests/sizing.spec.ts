// A frame that fills the pane (ArtifactView `fill`): a page sized to the viewport has the pane's
// height, nothing scrolls twice, and a tall page scrolls inside the frame.
import { expect, test, type Page } from "@playwright/test";
import { frame, show } from "./helpers";

const FULL = `<!doctype html><html><head><style>
  html, body { height: 100vh; margin: 0; }
  body { display: grid; place-items: center; background: #223; color: #eee; }
</style></head><body><canvas id="c" width="200" height="120"></canvas></body></html>`;
const FULL_MIN = `<!doctype html><html><head><style>body{min-height:100vh;display:flex;align-items:center;justify-content:center}</style></head><body><p>centered</p></body></html>`;
const CANVAS = `<!doctype html><html><body><canvas style="display:block;width:100%;height:100vh;background:#123"></canvas></body></html>`;
const SHORT = `<!doctype html><html><body><h1>Short</h1><p>Two lines.</p></body></html>`;
const TALL = `<!doctype html><html><body style="margin:0"><div style="height:2400px;background:linear-gradient(#123,#456)">tall</div></body></html>`;

async function open(page: Page, html: string): Promise<{ frameHeight: number; inner: number[] }> {
  await page.goto("/demo/index.html?fill");
  await expect(page.getByTestId("op-create")).toBeVisible();
  await show(page, { kind: "html" }, html);
  await expect(frame(page).locator("body > *").first()).toBeAttached();
  await page.waitForTimeout(1500);
  const frameHeight = await page.locator('[data-testid="artifact-frame"]').evaluate((e) => e.getBoundingClientRect().height);
  const inner = await frame(page).locator("html").evaluate((e) => [e.scrollHeight, e.clientHeight]);
  return { frameHeight, inner };
}

for (const width of [420, 1000]) {
  test.describe(`at ${width}px wide`, () => {
    test.use({ viewport: { width, height: 800 } });
    for (const [name, html] of [["height:100vh", FULL], ["min-height:100vh", FULL_MIN], ["a canvas at 100vh", CANVAS]] as const) {
      test(`a ${name} page has the pane's height and does not scroll`, async ({ page }) => {
        const { frameHeight, inner } = await open(page, html);
        expect(frameHeight).toBeGreaterThan(300);
        expect(frameHeight).toBeLessThanOrEqual(600);
        // The page's own content fits its viewport (a canvas at 100vh inside the base padding may
        // exceed it by that padding, never by more).
        expect(inner[0]! - inner[1]!).toBeLessThanOrEqual(40);
      });
    }
    test("a short page keeps the pane's height too", async ({ page }) => {
      const { frameHeight } = await open(page, SHORT);
      expect(frameHeight).toBeGreaterThan(300);
      expect(frameHeight).toBeLessThanOrEqual(600);
    });
    test("a tall page scrolls inside the frame, which keeps the pane's height", async ({ page }) => {
      const { frameHeight, inner } = await open(page, TALL);
      expect(frameHeight).toBeLessThanOrEqual(600);
      expect(inner[0]).toBeGreaterThan(inner[1]! + 1000);
    });
  });
}
