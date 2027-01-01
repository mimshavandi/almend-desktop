import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// "Jump to latest" (Design System, JumpToLatest): no animation under "Reduce motion", no smooth
// scrolling anywhere in the chat, and a wrapper with no height, so showing it never makes the
// message list taller (which would move "how far from the bottom" under the reader).

const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

describe("Jump to latest, in CSS", () => {
  it("has no animation under reduced motion", () => {
    const blocks = [...css.matchAll(/@media \(prefers-reduced-motion: reduce\) \{([\s\S]*?)\n\}/g)].map((m) => m[1]!);
    expect(blocks.some((b) => /\.jump-latest\b[^{]*\{[^}]*animation:\s*none/.test(b))).toBe(true);
  });

  it("never scrolls smoothly", () => {
    expect(css).not.toMatch(/scroll-behavior:\s*smooth/);
  });

  it("sits in a wrapper with no height", () => {
    const rule = css.match(/\.jump-latest-wrap\s*\{([^}]*)\}/);
    expect(rule?.[1]).toMatch(/height:\s*0\b/);
  });
});
