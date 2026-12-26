// The scroll bar colour (token color.scrollbar) in every artifact document.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
// @ts-expect-error the built bundle has no types next to it; the exported names are the source's
import { buildDocument } from "../dist/index.js";
import { frame, openDemo, show } from "./helpers";

type Build = (type: unknown, content: string, rt: { bridge: string; renderer?: string }, opts: Record<string, unknown>) => string;
const build = buildDocument as Build;
const rt = { bridge: "/*bridge*/", renderer: "/*renderer*/" };
const tokens = JSON.parse(readFileSync(new URL("../../design-tokens/tokens.json", import.meta.url), "utf8")) as { color: Record<"light" | "dark", { scrollbar: string }> };
const kinds: unknown[] = [{ kind: "html" }, { kind: "react" }, { kind: "svg" }, { kind: "markdown" }, { kind: "mermaid" }, { kind: "code", language: "js" }];
const rule = (html: string): string => /<style id="dn-scrollbar">([^<]*)<\/style>/.exec(html)?.[1] ?? "";

test("every kind of document carries the scroll bar colour from the token, in both themes", () => {
  for (const type of kinds) {
    const sys = rule(build(type, "x", rt, { nonce: "n" }));
    expect(sys, JSON.stringify(type)).toContain(`scrollbar-color:${tokens.color.light.scrollbar} transparent`);
    expect(sys, JSON.stringify(type)).toContain(`@media (prefers-color-scheme:dark){:where(:root){scrollbar-color:${tokens.color.dark.scrollbar} transparent}}`);
    expect(rule(build(type, "x", rt, { nonce: "n", theme: "dark" }))).toBe(`:where(:root){scrollbar-color:${tokens.color.dark.scrollbar} transparent}`);
    expect(rule(build(type, "x", rt, { nonce: "n", theme: "light" }))).toBe(`:where(:root){scrollbar-color:${tokens.color.light.scrollbar} transparent}`);
  }
});

test("it exposes no new variable to the page (the exposed set is fixed)", () => {
  expect(rule(build({ kind: "html" }, "x", rt, { nonce: "n" }))).not.toContain("--dn-");
});

test("the page's own CSS can still set its scroll bar", async ({ page }) => {
  await openDemo(page);
  // The WebKit build Playwright ships predates `scrollbar-color` (Safari 18.2 has it).
  test.skip(!(await page.evaluate(() => CSS.supports("scrollbar-color", "red blue"))), "no scrollbar-color in this engine");
  await show(page, { kind: "html" }, `<style>html{scrollbar-color: red blue}</style><p id="p">x</p>`);
  await expect(frame(page).locator("#p")).toBeAttached();
  const c = await frame(page).locator("html").evaluate((e) => getComputedStyle(e).scrollbarColor);
  expect(c).toBe("rgb(255, 0, 0) rgb(0, 0, 255)");
});
