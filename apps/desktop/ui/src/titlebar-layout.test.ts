import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// The title and the model chip follow the chat column (#1113). They used to be laid out against the
// whole window, so in a wide window with the artifact pane open the title landed near the border
// between the chat and the pane and the chip above the pane. jsdom does no layout, so this checks
// what makes the positions follow: the title bar uses the frame's own column template (one variable
// that every window state changes), and its title and chip sit in the column the chat is in.
// The positions themselves were measured in a browser (pane open and closed, sidebar shown and hidden,
// 1280, 1920, 2560 px): the table is in the pull request, not asserted here.

const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

const rules = (selector: string) => [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => m[1]!.trim() === selector).map((m) => m[2]!);
const rule = (selector: string) => {
  const found = rules(selector);
  if (found.length === 0) throw new Error(`no rule for ${selector}`);
  return found.join(";");
};

describe("Title bar layout follows the chat column", () => {
  it("lays out against the same columns as the frame, whatever the window state", () => {
    expect(rule(".app")).toMatch(/grid-template-columns:\s*var\(--app-cols\)/);
    expect(rule(".titlebar")).toMatch(/grid-template-columns:\s*var\(--app-cols\)/);
    // A window state changes the variable, never the property: a second template for the frame
    // would leave the title bar behind.
    for (const m of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      if (/^\s*\.app[\s.:]/.test(m[1]!) && !/titlebar/.test(m[1]!)) {
        for (const decl of m[2]!.matchAll(/grid-template-columns:\s*([^;]+);/g)) expect(decl[1], m[1]!.trim()).toBe("var(--app-cols)");
      }
    }
    for (const state of [".app.artifacts-open", ".app.sidebar-collapsed", ".app.sidebar-collapsed.artifacts-open"]) {
      expect(rule(state), state).toMatch(/--app-cols:/);
    }
  });

  it("changes the columns for the narrow layouts through the variable, too", () => {
    const narrow = css.match(/@media \(max-width: 1279px\)\s*\{([\s\S]*?)\n\}/)![1]!;
    expect(narrow).toMatch(/--app-cols:/);
    const overlay = css.match(/@media \(max-width: 1023px\)\s*\{\s*\.app\.artifacts-open:not\(\.sidebar-collapsed\)[\s\S]*?\n\}/)![0];
    expect(overlay).toMatch(/--app-cols:/);
    expect(overlay).not.toMatch(/grid-template-columns/);
  });

  it("puts the title and the chip in the chat's column, at most the chat's width, with its side space", () => {
    const box = rule(".titlebar-main");
    expect(box).toMatch(/grid-column:\s*2\b/);
    expect(rule(".app.sidebar-collapsed .titlebar-main")).toMatch(/grid-column:\s*1\b/);
    expect(box).toMatch(/--dn-chat-max-width/);
    expect(box).toMatch(/--dn-space-6/);
    // The chat's place starts at the box's left edge and the chip ends at its right edge, apart
    // (ChatTopBar, approved 2026-12-19).
    expect(rule(".titlebar-chip")).toMatch(/justify-self:\s*end/);
    expect(rule(".titlebar-title")).toMatch(/justify-self:\s*start/);
    expect(rule(".chat-path")).toMatch(/justify-self:\s*start/);
  });

  it("keeps the bar's buttons out of the title's way", () => {
    expect(rule(".titlebar-start")).toMatch(/grid-column:\s*1\b/);
    expect(rule(".titlebar-end")).toMatch(/grid-column:\s*-2 \/ -1/);
    // Where a button shares the chat's column (sidebar hidden; no pane column) the box gives way to it.
    expect(rule(".app.sidebar-collapsed .titlebar")).toMatch(/--tb-rs:\s*var\(--tb-start-w\)/);
    expect(rule(".app.artifacts-open .titlebar")).toMatch(/--tb-re:\s*0px/);
    const overlay = css.match(/@media \(max-width: 1023px\)\s*\{\s*\.app\.artifacts-open:not\(\.sidebar-collapsed\)[\s\S]*?\n\}/)![0];
    expect(overlay).toMatch(/\.app\.artifacts-open \.titlebar\s*\{\s*--tb-re:\s*var\(--tb-end-w\)/);
    expect(rule(".titlebar-main")).toMatch(/padding-left:\s*max\(var\(--tb-side\),\s*var\(--tb-rs\)\)/);
    expect(rule(".titlebar-main")).toMatch(/padding-right:\s*max\(var\(--tb-side\),\s*var\(--tb-re\)\)/);
    // The traffic lights on macOS.
    expect(rule(".os-mac .titlebar-start")).toMatch(/padding-left:/);
    expect(rule(".os-mac .titlebar")).toMatch(/--tb-start-w:/);
  });
});
