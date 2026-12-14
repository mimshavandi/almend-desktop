// Dictation (ADR-0026 §2.3): an artifact can never open the microphone. The app's pages send
// `Permissions-Policy: microphone=(self)`, every artifact page `microphone=()`, and the frame
// has an empty `allow`. The frame's `getUserMedia` must be refused before any device or
// prompt is involved, so this needs no microphone.
import { expect, test } from "@playwright/test";
import { ART, openDemo, show } from "./helpers";

const PROBE = `<!doctype html><html><body><script>
  (async () => {
    const fp = document.featurePolicy;
    const allowed = fp ? String(fp.allowsFeature("microphone")) : "unknown";
    let r;
    try {
      // Some headless engines never answer without a media stack (e.g. Chromium on a
      // macOS runner); no answer is not an open microphone.
      r = await Promise.race([
        navigator.mediaDevices.getUserMedia({ audio: true }).then((s) => {
          s.getTracks().forEach((t) => t.stop());
          return "open";
        }),
        new Promise((ok) => setTimeout(() => ok("no-answer"), 3000)),
      ]);
    } catch (e) { r = "blocked:" + (e && e.name ? e.name : String(e)); }
    parent.postMessage({ mic: [allowed, r] }, "*");
  })();
</script></body></html>`;

test("an artifact frame is refused the microphone", async ({ page, browserName }) => {
  await openDemo(page);
  if (browserName === "chromium") {
    // The app's page may use it (the policy allows it there).
    expect(await page.evaluate(() => (document as unknown as { featurePolicy: { allowsFeature(f: string): boolean } }).featurePolicy.allowsFeature("microphone"))).toBe(true);
  }
  await page.evaluate(() => {
    const w = window as unknown as { __mic?: string[] };
    window.addEventListener("message", (e) => {
      const d = e.data as { mic?: string[] };
      if (Array.isArray(d?.mic)) w.__mic = d.mic;
    });
  });
  await show(page, { kind: "html" }, PROBE);
  await expect.poll(() => page.evaluate(() => (window as unknown as { __mic?: string[] }).__mic), { timeout: 10_000 }).toBeTruthy();
  const [allowed, result] = (await page.evaluate(() => (window as unknown as { __mic: string[] }).__mic)) as [string, string];
  expect(result).not.toBe("open");
  if (browserName === "chromium") {
    // The policy is what refuses it: the engine says so before any device is asked.
    expect(allowed).toBe("false");
  } else {
    expect(result).toMatch(/^blocked:/);
  }
});

test("artifact pages and the app's pages carry the microphone policy", async ({ page }) => {
  const frame = await page.request.get(`${ART}/frame/`);
  expect(frame.headers()["permissions-policy"]).toBe("microphone=()");
  const app = await page.request.get("/demo/index.html");
  expect(app.headers()["permissions-policy"]).toBe("microphone=(self)");
});
