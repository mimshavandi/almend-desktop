// A page that draws itself light inside the dark app, or dark inside the light app, gets native
// controls and inherited text in its own scheme, without styling each control (#1685).
import { expect, test, type FrameLocator, type Locator, type Page } from "@playwright/test";
// @ts-expect-error the built bundle has no types next to it; the exported names are the source's
import { buildDocument } from "../dist/index.js";
import { frame, show } from "./helpers";

type Build = (type: unknown, content: string, rt: { bridge: string; renderer?: string }, opts: Record<string, unknown>) => string;
const build = buildDocument as Build;

const CONTROLS = `<p>Income <input id="num" type="number" value="52000"></p>
<p><select id="sel"><option>Single</option><option>Married</option></select></p>
<p><label><input id="box" type="checkbox"> Church tax</label> <label><input id="radio" type="radio" name="r"> Yes</label></p>
<p><input id="range" type="range" min="0" max="10" value="3"></p>
<p id="plain">Text with no colour of its own.</p>`;
const REACT_CONTROLS = `<input id="num" type="number" defaultValue="52000" />
    <select id="sel"><option>2026</option></select>
    <label><input id="box" type="checkbox" /> Audited</label> <label><input id="radio" type="radio" name="r" /> Yes</label>
    <input id="range" type="range" min="0" max="10" defaultValue="3" />`;

const page = (body: string, controls = CONTROLS): string => `<style>body{${body}}</style><h1>Income tax</h1>${controls}`;
const LIGHT_HTML = `<style>body{background:#ffffff}</style><h1 style="color:#111827">Income tax</h1>${CONTROLS}`;
const DARK_HTML = `<style>body{background:#0f172a}</style><h1 style="color:#f8fafc">Income tax</h1>${CONTROLS}`;
// The owner's balance sheet: Tailwind, a white card on the frame's own page, cells with no colour.
const LIGHT_TAILWIND = `import "tailwindcss";
export default function App() {
  return <div className="max-w-xl mx-auto bg-white rounded-lg shadow p-6">
    <h1 className="text-2xl font-bold text-gray-900">Balance sheet</h1>
    <table className="w-full"><tbody><tr className="border-b border-gray-200"><td id="plain" className="py-2">Cash</td><td className="py-2 text-right">$125,000</td></tr></tbody></table>
    ${REACT_CONTROLS}
  </div>;
}`;
const DARK_TAILWIND = `import "tailwindcss";
export default function App() {
  return <div className="min-h-screen bg-slate-900 p-6">
    <h1 className="text-2xl font-bold text-white">Budget</h1>
    <p id="plain">Rent</p>
    ${REACT_CONTROLS}
  </div>;
}`;
// A page that draws with the tokens follows the app, as before.
const TOKENS_HTML = `<div style="background:var(--dn-color-surface);color:var(--dn-color-text);padding:16px">${CONTROLS}</div>`;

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

/** An element's text colour and the colour painted behind it, both as sRGB (Tailwind writes oklch). */
async function textAndGround(f: FrameLocator, sel: string): Promise<[string, string]> {
  return f.locator(sel).evaluate((el) => {
    const g = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true }) as CanvasRenderingContext2D;
    const rgbOf = (s: string): number[] => (/\d+, \d+, \d+/.exec(s)?.[0] ?? "0, 0, 0").split(", ").map(Number);
    const srgb = (c: string): [string, number] => {
      g.clearRect(0, 0, 1, 1);
      g.fillStyle = c;
      g.fillRect(0, 0, 1, 1);
      const d = g.getImageData(0, 0, 1, 1).data;
      return [`rgb(${d[0]}, ${d[1]}, ${d[2]})`, d[3] as number];
    };
    // Translucent grounds over what is below them, down to the frame's own page colour.
    const layers: [number[], number][] = [];
    let under = rgbOf(srgb(getComputedStyle(document.documentElement).getPropertyValue("--dn-color-bg").trim())[0]);
    for (let e: Element | null = el; e; e = e.parentElement) {
      const [c, a] = srgb(getComputedStyle(e).backgroundColor);
      if (a < 5) continue;
      if (a >= 250) { under = rgbOf(c); break; }
      layers.push([rgbOf(c), a / 255]);
    }
    for (const [c, a] of layers.reverse()) under = under.map((v, i) => (c[i] as number) * a + v * (1 - a));
    return [srgb(getComputedStyle(el).color)[0], `rgb(${under.map(Math.round).join(", ")})`] as [string, string];
  });
}
/** The scheme `sel` is drawn in: its color-scheme, with "light dark" resolved by the system's. */
const scheme = (f: FrameLocator, sel: string): Promise<string> =>
  f.locator(sel).evaluate((el) => {
    const s = getComputedStyle(el).colorScheme;
    return s === "light dark" ? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light") : s;
  });

/** Waits until `sel`'s scheme is `want`, then checks it stays so past two looks of the frame (250 ms apart). */
async function settles(f: FrameLocator, sel: string, want: string): Promise<void> {
  await expect.poll(() => scheme(f, sel), sel).toBe(want);
  for (let i = 0; i < 3; i++) {
    await new Promise((r) => setTimeout(r, 300));
    expect(await scheme(f, sel), `${sel} stays`).toBe(want);
  }
}

/** Share of a control's pixels that are grey and dark (a control drawn dark) or light (drawn light). */
async function greys(page: Page, control: Locator): Promise<{ dark: number; light: number }> {
  const png = (await control.screenshot()).toString("base64");
  const blank = await page.context().newPage();
  try {
    return await blank.evaluate(async (data) => {
      const img = new Image();
      img.src = `data:image/png;base64,${data}`;
      await img.decode();
      const c = document.createElement("canvas");
      [c.width, c.height] = [img.width, img.height];
      const g = c.getContext("2d") as CanvasRenderingContext2D;
      g.drawImage(img, 0, 0);
      const px = g.getImageData(0, 0, c.width, c.height).data;
      let [dark, light] = [0, 0];
      for (let i = 0; i < px.length; i += 4) {
        const [r, gr, b] = [px[i] as number, px[i + 1] as number, px[i + 2] as number];
        const [hi, lo] = [Math.max(r, gr, b), Math.min(r, gr, b)];
        if (hi - lo >= 24) continue;
        if (hi < 100) dark++;
        else if (lo > 200) light++;
      }
      const n = px.length / 4;
      return { dark: dark / n, light: light / n };
    }, png);
  } finally {
    await blank.close();
  }
}

const cases = [
  { name: "a light html page in the dark app", theme: "dark", type: { kind: "html" }, src: LIGHT_HTML, want: "light" },
  { name: "a light Tailwind page in the dark app", theme: "dark", type: { kind: "react" }, src: LIGHT_TAILWIND, want: "light" },
  { name: "a dark html page in the light app", theme: "light", type: { kind: "html" }, src: DARK_HTML, want: "dark" },
  { name: "a dark Tailwind page in the light app", theme: "light", type: { kind: "react" }, src: DARK_TAILWIND, want: "dark" },
  { name: "a page drawn with the tokens in the dark app", theme: "dark", type: { kind: "html" }, src: TOKENS_HTML, want: "dark" },
  { name: "a page drawn with the tokens in the light app", theme: "light", type: { kind: "html" }, src: TOKENS_HTML, want: "light" },
  // Gradients count by the page's own text colour; translucent grounds are composited.
  { name: "a light gradient page with dark text in the dark app", theme: "dark", type: { kind: "html" }, src: page("background:linear-gradient(#ffffff,#f3f4f6);color:#111827"), want: "light" },
  { name: "an almost opaque white page in the dark app", theme: "dark", type: { kind: "html" }, src: page("background:rgba(255,255,255,0.95)"), want: "light" },
  { name: "a faint white wash on the dark app's page", theme: "dark", type: { kind: "html" }, src: page("background:rgba(255,255,255,0.08)"), want: "dark" },
  // A picture is unknown, not light.
  { name: "a page with a background picture in the dark app", theme: "dark", type: { kind: "html" }, src: page("background:url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='8' height='8'%3E%3Crect width='8' height='8' fill='white'/%3E%3C/svg%3E\")"), want: "dark", picture: true },
  // The ground behind the content decides, not the area: a short light page in a tall frame,
  // and a narrow white card holding everything on the dark app's page.
  { name: "a short light page in a tall frame in the dark app", theme: "dark", type: { kind: "html" }, src: `<style>html{min-height:1600px}body{background:#ffffff}</style>${CONTROLS}`, want: "light" },
  { name: "a narrow centred white card in the dark app", theme: "dark", type: { kind: "html" }, src: `<div style="max-width:300px;margin:0 auto;background:#ffffff;padding:12px">${CONTROLS}</div>`, want: "light" },
  // A token page with one white panel is still a token page.
  { name: "a token page with a white chart panel in the dark app", theme: "dark", type: { kind: "html" }, src: `<div style="display:flex;gap:16px"><div style="flex:3">${CONTROLS}</div><div style="flex:1;background:#ffffff;min-height:200px"></div></div>`, want: "dark" },
] as const;

for (const c of cases) {
  test(`${c.name}: controls and text follow the page (${c.want})`, async ({ page, browserName }) => {
    await page.goto(`/demo/index.html?theme=${c.theme}`);
    await show(page, c.type, c.src);
    const f = frame(page);
    await expect(f.locator("#range")).toBeVisible();
    await settles(f, "#box", c.want);
    for (const sel of ["#num", "#sel", "#radio", "#range"]) expect(await scheme(f, sel), sel).toBe(c.want);
    // Over a picture nothing is known, so nothing is promised about how text and controls look.
    if ("picture" in c) return;
    const [fg, bg] = await textAndGround(f, "#plain");
    expect(ratio(fg, bg), `#plain: ${fg} on ${bg}`).toBeGreaterThanOrEqual(4.5);
    // Drawn, not only computed: an unchecked box is not dark grey on a light page, nor light
    // grey on a dark one; a range track is not dark grey on a light page (a dark-drawn range
    // has a light thumb, so it is checked one way only).
    const box = await greys(page, f.locator("#box"));
    if (c.want === "light") {
      expect(box.dark, "#box drawn dark").toBeLessThan(0.1);
      expect((await greys(page, f.locator("#range"))).dark, "#range drawn dark").toBeLessThan(0.1);
    } else if (browserName === "chromium" || process.platform === "darwin") {
      // WebKit on Linux draws checkboxes light whatever the color-scheme (its own control
      // theme), so there the computed scheme above is the check.
      expect(box.light, "#box drawn light").toBeLessThan(0.1);
    }
  });
}

test("the scheme follows a page that changes its look after it loads", async ({ page }) => {
  await page.goto("/demo/index.html?theme=dark");
  await show(page, { kind: "html" }, CONTROLS);
  const f = frame(page);
  await settles(f, "#box", "dark");
  await f.locator("body").evaluate((b) => { (b as HTMLElement).style.background = "#ffffff"; });
  await settles(f, "#box", "light");
  await f.locator("body").evaluate((b) => { (b as HTMLElement).style.background = "#0f172a"; });
  await settles(f, "#box", "dark");
});

test("with the system theme, the page keeps its own scheme when the system changes", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("/demo/index.html");
  await show(page, { kind: "html" }, LIGHT_HTML);
  const f = frame(page);
  await settles(f, "#box", "light");
  await page.emulateMedia({ colorScheme: "light" });
  await settles(f, "#box", "light");
  // The change starts over: the app is light now, so the white page needs no scheme of its own.
  await expect.poll(() => f.locator("html").getAttribute("data-dn-scheme")).toBeNull();
  await show(page, { kind: "html" }, DARK_HTML);
  await settles(f, "#box", "dark");
  await page.emulateMedia({ colorScheme: "dark" });
  await settles(f, "#box", "dark");
  const [fg, bg] = await textAndGround(f, "#plain");
  expect(ratio(fg, bg)).toBeGreaterThanOrEqual(4.5);
});

// A model-made deck (#1746): a white card with the slide's text, and the navigation outside it on
// the app's own page. The buttons are round and white and hold an icon that takes the text colour.
// Three pieces of text sit on the card and one on the page; the icon-only buttons and a page that
// paints nothing say nothing, so the card decides.
const DECK = `import "tailwindcss";
import { ChevronLeft, ChevronRight } from "lucide-react";
export default function App() {
  return <div className="p-6">
    <div className="bg-white aspect-video max-w-xl mx-auto rounded-lg p-6">
      <h1 className="text-2xl font-bold text-gray-900">The ask</h1>
      <ul className="list-disc pl-5"><li id="bullet">Two million to build</li><li>Twelve months of runway</li></ul>
    </div>
    <div className="flex items-center justify-center gap-4 mt-4">
      <button id="prev" aria-label="Previous slide" className="p-2 rounded-full bg-white shadow"><ChevronLeft /></button>
      <span>3 / 3</span>
      <button id="next" aria-label="Next slide" className="p-2 rounded-full bg-white shadow"><ChevronRight /></button>
    </div>
  </div>;
}`;

test("a deck's white buttons keep their icons and its bullets stay readable in the dark app", async ({ page }) => {
  await page.goto("/demo/index.html?theme=dark");
  await show(page, { kind: "react" }, DECK);
  const f = frame(page);
  await expect(f.locator("#prev")).toBeVisible();
  await settles(f, "#prev", "light");
  for (const sel of ["#prev svg", "#next svg"]) {
    const [fg, bg] = await textAndGround(f, sel);
    expect(ratio(fg, bg), `${sel}: ${fg} on ${bg}`).toBeGreaterThanOrEqual(3);
  }
  const [fg, bg] = await textAndGround(f, "#bullet");
  expect(ratio(fg, bg), `#bullet: ${fg} on ${bg}`).toBeGreaterThanOrEqual(4.5);
});

test("a custom design keeps its colours when the page's scheme flips", async ({ page }) => {
  const design = ":root{--dn-color-bg:#1E3A5F;--dn-color-text:#FDF6E3}";
  const doc = build({ kind: "html" }, "<p>x</p>", { bridge: "" }, { nonce: "n", theme: "dark", designCss: design });
  await page.setContent(doc);
  const read = (): Promise<Record<string, string>> => page.evaluate(() => {
    const s = getComputedStyle(document.documentElement);
    return { bg: s.getPropertyValue("--dn-color-bg").trim(), text: s.getPropertyValue("--dn-color-text").trim(), surface: s.getPropertyValue("--dn-color-surface").trim(), scheme: s.colorScheme };
  });
  expect(await read()).toMatchObject({ bg: "#1E3A5F", text: "#FDF6E3", surface: "#18181D", scheme: "dark" });
  await page.evaluate(() => document.documentElement.setAttribute("data-dn-scheme", "light"));
  // The design's own values win; the rest of the theme and color-scheme follow the page.
  expect(await read()).toMatchObject({ bg: "#1E3A5F", text: "#FDF6E3", surface: "#FFFFFF", scheme: "light" });
});
