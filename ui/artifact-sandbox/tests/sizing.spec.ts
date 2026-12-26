// A frame that fills the pane : a page sized to the viewport has the pane's
// height, nothing scrolls twice, and a tall page scrolls inside the frame.
import { expect, test, type Page } from "@playwright/test";
import { frame, show } from "./helpers";

const FULL = `<!doctype html><html><head><style>
  html, body { height: 100vh; margin: 0; }
  body { display: grid; place-items: center; background: #223; color: #eee; }
</style></head><body><canvas id="c" width="200" height="120"></canvas></body></html>`;
const FULL_MIN = `<!doctype html><html><head><style>body{min-height:100vh;display:flex;align-items:center;justify-content:center}</style></head><body><p>centered</p></body></html>`;
// Follows the guide's rule for a page that fills the window (artifact-design).
const CANVAS = `<!doctype html><html><head><style>html,body{margin:0;padding:0;height:100%}canvas{display:block;width:100%;height:100%;background:#123}</style></head><body><canvas></canvas></body></html>`;
// What happens when the rule is not followed: a block at 100vh inside the base layer's padding.
const CANVAS_VH = `<!doctype html><html><body><canvas style="display:block;width:100%;height:100vh;background:#123"></canvas></body></html>`;
// Built the way a canvas game usually is: the canvas is sized from the window in script, on every
// frame and on resize, and the page sets no height of its own.
const GAME = `<!doctype html><html><head><style>html,body{margin:0;padding:0;overflow:hidden;background:#000}canvas{display:block}</style></head><body><canvas id="c"></canvas><script>
const c=document.getElementById("c");const g=c.getContext("2d");
function fit(){c.width=innerWidth;c.height=innerHeight;}
fit();addEventListener("resize",fit);
(function loop(){fit();g.fillStyle="#35c";g.fillRect(0,0,c.width,c.height/2);requestAnimationFrame(loop);})();
</script></body></html>`;
const SHORT = `<!doctype html><html><body><h1>Short</h1><p>Two lines.</p></body></html>`;
const TALL = `<!doctype html><html><body style="margin:0"><div style="height:2400px;background:linear-gradient(#123,#456)">tall</div></body></html>`;

async function open(page: Page, html: string): Promise<{ frameHeight: number; inner: number[] }> {
  await page.goto("/demo/index.html");
  await expect(page.getByTestId("op-create")).toBeVisible();
  await show(page, { kind: "html" }, html);
  await expect(frame(page).locator("body > *").first()).toBeAttached();
  await expect.poll(async () => frame(page).locator("html").evaluate((e) => e.scrollHeight)).toBeGreaterThan(0);
  const frameHeight = await page.locator('[data-testid="artifact-frame"]').evaluate((e) => e.getBoundingClientRect().height);
  const inner = await frame(page).locator("html").evaluate((e) => [e.scrollHeight, e.clientHeight]);
  return { frameHeight, inner };
}

for (const width of [420, 1000]) {
  test.describe(`at ${width}px wide`, () => {
    test.use({ viewport: { width, height: 800 } });
    for (const [name, html] of [["height:100vh", FULL], ["min-height:100vh", FULL_MIN], ["a canvas at 100% (the guide's rule)", CANVAS], ["a canvas at 100vh (the rule not followed)", CANVAS_VH], ["a game that sizes its canvas to the window", GAME]] as const) {
      test(`a ${name} page has the pane's height and does not scroll`, async ({ page }) => {
        const { frameHeight, inner } = await open(page, html);
        expect(frameHeight).toBeGreaterThan(300);
        expect(frameHeight).toBeLessThanOrEqual(600);
        // The page's content fits its viewport. A block sized to 100vh inside the base layer's
        // body padding (2 x 16px, `artifact-base.css`) overflows by exactly that padding: what
        // happens when a page does not follow the guide's rule for pages that fill the window.
        expect(inner[0]! - inner[1]!).toBeLessThanOrEqual(name.endsWith("(the rule not followed)") ? 32 : 2);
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

test("a short pane with a notice and the error banner keeps everything reachable", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 500 });
  await page.goto("/demo/index.html");
  await expect(page.getByTestId("op-create")).toBeVisible();
  await page.locator(".dn-av").evaluate((e) => ((e.parentElement as HTMLElement).style.height = "260px"));
  await show(page, { kind: "html" }, `<p>hi</p><script>throw new Error("boom")</script>`);
  await expect(page.getByTestId("artifact-issues")).toBeVisible();
  const panel = await page.locator(".dn-av").evaluate((e) => (e.parentElement as HTMLElement).getBoundingClientRect().toJSON());
  for (const id of ["artifact-fix", "artifact-title"]) {
    const box = await page.getByTestId(id).boundingBox();
    expect(box, id).not.toBeNull();
    expect(box!.y).toBeGreaterThanOrEqual(panel.top - 1);
    expect(box!.y + box!.height).toBeLessThanOrEqual(panel.bottom + 1);
  }
  const body = await page.locator(".dn-av-body").evaluate((e) => e.getBoundingClientRect().height);
  expect(body).toBeGreaterThanOrEqual(100);
});
