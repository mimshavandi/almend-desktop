import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// Settings in a wide window (#1079): the list of sections sits next to the sidebar and the
// content keeps a readable width beside it. Centring the pair floated the list in the middle of
// a zoomed window, far from the sidebar, with the content in a narrow column to its right.

const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

const rule = (selector: string) => {
  for (const m of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (m[1]!.trim() === selector) return m[2]!;
  }
  throw new Error(`no rule for ${selector}`);
};

describe("Settings layout at wide sizes", () => {
  it("is anchored at the start, not centred in the window", () => {
    const layout = rule(".settings-layout");
    expect(layout).toMatch(/margin:\s*0\s*;/);
    expect(layout).not.toMatch(/auto/);
    expect(layout).not.toMatch(/margin-(?:inline|left|right)/);
  });

  it("keeps the content at a readable width: the chat's, plus the list", () => {
    expect(rule(".settings-layout")).toMatch(/max-width:\s*calc\(var\(--dn-chat-max-width\) \+/);
    expect(rule(".settings-layout .settings-column")).toMatch(/margin:\s*0/);
  });

  it("the list becomes a select in a narrow window, as before", () => {
    expect(css).toMatch(/@container \(max-width: 640px\)\s*\{\s*\.settings-layout\s*\{[^}]*grid-template-columns:\s*minmax\(0, 1fr\)/);
  });
});
