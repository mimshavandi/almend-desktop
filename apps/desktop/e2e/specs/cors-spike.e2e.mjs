// ADR-0024's CORS-on-custom-scheme spike: can an opaque-origin artifact document load ES
// modules from the artifact scheme's `/lib/` on this engine? The probe page and its modules
// are served in e2e builds only (`cors_spike` in apps/desktop/src/artifacts.rs). Each result
// is logged before it's checked, so a failing run still shows what the engine did.

import { $, browser } from "@wdio/globals";

const ORIGIN = process.platform === "win32" ? "http://artifact.localhost" : "artifact://localhost";

/** Loads the probe in a sandboxed iframe of the main window and returns what it posted. */
function probe(query) {
  return browser.executeAsync(
    (src, done) => {
      const frame = document.createElement("iframe");
      frame.setAttribute("sandbox", "allow-scripts");
      const timer = setTimeout(() => done({ error: "no answer from the probe in 15 s" }), 15_000);
      window.addEventListener("message", function on(e) {
        if (e.source !== frame.contentWindow || !e.data?.almendCorsSpike) return;
        window.removeEventListener("message", on);
        clearTimeout(timer);
        frame.remove();
        done(e.data.almendCorsSpike);
      });
      frame.src = src;
      document.body.appendChild(frame);
    },
    `${ORIGIN}/spike/cors/${query}`,
  );
}

describe("ADR-0024 spike: modules from the artifact scheme", () => {
  before(async () => {
    await $('[data-testid="new-chat"]').waitForExist({ timeout: 60_000 });
  });

  for (const [name, query] of [
    ["served page", ""],
    ["page written by document.write", "?write=1"],
  ]) {
    it(`${name}: imports through the import map, not without CORS`, async () => {
      const r = await probe(query);
      console.log(`cors-spike (${process.platform}, ${name}): ${JSON.stringify(r)}`);
      expect(r.error).toBeUndefined();
      expect(r.origin).toBe("null");
      expect(r.bare).toEqual({ ok: true, value: "ok" });
      expect(r.dynamic.ok).toBe(true);
      expect(r.no_cors.ok).toBe(false);
    });
  }
});
