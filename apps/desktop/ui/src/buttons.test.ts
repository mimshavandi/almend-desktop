import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// A button's label is one line, always (Design System, Button > Labels). A label that doesn't
// fit is shortened, and a row of buttons wraps its buttons, never the text inside one.

const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "styles.css"), "utf8");

/** The declarations of every top-level rule (not inside @media) whose selector list has `selector`. */
function declarations(selector: string): string[] {
  const out: string[] = [];
  const top = css.replace(/@media[^{]*\{(?:[^{}]*\{[^}]*\})*[^{}]*\}/g, "").replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of top.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selectors = m[1]!.split(",").map((s) => s.trim());
    if (selectors.includes(selector)) out.push(m[2]!);
  }
  return out;
}

describe("button labels stay on one line", () => {
  it.each([".dn-btn", ".dn-iconbtn", ".nav", ".tab", ".ap-link", ".dn-menu-item", ".tour-coachmark button"])(
    "%s does not wrap its text",
    (selector) => {
      expect(declarations(selector).some((d) => /white-space:\s*nowrap/.test(d))).toBe(true);
    },
  );

  it("the model picker's items still wrap: their names can be long", () => {
    expect(declarations(".model-picker-item").some((d) => /white-space:\s*normal/.test(d))).toBe(true);
  });

  it.each([
    ".row-actions",
    ".dn-dialog-actions",
    ".mcp-form-actions",
    ".speech-actions",
    ".project-form-actions",
    ".tabs",
  ])("%s wraps its buttons instead of overflowing", (selector) => {
    expect(declarations(selector).some((d) => /flex-wrap:\s*wrap/.test(d))).toBe(true);
  });
});
