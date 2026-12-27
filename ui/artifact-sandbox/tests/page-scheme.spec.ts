// A page that draws itself light inside the dark app, or dark inside the light app, gets native
// controls and inherited text in its own scheme, without styling each control (#1685).
import { expect, test, type FrameLocator, type Locator, type Page } from "@playwright/test";
import { frame, show } from "./helpers";

const CONTROLS = `<p>Income <input id="num" type="number" value="52000"></p>
<p><select id="sel"><option>Single</option><option>Married</option></select></p>
<p><label><input id="box" type="checkbox"> Church tax</label> <label><input id="radio" type="radio" name="r"> Yes</label></p>
<p><input id="range" type="range" min="0" max="10" value="3"></p>
<p id="plain">Text with no colour of its own.</p>`;

const LIGHT_HTML = `<style>body{background:#ffffff}</style><h1 style="color:#111827">Income tax</h1>${CONTROLS}`;
const DARK_HTML = `<style>body{background:#0f172a}</style><h1 style="color:#f8fafc">Income tax</h1>${CONTROLS}`;
// The owner's balance sheet: Tailwind, a white card on the frame's own page, cells with no colour.
const LIGHT_TAILWIND = `import "tailwindcss";
export default function App() {
  return <div className="max-w-xl mx-auto bg-white rounded-lg shadow p-6">
    <h1 className="text-2xl font-bold text-gray-900">Balance sheet</h1>
    <table className="w-full"><tbody><tr className="border-b border-gray-200"><td id="cell" className="py-2">Cash</td><td className="py-2 text-right">$125,000</td></tr></tbody></table>
    <label><input id="box" type="checkbox" /> Audited</label>
    <input id="range" type="range" min="0" max="10" defaultValue="3" />
    <select id="sel"><option>2026</option></select>
  </div>;
}`;
const DARK_TAILWIND = `import "tailwindcss";
export default function App() {
  return <div className="min-h-screen bg-slate-900 p-6">
    <h1 className="text-2xl font-bold text-white">Budget</h1>
    <p id="cell">Rent</p>
    <label><input id="box" type="checkbox" /> Paid</label>
    <input id="range" type="range" min="0" max="10" defaultValue="3" />
    <select id="sel"><option>2026</option></select>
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

/** The colour painted behind an element: its own or the nearest ancestor's opaque background. */
async function textAndGround(f: FrameLocator, sel: string): Promise<[string, string]> {
  return f.locator(sel).evaluate((el) => {
    let e: Element | null = el;
    let bg = "rgb(255, 255, 255)";
    // As sRGB, whatever the colour space (Tailwind writes oklch).
    const g = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true }) as CanvasRenderingContext2D;
    const srgb = (c: string): [string, number] => {
      g.clearRect(0, 0, 1, 1);
      g.fillStyle = c;
      g.fillRect(0, 0, 1, 1);
      const d = g.getImageData(0, 0, 1, 1).data;
      return [`rgb(${d[0]}, ${d[1]}, ${d[2]})`, d[3] as number];
    };
    while (e) {
      const [c, a] = srgb(getComputedStyle(e).backgroundColor);
      if (a >= 250) { bg = c; break; }
      e = e.parentElement;
    }
    return [srgb(getComputedStyle(el).color)[0], bg] as [string, string];
  });
}
const scheme = (f: FrameLocator, sel: string): Promise<string> => f.locator(sel).evaluate((el) => getComputedStyle(el).colorScheme);

/** Share of a control's pixels that are dark grey, the colour of a native control drawn dark. */
async function darkGrey(page: Page, control: Locator): Promise<number> {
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
      let n = 0;
      for (let i = 0; i < px.length; i += 4) {
        const [r, gr, b] = [px[i] as number, px[i + 1] as number, px[i + 2] as number];
        if (Math.max(r, gr, b) < 100 && Math.max(r, gr, b) - Math.min(r, gr, b) < 24) n++;
      }
      return n / (px.length / 4);
    }, png);
  } finally {
    await blank.close();
  }
}

const cases = [
  { name: "a light html page in the dark app", theme: "dark", type: { kind: "html" }, src: LIGHT_HTML, want: "light", text: "#plain" },
  { name: "a light Tailwind page in the dark app", theme: "dark", type: { kind: "react" }, src: LIGHT_TAILWIND, want: "light", text: "#cell" },
  { name: "a dark html page in the light app", theme: "light", type: { kind: "html" }, src: DARK_HTML, want: "dark", text: "#plain" },
  { name: "a dark Tailwind page in the light app", theme: "light", type: { kind: "react" }, src: DARK_TAILWIND, want: "dark", text: "#cell" },
  { name: "a page drawn with the tokens in the dark app", theme: "dark", type: { kind: "html" }, src: TOKENS_HTML, want: "dark", text: "#plain" },
  { name: "a page drawn with the tokens in the light app", theme: "light", type: { kind: "html" }, src: TOKENS_HTML, want: "light", text: "#plain" },
] as const;

for (const c of cases) {
  test(`${c.name}: controls and text follow the page (${c.want})`, async ({ page }) => {
    await page.goto(`/demo/index.html?theme=${c.theme}`);
    await show(page, c.type, c.src);
    const f = frame(page);
    await expect(f.locator("#range")).toBeVisible();
    for (const sel of ["#box", "#range", "#sel"]) await expect.poll(() => scheme(f, sel), sel).toBe(c.want);
    if (c.type.kind === "html") for (const sel of ["#num", "#radio"]) expect(await scheme(f, sel), sel).toBe(c.want);
    const [fg, bg] = await textAndGround(f, c.text);
    expect(ratio(fg, bg), `${c.text}: ${fg} on ${bg}`).toBeGreaterThanOrEqual(4.5);
    // Drawn, not only computed: an unchecked box and a range track are not dark grey on a light page.
    if (c.want === "light") {
      for (const sel of ["#box", "#range"]) expect(await darkGrey(page, f.locator(sel)), sel).toBeLessThan(0.1);
    }
  });
}

test("the page's scheme follows a page that changes its look after it loads", async ({ page }) => {
  await page.goto("/demo/index.html?theme=dark");
  await show(page, { kind: "html" }, `${CONTROLS}<script>setTimeout(() => { document.body.style.background = "#ffffff"; }, 300);</script>`);
  const f = frame(page);
  await expect.poll(() => scheme(f, "#box")).toBe("dark");
  await expect.poll(() => scheme(f, "#box")).toBe("light");
});
