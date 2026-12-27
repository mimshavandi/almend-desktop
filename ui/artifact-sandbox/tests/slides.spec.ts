// Slides decks (ADR-0024 Amendment G, G1): drawn by our own code from checked data, in the deck's
// theme, with only the theme's bundled fonts.
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { SLIDE_THEMES, drawSlides, slidesFamilies, type SlideFamily, type SlideTheme } from "../src/slides-html";
// @ts-expect-error the built bundle has no types next to it; the exported names are the source's
import { artifactCsp, buildDocument, prepareDocument } from "../dist/index.js";
import { DECK } from "./slides-deck";
import { frame, instrumentHost, openDemo } from "./helpers";

type Prepare = (type: unknown, content: string, opts?: Record<string, unknown>) => Promise<{ html: string }>;
const prepare = prepareDocument as Prepare;
const deck = (extra: Record<string, unknown> = {}): string => JSON.stringify({ ...DECK, ...extra });

test.describe("a deck is drawn as escaped slides", () => {
  test("every layout and chart type, each slide labelled for assistive tech", () => {
    const { html, lang, title } = drawSlides(deck());
    expect(lang).toBe("en");
    expect(title).toBe("Acme Robotics: seed round");
    const n = DECK.slides.length;
    for (let i = 1; i <= n; i++) expect(html).toContain(`aria-label="Slide ${i} of ${n}"`);
    expect(html.match(/<section /g)?.length).toBe(n);
    for (const l of ["title", "section", "content", "two-columns", "comparison", "image-left", "image-right", "big-number", "quote", "agenda", "closing", "title-only"]) {
      expect(html, l).toContain(`class="slide l-${l}"`);
    }
    // Each chart is an SVG drawn here whose accessible name is its alt; tables have header cells.
    for (const s of DECK.slides) {
      const c = (s as { chart?: { alt: string } }).chart;
      if (c) expect(html).toContain(`<svg viewBox="0 0 `);
      if (c) expect(html).toContain(`role="img" aria-label="${c.alt.replace(/'/g, "&#39;")}"`);
    }
    expect(html.match(/<svg /g)?.length).toBe(4);
    expect(html.match(/<rect [^>]*rx="4"/g)?.length).toBe(3); // the bar chart's three bars
    expect(html).toContain("<polyline ");
    expect(html.match(/<path d="M/g)?.length).toBe(4); // the pie's four wedges
    expect(html).toContain('<th scope="col">Orders a day</th>');
    expect(html).toContain('role="img" aria-label="The Acme arm picking a box from a shelf"');
    expect(html).toContain('<h1 class="vh">Acme Robotics: seed round</h1>');
    // Notes aren't drawn on the slide.
    expect(html).not.toContain("20 minutes");
  });

  test("a chart with values too close for their size is drawn, not looped over forever", () => {
    // Adding a tick step to such a value rounds back to it; the axis must still end.
    const line = { type: "line", alt: "Flat", categories: ["a", "b"], series: [{ name: "n", values: [1, 1.0000000000000002] }] };
    const scatter = { type: "scatter", alt: "Far out", series: [{ name: "n", points: [[1e17, 1e17], [1e17 + 32, 1e17 + 32]] }] };
    for (const chart of [line, scatter]) {
      const { html } = drawSlides(deck({ slides: [{ id: "s1", layout: "content", title: "T", chart }] }));
      expect(html).toContain("<svg ");
      expect(html.length).toBeLessThan(100_000);
    }
  });

  test("a chart whose numbers can't be put on an axis is refused, never drawn with NaN", () => {
    const line = (values: number[]) => ({ type: "line", alt: "A", categories: values.map((_, i) => `c${i}`), series: [{ name: "n", values }] });
    const scatter = (points: number[][]) => ({ type: "scatter", alt: "A", series: [{ name: "n", points }] });
    for (const chart of [
      line([-1e308, 1e308]),
      line([0, 5e-324]),
      { ...line([1e308, -1e308]), type: "bar" },
      scatter([[-1e308, 0], [1e308, 1]]),
      scatter([[0, 0], [1, 5e-324]]),
    ]) {
      const draw = () => drawSlides(deck({ slides: [{ id: "s1", layout: "content", title: "T", chart }] }));
      expect(draw, JSON.stringify(chart)).toThrow("This deck can't be shown");
    }
    // A long series is measured by a loop, not a spread call that runs out of stack.
    const many = Array.from({ length: 200_000 }, (_, i) => i % 7);
    const { html } = drawSlides(deck({ slides: [{ id: "s1", layout: "content", title: "T", chart: line(many) }] }));
    expect(html).not.toContain("NaN");
  });

  test("hostile text in every place stays text", () => {
    const EVIL = `<script>alert(1)</script><img src=x onerror=alert(1)>"'&`;
    const evil = (v: unknown): unknown =>
      typeof v === "string" ? EVIL : Array.isArray(v) ? v.map(evil) : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, ["layout", "type", "asset", "id"].includes(k) ? x : evil(x)])) : v;
    const d = evil(DECK) as Record<string, unknown>;
    const { html, css, title } = drawSlides(JSON.stringify({ ...d, schema: DECK.schema, lang: "en", theme: "ink" }));
    const tags = [...html.matchAll(/<\/?([a-z0-9]+)((?:\s[^<>]*)?)\/?>/g)];
    const allowed = new Set(["h1", "h2", "h3", "p", "span", "div", "section", "ul", "ol", "li", "blockquote", "figure", "figcaption", "svg", "g", "rect", "line", "text", "polyline", "circle", "path", "table", "thead", "tbody", "tr", "th", "td"]);
    for (const [, name, attrs] of tags) {
      expect(allowed.has(name!), name).toBe(true);
      for (const [, attr] of (attrs ?? "").replace(/"[^"]*"/g, '""').matchAll(/\s([a-z-]+)=/g)) {
        expect(attr!.startsWith("on"), attr).toBe(false);
        expect(["href", "src", "xlink:href", "srcdoc"]).not.toContain(attr);
      }
    }
    expect(html.replace(/<[^<>]*>/g, "")).not.toMatch(/[<>"']/);
    expect(html).toContain("&#60;script&#62;alert(1)&#60;/script&#62;");
    expect(css).not.toContain("<");
    expect(title).toBe(EVIL);
  });

  test("anything not the stored shape is refused, with no deck text in the error", () => {
    const one = (slide: Record<string, unknown>) => deck({ title: "SECRET", slides: [{ id: "s1", ...slide }] });
    const bar = { type: "bar", alt: "SECRET", categories: ["a", "b"], series: [{ name: "SECRET", values: [1, 2] }] };
    const bad = [
      "not json",
      "[]",
      deck({ schema: "almend.slides/2", title: "SECRET" }),
      deck({ theme: "SECRET" }),
      deck({ theme: "toString" }),
      deck({ title: "SECRET", extra: 1 }),
      deck({ title: "SECRET", slides: [] }),
      deck({ title: "SECRET", lang: 5 }),
      one({ layout: "SECRET", title: "x" }),
      one({ layout: "title", title: "SECRET", bullets: ["x"] }),
      one({ layout: "title" }),
      one({ layout: "content", title: "SECRET" }),
      one({ layout: "content", title: "x", table: { header_rows: 1, rows: [["SECRET"]] }, chart: bar }),
      one({ layout: "content", title: "x", bullets: [{ text: "SECRET", sub: ["x"], style: "x" }] }),
      one({ layout: "content", title: "x", bullets: [] }),
      one({ layout: "content", title: "x", chart: { ...bar, alt: undefined } }),
      one({ layout: "content", title: "x", chart: { ...bar, type: "SECRET" } }),
      one({ layout: "content", title: "x", chart: { ...bar, series: [{ name: "x", values: [1] }] } }),
      one({ layout: "content", title: "x", chart: { ...bar, series: [{ name: "x", values: [1, "2"] }] } }),
      one({ layout: "content", title: "x", chart: { ...bar, type: "pie", series: [{ name: "x", values: [1, -2] }] } }),
      one({ layout: "content", title: "x", chart: { ...bar, type: "pie", series: [{ name: "x", values: [0, 0] }] } }),
      one({ layout: "content", title: "x", chart: { type: "scatter", alt: "x", series: [{ name: "x", points: [[1, 2, 3]] }] } }),
      one({ layout: "content", title: "x", chart: { type: "scatter", alt: "x", categories: ["a"], series: [{ name: "x", points: [[1, 2]] }] } }),
      one({ layout: "content", title: "x", table: { header_rows: 2, rows: [["SECRET"]] } }),
      one({ layout: "content", title: "x", table: { header_rows: 1, rows: [["a", "b"], ["SECRET"]] } }),
      one({ layout: "comparison", title: "x", left: { bullets: ["SECRET"] }, right: { heading: "x", bullets: ["y"] } }),
      one({ layout: "image-left", title: "x", image: { asset: "SECRET", alt: "x" } }),
      one({ layout: "image-left", title: "x", image: { asset: "a".repeat(64) } }),
      one({ layout: "agenda", title: "x", items: [{ text: "SECRET" }] }),
    ];
    for (const d of bad) {
      let msg = "";
      try {
        drawSlides(d);
      } catch (e) {
        msg = (e as Error).message;
      }
      expect(msg, d).toContain("can't be shown");
      expect(msg).not.toContain("SECRET");
    }
    expect(() => slidesFamilies(deck({ theme: "SECRET" }))).toThrow("can't be shown");
  });
});

// WCAG 2 contrast (ADR-0024 G.5): every theme's text, muted and accent on its background.
function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = Number.parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

test("every theme's text, muted text and accent are at least 4.5:1 on its background", () => {
  const themes: Record<string, SlideTheme> = SLIDE_THEMES;
  expect(Object.keys(themes)).toEqual(["paper", "ink", "editorial", "forest", "signal", "mist", "ledger", "bloom", "midnight", "terminal", "clear", "plum"]);
  // The ratios G.5's table states, so a colour can't change without the table.
  const stated: Record<string, string> = {
    paper: "18.0 / 8.6 / 5.5", ink: "16.1 / 9.4 / 8.5", editorial: "14.2 / 7.6 / 5.5", forest: "13.3 / 8.2 / 10.1",
    signal: "19.6 / 10.8 / 5.2", mist: "14.1 / 7.1 / 5.2", ledger: "15.0 / 7.3 / 5.8", bloom: "13.9 / 7.5 / 5.9",
    midnight: "15.7 / 8.8 / 12.3", terminal: "15.9 / 9.4 / 11.6", clear: "18.9 / 11.2 / 6.6", plum: "15.4 / 9.4 / 9.8",
  };
  for (const [name, t] of Object.entries(themes)) {
    for (const role of ["text", "muted", "accent"] as const) {
      expect(contrast(t[role], t.bg), `${name} ${role}`).toBeGreaterThanOrEqual(4.5);
    }
    (stated[name] as string).split(" / ").forEach((v, i) => {
      const role = (["text", "muted", "accent"] as const)[i] as "text";
      // Within rounding of the table's one decimal.
      expect(Math.abs(contrast(t[role], t.bg) - Number(v)), `${name} ${role}`).toBeLessThan(0.08);
    });
  }
});

// The files each family ships (G.5a) and the stylesheets that declare them.
const FONTS: Record<SlideFamily, { pkg: string; family: string; files: string[] }> = {
  inter: { pkg: "@fontsource-variable/inter", family: "Inter Variable", files: ["inter-latin-wght-normal", "inter-latin-wght-italic", "inter-latin-ext-wght-normal"] },
  "source-serif-4": { pkg: "@fontsource-variable/source-serif-4", family: "Source Serif 4 Variable", files: ["source-serif-4-latin-wght-normal", "source-serif-4-latin-wght-italic", "source-serif-4-latin-ext-wght-normal"] },
  "ibm-plex-sans": { pkg: "@fontsource-variable/ibm-plex-sans", family: "IBM Plex Sans Variable", files: ["ibm-plex-sans-latin-wght-normal", "ibm-plex-sans-latin-wght-italic", "ibm-plex-sans-latin-ext-wght-normal"] },
  "ibm-plex-serif": {
    pkg: "@fontsource/ibm-plex-serif",
    family: "IBM Plex Serif",
    files: ["ibm-plex-serif-latin-400-normal", "ibm-plex-serif-latin-400-italic", "ibm-plex-serif-latin-600-normal", "ibm-plex-serif-latin-600-italic", "ibm-plex-serif-latin-ext-400-normal", "ibm-plex-serif-latin-ext-600-normal"],
  },
  fraunces: { pkg: "@fontsource-variable/fraunces", family: "Fraunces Variable", files: ["fraunces-latin-wght-normal", "fraunces-latin-wght-italic", "fraunces-latin-ext-wght-normal"] },
  "space-grotesk": { pkg: "@fontsource-variable/space-grotesk", family: "Space Grotesk Variable", files: ["space-grotesk-latin-wght-normal", "space-grotesk-latin-ext-wght-normal"] },
  "atkinson-hyperlegible-next": {
    pkg: "@fontsource-variable/atkinson-hyperlegible-next",
    family: "Atkinson Hyperlegible Next Variable",
    files: ["atkinson-hyperlegible-next-latin-wght-normal", "atkinson-hyperlegible-next-latin-wght-italic", "atkinson-hyperlegible-next-latin-ext-wght-normal"],
  },
  "jetbrains-mono": { pkg: "@fontsource-variable/jetbrains-mono", family: "JetBrains Mono Variable", files: ["jetbrains-mono-latin-wght-normal", "jetbrains-mono-latin-wght-italic", "jetbrains-mono-latin-ext-wght-normal"] },
};
const pkgDir = (pkg: string) => join(dirname(fileURLToPath(import.meta.url)), "..", "node_modules", pkg);
/** The package's own rule for a file, from any of its stylesheets. */
function packageRule(pkg: string, file: string): string {
  const css = readdirSync(pkgDir(pkg))
    .filter((f) => f.endsWith(".css"))
    .map((f) => readFileSync(join(pkgDir(pkg), f), "utf8"))
    .join("\n");
  const rule = (css.match(/@font-face\s*\{[^}]*\}/g) ?? []).find((r) => r.includes(`url(./files/${file}.woff2)`));
  if (!rule) throw new Error(`no rule for ${file}`);
  return rule;
}

test("a deck carries its theme's font families only, each file unmodified with the package's own rule", async () => {
  let all = 0;
  for (const [name, t] of Object.entries(SLIDE_THEMES) as [string, SlideTheme][]) {
    const { html } = await prepare({ kind: "slides" }, deck({ theme: name }));
    const fonts = /<style id="dn-fonts">([^<]*)<\/style>/.exec(html)?.[1] ?? "";
    const rules = fonts.match(/@font-face\s*\{[^}]*\}/g) ?? [];
    const families = [...new Set([t.head, t.body])];
    const expected = families.flatMap((f) => FONTS[f].files.map((file) => ({ f, file })));
    expect(rules.length, name).toBe(expected.length);
    let bytes = 0;
    for (const { f, file } of expected) {
      const data = readFileSync(join(pkgDir(FONTS[f].pkg), "files", `${file}.woff2`));
      const url = `data:font/woff2;base64,${data.toString("base64")}`;
      const rule = rules.find((r) => r.includes(url));
      expect(rule, `${name}: ${file}`).toBeDefined();
      expect(rule).toBe(packageRule(FONTS[f].pkg, file).replace(`url(./files/${file}.woff2)`, `url(${url})`));
      expect(rule).toContain(`font-family: '${FONTS[f].family}'`);
      bytes += data.length;
    }
    // About 250 KB at most for a theme's two families (G.5a).
    expect(bytes, name).toBeLessThan(330 * 1024);
    all = Math.max(all, bytes);
    // The frame's CSP is the same as every other artifact's: fonts only from data:.
    expect(html).toContain(`content="${artifactCsp(false).replace(/'/g, "&#39;")}"`);
    expect(html.match(/<script/g)?.length, name).toBe(1); // the bridge, nothing of the deck's
  }
  expect(all).toBeGreaterThan(0);
});

test("a deck's document needs its fonts and the page follows the app's theme", () => {
  const rt = { bridge: "/*bridge*/" };
  expect(() => (buildDocument as (...a: unknown[]) => string)({ kind: "slides" }, deck(), rt, { nonce: "n" })).toThrow("missing fonts");
  const dark = (buildDocument as (...a: unknown[]) => string)({ kind: "slides" }, deck(), rt, { nonce: "n", fonts: "", theme: "dark" });
  expect(dark).toContain('<html lang="en">');
  expect(dark).toContain("<title>Acme Robotics: seed round</title>");
  expect(dark).toContain("color-scheme:dark");
  expect(dark).toContain("background: #FFFFFF"); // the slides stay Paper
});

test("a deck is shown in the frame with its theme's fonts loaded, and its text never runs", async ({ page }) => {
  await openDemo(page);
  await instrumentHost(page);
  const evil = "<img src=x onerror=\"parent.postMessage({probe:'ran'},'*')\"><script>parent.postMessage({probe:'ran'},'*')</script>";
  const d = { ...DECK, theme: "editorial", slides: [{ id: "s0", layout: "quote", quote: evil }, ...DECK.slides] };
  await page.evaluate((c) => window.dnDemo.show({ kind: "slides" }, c), JSON.stringify(d));
  const f = frame(page);
  await expect(f.locator("section.slide")).toHaveCount(d.slides.length);
  await expect(f.getByRole("region", { name: `Slide 2 of ${d.slides.length}` })).toContainText("Acme Robotics");
  await expect(f.locator(".q").first()).toContainText("<script>");
  await expect(f.locator("img")).toHaveCount(0);
  await expect(f.locator("html")).toHaveAttribute("lang", "en");
  await expect(f.locator("section.slide").first()).toHaveCSS("background-color", "rgb(247, 243, 236)");
  await expect
    .poll(() => f.locator("html").evaluate(async () => {
      await document.fonts.ready;
      return [...new Set([...document.fonts].filter((x) => x.status === "loaded").map((x) => x.family))].sort();
    }))
    .toEqual(["Inter Variable", "Source Serif 4 Variable"]);
  await expect(f.getByRole("img", { name: "Revenue rose from 120 in 2024 to 410 in 2025, with 1,250 forecast for 2026" })).toBeVisible();
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => (window as unknown as { __probes?: unknown[] }).__probes ?? [])).toEqual([]);
});
