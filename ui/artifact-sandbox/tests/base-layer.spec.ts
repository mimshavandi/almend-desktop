// The base layer (ADR-0024 Amendment D, D.8): what a page with no CSS of its own gets, and what
// a page can still override.
import { createHash } from "node:crypto";
import { expect, test, type FrameLocator } from "@playwright/test";
// @ts-expect-error the built bundle has no types next to it; the exported names are the source's
import { buildDocument } from "../dist/index.js";
import { frame, show } from "./helpers";

type Build = (type: unknown, content: string, rt: { bridge: string; renderer?: string }, opts: Record<string, unknown>) => string;
const build = buildDocument as Build;
const rt = { bridge: "/*bridge*/", renderer: "/*renderer*/" };
const base = (html: string): string | null => /<style id="dn-base">([^<]*)<\/style>/.exec(html)?.[1] ?? null;

// Pinned: a change to the sheet changes this and must be made on purpose (rerun
// `node ui/design-tokens/scripts/build.mjs`, then update the hash). This test is the pin: the build checks the rules, not the text. The card the owner approved
// (docs/design/artifact-base.html) is built from the same source file.
const GOLDEN = "14ee880610c2366c44dd343f72c30ef23dc91e7fac61bf4bb5699050773398b5";

test("only html and react documents get the base layer, after the starter tokens, whatever the settings", () => {
  for (const [kind, content] of [["html", "<p>a</p>"], ["react", "x"], ["svg", "<svg></svg>"], ["markdown", "# a"], ["mermaid", "graph TD; A-->B"], ["code", "x"]] as const) {
    const type = kind === "code" ? { kind, language: "js" } : { kind };
    const doc = build(type, content, rt, { nonce: "one", allowNetwork: true, files: [{ path: "i.tsx", body: { text: "x" } }] });
    const css = base(doc);
    if (kind === "html" || kind === "react") {
      expect(css, kind).not.toBeNull();
      expect(createHash("sha256").update(css as string).digest("hex"), kind).toBe(GOLDEN);
      expect(doc.indexOf('id="dn-starter"'), kind).toBeGreaterThan(-1);
      expect(doc.indexOf('id="dn-base"'), kind).toBeGreaterThan(doc.indexOf('id="dn-starter"'));
      expect(doc.indexOf('id="dn-base"'), kind).toBeLessThan(doc.indexOf("/*bridge*/"));
    } else expect(css, kind).toBeNull();
  }
  expect((base(build({ kind: "html" }, "x", rt, { nonce: "n" })) as string).length).toBeLessThanOrEqual(5000);
});

const BARE = `<h1>Tip</h1><p>Dinner. <a href="#">link</a> <small>note</small></p>
<label for="b">Bill</label> <input id="b" value="86.40">
<p><button id="go" type="submit">Calculate</button> <button id="re" type="reset">Reset</button> <button id="off" type="button" disabled>Save</button></p>
<table><tr><th>Tip</th><td>12.96</td></tr></table>`;

type Css = Record<string, string>;
async function style(f: FrameLocator, sel: string, props: string[]): Promise<Css> {
  return f.locator(sel).first().evaluate((el, ps) => {
    const s = getComputedStyle(el);
    return Object.fromEntries(ps.map((p) => [p, s.getPropertyValue(p)]));
  }, props);
}
const rgb = (s: string): [number, number, number] => {
  const m = /rgba?\((\d+),\s*(\d+),\s*(\d+)/.exec(s);
  if (!m) throw new Error(`not an rgb colour: ${s}`);
  return [Number(m[1]), Number(m[2]), Number(m[3])];
};
const lum = ([r, g, b]: [number, number, number]): number => {
  const c = (v: number): number => { const x = v / 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b);
};
const ratio = (a: string, b: string): number => {
  const [x, y] = [lum(rgb(a)), lum(rgb(b))].sort((p, q) => q - p) as [number, number];
  return (x + 0.05) / (y + 0.05);
};

for (const theme of ["light", "dark"] as const) {
  test(`a page with no CSS looks like the app (${theme})`, async ({ page }) => {
    await page.goto(`/demo/index.html?theme=${theme}`);
    await show(page, { kind: "html" }, BARE);
    const f = frame(page);
    await expect(f.getByText("Dinner")).toBeVisible();
    const body = await style(f, "body", ["background-color", "color", "font-size", "padding-top", "font-family"]);
    expect(body["font-size"]).toBe("15px");
    expect(body["padding-top"]).toBe("16px");
    expect(body["font-family"]).not.toMatch(/^(Times|serif)/i);
    expect(ratio(body["color"] as string, body["background-color"] as string)).toBeGreaterThanOrEqual(7);
    expect((await style(f, "h1", ["font-size"]))["font-size"]).toBe("24px");

    const go = await style(f, "#go", ["background-color", "color", "min-height", "border-radius", "border-top-width"]);
    const re = await style(f, "#re", ["background-color", "color"]);
    const off = await style(f, "#off", ["background-color", "color"]);
    expect(go["min-height"]).toBe("32px");
    expect(go["border-top-width"]).toBe("1px");
    expect(go["background-color"]).not.toBe(re["background-color"]); // primary and secondary differ
    expect(off["background-color"]).not.toBe(go["background-color"]); // disabled is not a faded primary
    // Contrast: every distinct text and background pair of the bare page, in this theme (D.8 item 5).
    expect(ratio(go["color"] as string, go["background-color"] as string), "primary").toBeGreaterThanOrEqual(4.5);
    expect(ratio(re["color"] as string, re["background-color"] as string), "secondary").toBeGreaterThanOrEqual(4.5);
    expect(ratio(off["color"] as string, off["background-color"] as string), "disabled").toBeGreaterThanOrEqual(3);
    const link = await style(f, "a", ["color"]);
    expect(ratio(link["color"] as string, body["background-color"] as string), "link").toBeGreaterThanOrEqual(4.5);
    const small = await style(f, "small", ["color"]);
    expect(ratio(small["color"] as string, body["background-color"] as string), "small").toBeGreaterThanOrEqual(4.5);
    const th = await style(f, "th", ["color", "background-color"]);
    expect(ratio(th["color"] as string, th["background-color"] as string), "th").toBeGreaterThanOrEqual(4.5);

    const input = await style(f, "#b", ["min-height", "border-top-width", "border-top-left-radius", "background-color", "color"]);
    expect(input["min-height"]).toBe("32px");
    expect(input["border-top-width"]).toBe("1px");
    expect(ratio(input["color"] as string, input["background-color"] as string), "input").toBeGreaterThanOrEqual(7);

    // The focus ring, and the link's hover keeping its colour.
    await f.locator("#b").focus();
    await page.keyboard.press("Tab");
    await page.keyboard.press("Shift+Tab");
    const ring = await style(f, "#b", ["outline-style", "outline-width"]);
    expect(ring["outline-style"]).toBe("solid");
    expect(ring["outline-width"]).toBe("2px");
    await f.locator("a").hover();
    expect((await style(f, "a", ["color"]))["color"]).toBe(link["color"]);
    // Hover keeps every button readable (D.8 item 5).
    for (const id of ["#go", "#re"]) {
      await f.locator(id).hover();
      await page.waitForTimeout(250); // the colour transition
      const h = await style(f, id, ["background-color", "color"]);
      expect(ratio(h["color"] as string, h["background-color"] as string), `hover ${id}`).toBeGreaterThanOrEqual(4.5);
    }
  });
}

test("a page's own CSS wins, in or out of its own layers, and revert drops the base for one element", async ({ page }) => {
  await page.goto("/demo/index.html?theme=light");
  const css = `<style>button.x{background:rgb(255,0,0);color:rgb(255,255,255)} body{font:20px serif}</style>
<style>@layer app, dn-base; @layer app { #lay{background:rgb(0,0,255)} }</style>
<style>#rv{all:revert}</style>`;
  await show(page, { kind: "html" }, `${css}<p><button class="x" id="plain" type="submit">a</button> <button id="lay" type="submit">b</button> <button id="rv" type="submit">c</button> <button id="base" type="submit">d</button></p><div id="t">t</div>`);
  const f = frame(page);
  await expect(f.locator("#t")).toBeVisible();
  expect((await style(f, "#plain", ["background-color"]))["background-color"]).toBe("rgb(255, 0, 0)");
  expect((await style(f, "body", ["font-size"]))["font-size"]).toBe("20px");
  // A layer the page declares itself still beats dn-base: the host's layer comes first.
  expect((await style(f, "#lay", ["background-color"]))["background-color"]).toBe("rgb(0, 0, 255)");
  // revert returns the element to the browser's own button, not the layer's accent fill.
  const rv = await style(f, "#rv", ["background-color", "min-height", "border-top-left-radius"]);
  expect(rv["min-height"]).not.toBe("32px");
  // The layer's accent fill is gone from it: an untouched button of the same page still has it.
  const untouched = await style(f, "#base", ["background-color", "min-height"]);
  expect(untouched["min-height"]).toBe("32px");
  expect(rv["background-color"]).not.toBe(untouched["background-color"]);
});

test("unlayered page CSS wins for padding too, and a page that redeclares the layer only restyles what it names", async ({ page }) => {
  await page.goto("/demo/index.html?theme=light");
  await show(
    page,
    { kind: "html" },
    `<style>body{padding:3px} #x{padding:0 40px}</style><style>@layer dn-base { #y { background: rgb(0,128,0); } }</style>
<p><button id="x" type="submit">x</button> <button id="y" type="submit">y</button></p>`,
  );
  const f = frame(page);
  await expect(f.locator("#x")).toBeVisible();
  expect((await style(f, "body", ["padding-top"]))["padding-top"]).toBe("3px");
  expect((await style(f, "#x", ["padding-left"]))["padding-left"]).toBe("40px");
  // Redeclaring the layer joins it: the page's rule applies and the sheet's other rules still do.
  const y = await style(f, "#y", ["background-color", "min-height"]);
  expect(y["background-color"]).toBe("rgb(0, 128, 0)");
  expect(y["min-height"]).toBe("32px");
});

test("a full-width box with padding and a border doesn't make the page scroll sideways", async ({ page }) => {
  await page.goto("/demo/index.html");
  await show(page, { kind: "html" }, `<div id="w" style="width:100%;padding:24px;border:2px solid #888">wide</div><input id="i" style="width:100%;padding:12px">`);
  const f = frame(page);
  await expect(f.locator("#w")).toBeVisible();
  const over = await f.locator("html").evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(over).toBeLessThanOrEqual(0);
  // The page's own overflow still wins.
  await show(page, { kind: "html" }, `<style>html{overflow-x:scroll}</style><p>x</p>`);
  await expect(f.getByText("x")).toBeVisible();
  expect(await f.locator("html").evaluate((el) => getComputedStyle(el).overflowX)).toBe("scroll");
});

test("a React artifact with no styling gets the app's font, a filled button and no sideways scroll", async ({ page }) => {
  await page.goto("/demo/index.html");
  await show(
    page,
    { kind: "react" },
    `export default function App() {
  return (<div><h1>Snake</h1><canvas id="c" width="900" height="300" /><p><button>Pause</button></p></div>);
}`,
  );
  const f = frame(page);
  await expect(f.getByRole("button", { name: "Pause" })).toBeVisible();
  const b = await style(f, "button", ["background-color", "color"]);
  const h = await style(f, "h1", ["font-family"]);
  expect(h["font-family"]).not.toMatch(/^(Times|serif)/i);
  // A filled button: its background is not the browser's grey or transparent.
  expect(b["background-color"]).not.toMatch(/rgba\(0, 0, 0, 0\)|rgb\(239, 239, 239\)/);
  expect(await f.locator("html").evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
});

test("the common reset keeps the page readable", async ({ page }) => {
  for (const theme of ["light", "dark"]) {
    await page.goto(`/demo/index.html?theme=${theme}`);
    await show(page, { kind: "html" }, `<style>*{margin:0;padding:0}</style>${BARE}`);
    const f = frame(page);
    await expect(f.getByText("Dinner")).toBeVisible();
    const go = await style(f, "#go", ["background-color", "color"]);
    const body = await style(f, "body", ["background-color", "color"]);
    expect(ratio(go["color"] as string, go["background-color"] as string), theme).toBeGreaterThanOrEqual(4.5);
    expect(ratio(body["color"] as string, body["background-color"] as string), theme).toBeGreaterThanOrEqual(7);
  }
});
