import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// Arabic and Persian read right to left. The tour's styles say start and end, not left and right,
// so setting `dir` on the tour's surfaces is all a language needs; the one rule that names a side
// is driver.js's close button, which it places by `right`.

const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "styles.css"), "utf8");
const from = css.indexOf("/* ---------- first-run tour");
const tour = css
  .slice(from, css.indexOf("/* The chat's own model in the header", from))
  .replace(/\/\*[\s\S]*?\*\//g, "");

describe("the tour's styles", () => {
  it("found the tour's block", () => {
    expect(from).toBeGreaterThan(0);
    expect(tour).toContain(".tour-item-button");
    expect(tour).toContain(".tour-coachmark");
  });

  it("name no physical side, except the rule that moves the close button", () => {
    const physical = /\b(?:margin|padding|border)-(?:left|right)\b|\btext-align:\s*(?:left|right)\b|(?:^|[;{\s])(?:left|right):/;
    const rules = Array.from(tour.matchAll(/([^{}]+)\{([^{}]*)\}/g));
    const offending = rules.filter((m) => !m[1]!.includes('[dir="rtl"]') && physical.test(m[2]!)).map((m) => m[1]!.trim());
    // driver.js's own rule for the close button sits in its stylesheet; ours only overrides it for rtl.
    expect(offending).toEqual([]);
  });

  it("mirrors the coachmark's close button for right to left", () => {
    const rule = tour.match(/\.tour-coachmark\[dir="rtl"\] \.driver-popover-close-btn\s*\{([^}]*)\}/);
    expect(rule?.[1]).toMatch(/right:\s*auto/);
    expect(rule?.[1]).toMatch(/left:\s*0/);
  });

  it("aligns a checklist row's text to the start", () => {
    expect(tour).toMatch(/\.tour-item-button\s*\{[^}]*text-align:\s*start/);
  });
});
