// Draws a slides deck (ADR-0024 Amendment G, `almend.slides/1`) as a page of slides, one under
// another. As for typed documents (doc-html.ts), the data has been checked by the host and is
// still escaped here: every string reaches the page through `escapeHtml`, charts are SVG drawn by
// this code, and nothing from the deck becomes markup, a style, a link or a script. A deck that
// isn't the stored shape is refused, not repaired.

import { escapeHtml } from "./escape";

const SCHEMA = "almend.slides/1";

/** The eight bundled font families (G.5a). */
export type SlideFamily =
  | "inter"
  | "source-serif-4"
  | "ibm-plex-sans"
  | "ibm-plex-serif"
  | "fraunces"
  | "space-grotesk"
  | "atkinson-hyperlegible-next"
  | "jetbrains-mono";

/** Each family's CSS name (its Fontsource package's) and the generic family for other scripts. */
const FAMILY_CSS: Record<SlideFamily, string> = {
  inter: "'Inter Variable', sans-serif",
  "source-serif-4": "'Source Serif 4 Variable', serif",
  "ibm-plex-sans": "'IBM Plex Sans Variable', sans-serif",
  "ibm-plex-serif": "'IBM Plex Serif', serif",
  fraunces: "'Fraunces Variable', serif",
  "space-grotesk": "'Space Grotesk Variable', sans-serif",
  "atkinson-hyperlegible-next": "'Atkinson Hyperlegible Next Variable', sans-serif",
  "jetbrains-mono": "'JetBrains Mono Variable', monospace",
};

export interface SlideTheme {
  bg: string;
  text: string;
  muted: string;
  accent: string;
  head: SlideFamily;
  body: SlideFamily;
  /** Weight of titles and of quotes. */
  titleWeight: number;
  quoteWeight: number;
  /** `clear`: body text a step larger. */
  larger?: true;
}

/** The twelve themes, exactly as G.5's table. */
export const SLIDE_THEMES = {
  paper: { bg: "#FFFFFF", text: "#16161D", muted: "#4B4B58", accent: "#5658DD", head: "inter", body: "inter", titleWeight: 650, quoteWeight: 500 },
  ink: { bg: "#111115", text: "#EDEDF2", muted: "#B6B6C2", accent: "#A1AAEF", head: "inter", body: "inter", titleWeight: 650, quoteWeight: 500 },
  editorial: { bg: "#F7F3EC", text: "#2B2118", muted: "#5C4A3C", accent: "#A3461F", head: "source-serif-4", body: "inter", titleWeight: 600, quoteWeight: 400 },
  forest: { bg: "#0F2A22", text: "#E8F1EC", muted: "#A9C4B8", accent: "#4DEABE", head: "space-grotesk", body: "inter", titleWeight: 650, quoteWeight: 500 },
  signal: { bg: "#FFFFFF", text: "#0B0B0F", muted: "#3D3D46", accent: "#C2410C", head: "inter", body: "inter", titleWeight: 800, quoteWeight: 700 },
  mist: { bg: "#EEF1F6", text: "#14213D", muted: "#44506A", accent: "#2B5FC7", head: "ibm-plex-sans", body: "ibm-plex-sans", titleWeight: 600, quoteWeight: 500 },
  ledger: { bg: "#FBFAF7", text: "#1C2430", muted: "#4A5463", accent: "#0F6E6E", head: "ibm-plex-serif", body: "ibm-plex-sans", titleWeight: 600, quoteWeight: 400 },
  bloom: { bg: "#FFF4F1", text: "#3A1E2B", muted: "#6B4553", accent: "#B3264F", head: "fraunces", body: "atkinson-hyperlegible-next", titleWeight: 650, quoteWeight: 500 },
  midnight: { bg: "#0B1020", text: "#E6EAF5", muted: "#A9B1C7", accent: "#FFC857", head: "space-grotesk", body: "inter", titleWeight: 700, quoteWeight: 500 },
  terminal: { bg: "#0E1311", text: "#D8F3E3", muted: "#9DBFAC", accent: "#5BE49B", head: "jetbrains-mono", body: "inter", titleWeight: 700, quoteWeight: 500 },
  clear: { bg: "#FFFFFF", text: "#111111", muted: "#3B3B3B", accent: "#0055CC", head: "atkinson-hyperlegible-next", body: "atkinson-hyperlegible-next", titleWeight: 700, quoteWeight: 600, larger: true },
  plum: { bg: "#1A1226", text: "#F1EAF7", muted: "#C3B5D1", accent: "#E7A6FF", head: "fraunces", body: "inter", titleWeight: 600, quoteWeight: 400 },
} as const satisfies Record<string, SlideTheme>;

export type SlideThemeName = keyof typeof SLIDE_THEMES;

type Json = unknown;
type Obj = Record<string, Json>;

const bad = (): never => {
  throw new Error("not a deck");
};
function obj(v: Json): Obj {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Obj) : bad();
}
function arr(v: Json, min = 1): Json[] {
  return Array.isArray(v) && v.length >= min ? v : bad();
}
function str(v: Json): string {
  return typeof v === "string" ? v : bad();
}
function num(v: Json): number {
  return typeof v === "number" && Number.isFinite(v) ? v : bad();
}
/** The object, if it has no field outside `allowed`. */
function only(v: Json, allowed: readonly string[]): Obj {
  const o = obj(v);
  for (const k of Object.keys(o)) if (!allowed.includes(k)) bad();
  return o;
}
const text = (v: Json): string => escapeHtml(str(v));

function parse(content: string): { root: Obj; theme: SlideTheme } {
  let root: Obj;
  try {
    root = only(JSON.parse(content), ["schema", "lang", "title", "theme", "slides"]);
    if (root.schema !== SCHEMA) bad();
    const name = str(root.theme);
    if (!Object.hasOwn(SLIDE_THEMES, name)) bad();
    return { root, theme: SLIDE_THEMES[name as SlideThemeName] };
  } catch {
    throw new Error("This deck can't be shown. It may have been made with a newer version of Almend.");
  }
}

/** The deck's theme's font families (one or two), which the page must be given. Throws like `drawSlides`. */
export function slidesFamilies(content: string): SlideFamily[] {
  const { theme } = parse(content);
  return theme.head === theme.body ? [theme.head] : [theme.head, theme.body];
}

export interface DrawnSlides {
  /** Goes in `<html lang>`; escaped by the caller. */
  lang: string;
  title: string;
  /** The theme's colours and fonts, and the layouts. */
  css: string;
  /** The `<main>` body. */
  html: string;
}

export function drawSlides(content: string): DrawnSlides {
  const { root, theme } = parse(content);
  try {
    const lang = str(root.lang);
    const title = str(root.title);
    const fmt = new Intl.NumberFormat(lang, { maximumFractionDigits: 2 });
    const slides = arr(root.slides);
    const body = slides
      .map((s, i) => {
        const o = obj(s);
        str(o.id);
        if (o.notes !== undefined) str(o.notes);
        const layout = str(o.layout);
        const fields = Object.hasOwn(LAYOUTS, layout) ? LAYOUTS[layout as Layout] : bad();
        only(o, ["id", "layout", "notes", ...fields]);
        const ctx: Ctx = { theme, fmt };
        const foot = FOOTED.has(layout as Layout)
          ? `<div class="foot" aria-hidden="true"><span>${escapeHtml(title)}</span><span>${i + 1}</span></div>`
          : "";
        return `<section class="slide l-${layout}" aria-label="Slide ${i + 1} of ${slides.length}"><div class="in">${draw(layout as Layout, o, ctx)}</div>${foot}</section>`;
      })
      .join("");
    return { lang, title, css: themeCss(theme), html: `<h1 class="vh">${escapeHtml(title)}</h1>${body}` };
  } catch {
    throw new Error("This deck can't be shown. It may have been made with a newer version of Almend.");
  }
}

/** Each layout's own fields (the format file's table). */
const LAYOUTS = {
  title: ["title", "subtitle"],
  section: ["title", "subtitle"],
  content: ["title", "bullets", "table", "chart"],
  "two-columns": ["title", "left", "right"],
  comparison: ["title", "left", "right"],
  "image-left": ["title", "image", "bullets"],
  "image-right": ["title", "image", "bullets"],
  "big-number": ["value", "label", "source"],
  quote: ["quote", "by"],
  agenda: ["title", "items"],
  closing: ["title", "subtitle"],
  "title-only": ["title"],
} as const;
type Layout = keyof typeof LAYOUTS;

/** Layouts that carry the deck's title and the slide's number at the foot. */
const FOOTED = new Set<Layout>(["content", "two-columns", "comparison", "image-left", "image-right", "agenda", "title-only"]);

interface Ctx {
  theme: SlideTheme;
  fmt: Intl.NumberFormat;
}

const heading = (v: Json): string => `<h2 class="ttl">${text(v)}</h2>`;
const optional = (v: Json, cls: string): string => (v === undefined ? "" : `<p class="${cls}">${text(v)}</p>`);

function draw(layout: Layout, s: Obj, ctx: Ctx): string {
  switch (layout) {
    case "title":
    case "closing":
      return `<div class="rule"></div>${heading(s.title)}${optional(s.subtitle, "sub")}`;
    case "section":
      return `${heading(s.title)}${optional(s.subtitle, "sub")}<div class="rule"></div>`;
    case "content": {
      const parts = [s.bullets, s.table, s.chart].filter((x) => x !== undefined).length;
      if (s.table !== undefined) {
        if (parts !== 1) bad();
        return `${heading(s.title)}${table(s.table)}`;
      }
      if (s.chart !== undefined && s.bullets !== undefined) {
        return `${heading(s.title)}<div class="chartrow">${bullets(s.bullets)}${chart(s.chart, 920, ctx)}</div>`;
      }
      if (s.chart !== undefined) return `${heading(s.title)}<div class="chartrow">${chart(s.chart, 1650, ctx)}</div>`;
      if (s.bullets !== undefined) return `${heading(s.title)}${bullets(s.bullets)}`;
      return bad();
    }
    case "two-columns":
    case "comparison": {
      const need = layout === "comparison";
      return `${heading(s.title)}<div class="cols">${column(s.left, need)}${column(s.right, need)}</div>`;
    }
    case "image-left":
    case "image-right": {
      const words = `<div>${heading(s.title)}${s.bullets === undefined ? "" : bullets(s.bullets)}</div>`;
      const pic = image(s.image);
      return layout === "image-left" ? `${pic}${words}` : `${words}${pic}`;
    }
    case "big-number":
      return `<p class="val">${text(s.value)}</p><p class="lab">${text(s.label)}</p>${optional(s.source, "src")}`;
    case "quote":
      return `<blockquote><p class="q">${text(s.quote)}</p>${optional(s.by, "by")}</blockquote>`;
    case "agenda":
      return `${heading(s.title)}<ol class="agenda">${arr(s.items)
        .map((i) => `<li>${text(i)}</li>`)
        .join("")}</ol>`;
    case "title-only":
      return s.title === undefined ? "" : heading(s.title);
  }
}

function bullets(v: Json): string {
  const items = arr(v).map((b) => {
    if (typeof b === "string") return `<li>${escapeHtml(b)}</li>`;
    const o = only(b, ["text", "sub"]);
    const sub = o.sub === undefined ? "" : `<ul>${arr(o.sub).map((x) => `<li>${text(x)}</li>`).join("")}</ul>`;
    return `<li>${text(o.text)}${sub}</li>`;
  });
  return `<ul>${items.join("")}</ul>`;
}

function column(v: Json, needHeading: boolean): string {
  const o = only(v, ["heading", "bullets"]);
  if (needHeading && o.heading === undefined) bad();
  return `<div>${o.heading === undefined ? "" : `<h3>${text(o.heading)}</h3>`}${bullets(o.bullets)}</div>`;
}

function image(v: Json): string {
  const o = only(v, ["asset", "alt"]);
  if (!/^[0-9a-f]{64}$/.test(str(o.asset))) bad();
  // As in typed documents, the picture's bytes aren't sent into the frame yet: a labelled box
  // stands in, with the alt text a reader would get.
  return `<div class="pic" role="img" aria-label="${text(o.alt)}"><span aria-hidden="true">Picture</span></div>`;
}

function table(v: Json): string {
  const o = only(v, ["header_rows", "rows"]);
  if (o.header_rows !== 0 && o.header_rows !== 1) bad();
  const rows = arr(o.rows).map((r) => arr(r).map(str));
  if (rows.some((r) => r.length !== rows[0]?.length)) bad();
  const tr = (r: string[], tag: string) =>
    `<tr>${r.map((c) => `<${tag}${tag === "th" ? ' scope="col"' : ""}>${escapeHtml(c)}</${tag}>`).join("")}</tr>`;
  const head = o.header_rows === 1 ? `<thead>${tr(rows[0] as string[], "th")}</thead>` : "";
  return `<table>${head}<tbody>${rows.slice(o.header_rows as number).map((r) => tr(r, "td")).join("")}</tbody></table>`;
}

// Charts: SVG in the stage's own units (1 unit = 1 px of the 1920 × 1080 stage), sized in `cqw`
// so it scales with the slide. The `alt` is the chart's accessible name; the drawing is hidden
// from assistive tech behind it.

const CHART_H = 520;
const FS = 26;

/** Series colours from the theme: accent, text and muted, then the same, lighter. */
function paint(t: SlideTheme, i: number, as: "fill" | "stroke"): string {
  const base = [t.accent, t.text, t.muted][i % 3];
  const opacity = [1, 0.6, 0.36, 0.18][Math.floor(i / 3) % 4];
  return `${as}="${base}" ${as}-opacity="${opacity}"`;
}

/** Evenly spaced round values covering [lo, hi]. */
function ticks(lo: number, hi: number): number[] {
  // A range too small for the numbers' size is drawn as one value: adding such a step can round
  // back to the same number, and a loop over it would never end.
  if (hi - lo <= Math.max(Math.abs(lo), Math.abs(hi)) * 1e-9) {
    [lo, hi] = lo === 0 && hi === 0 ? [0, 1] : [Math.min(0, lo), Math.max(0, hi)];
  }
  const raw = (hi - lo) / 5;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const f = raw / mag;
  const step = (f >= 7.5 ? 10 : f >= 3.5 ? 5 : f >= 1.5 ? 2 : 1) * mag;
  const start = Math.floor(lo / step) * step;
  // At most a dozen ticks by construction; counted, not stepped, so rounding can't stall it.
  const n = Math.min(MAX_TICKS, Math.round((Math.ceil(hi / step) * step - start) / step));
  const out: number[] = [];
  for (let k = 0; k <= n; k++) out.push(Number((start + k * step).toPrecision(12)));
  return out;
}

const MAX_TICKS = 12;

/**
 * The ticks of an axis over [lo, hi], or a refusal when none can be drawn: a span that isn't a
 * finite number (±1e308) or too small to step through (5e-324) would put NaN in the drawing.
 */
function axisTicks(lo: number, hi: number): number[] {
  const ts = ticks(lo, hi);
  if (!Number.isFinite(hi - lo) || ts.length < 2 || !ts.every(Number.isFinite) || ts[0] === ts[ts.length - 1]) {
    throw new Error("a chart's numbers can't be drawn on an axis");
  }
  return ts;
}

/** The smallest and largest of `xs`, by a loop: a spread call overflows the stack on long lists. */
function extent(xs: readonly number[]): [number, number] {
  let lo = Infinity;
  let hi = -Infinity;
  for (const x of xs) {
    if (x < lo) lo = x;
    if (x > hi) hi = x;
  }
  return [lo, hi];
}

const r1 = (n: number): string => String(Math.round(n * 10) / 10);
/** A rough width of a label, for room and rotation (the SVG can't measure). */
const textWidth = (s: string, size = FS): number => s.length * size * 0.56;

function label(x: number, y: number, s: string, anchor: "start" | "middle" | "end", fill: string, extra = ""): string {
  return `<text x="${r1(x)}" y="${r1(y)}" text-anchor="${anchor}" fill="${fill}"${extra}>${escapeHtml(s)}</text>`;
}

/** A key of the series names, in rows across the top; and its height. */
function legend(names: string[], w: number, t: SlideTheme): { svg: string; h: number } {
  if (names.length < 2) return { svg: "", h: 0 };
  let x = 0;
  let y = 0;
  const svg = names
    .map((n, i) => {
      const width = 40 + textWidth(n);
      if (x > 0 && x + width > w) [x, y] = [0, y + 44];
      const at = x;
      x += width + 36;
      return `<rect x="${r1(at)}" y="${y + 4}" width="28" height="28" rx="6" ${paint(t, i, "fill")}/>${label(at + 40, y + 28, n, "start", t.muted)}`;
    })
    .join("");
  return { svg, h: y + 60 };
}

function chart(v: Json, w: number, ctx: Ctx): string {
  const c = obj(v);
  const type = str(c.type);
  const fields = type === "scatter" ? ["type", "title", "alt", "series"] : ["type", "title", "alt", "categories", "series"];
  only(c, fields);
  const alt = text(c.alt);
  let body: string;
  switch (type) {
    case "bar":
    case "line":
      body = categorical(type, c, w, ctx);
      break;
    case "pie":
      body = pie(c, w, ctx);
      break;
    case "scatter":
      body = scatter(c, w, ctx);
      break;
    default:
      return bad();
  }
  const cap = c.title === undefined ? "" : `<figcaption class="ct">${text(c.title)}</figcaption>`;
  return (
    `<figure class="chart">${cap}<svg viewBox="0 0 ${w} ${CHART_H}" style="width:${r1(w / 19.2)}cqw;height:${r1(CHART_H / 19.2)}cqw" role="img" aria-label="${alt}">` +
    `<g font-size="${FS}" aria-hidden="true">${body}</g></svg></figure>`
  );
}

function series(c: Obj, n: number): { name: string; values: number[] }[] {
  return arr(c.series).map((s) => {
    const o = only(s, ["name", "values"]);
    const values = arr(o.values).map(num);
    if (values.length !== n) bad();
    return { name: str(o.name), values };
  });
}

/** A value axis down the left with faint grid lines; returns the scale and where the plot starts. */
function valueAxis(lo: number, hi: number, top: number, bottom: number, w: number, ctx: Ctx, includeZero: boolean) {
  const ts = axisTicks(includeZero ? Math.min(0, lo) : lo, includeZero ? Math.max(0, hi) : hi);
  const min = ts[0] as number;
  const max = ts[ts.length - 1] as number;
  const y = (v: number) => bottom - ((v - min) / (max - min)) * (bottom - top);
  const left = extent(ts.map((t) => textWidth(ctx.fmt.format(t))))[1] + 20;
  const svg = ts
    .map(
      (t) =>
        `<line x1="${r1(left)}" x2="${w}" y1="${r1(y(t))}" y2="${r1(y(t))}" stroke="${ctx.theme.muted}" stroke-opacity="${t === 0 ? 0.9 : 0.25}" stroke-width="2"/>` +
        label(left - 14, y(t) + 9, ctx.fmt.format(t), "end", ctx.theme.muted),
    )
    .join("");
  return { y, left, svg };
}

function categorical(type: "bar" | "line", c: Obj, w: number, ctx: Ctx): string {
  const t = ctx.theme;
  const cats = arr(c.categories).map(str);
  const ss = series(c, cats.length);
  const all = ss.flatMap((s) => s.values);
  const key = legend(ss.map((s) => s.name), w, t);
  const top = key.h + 44;
  const band0 = w / cats.length;
  const rotate = cats.some((k) => textWidth(k, 24) > band0 * 0.95);
  const bottom = CHART_H - (rotate ? Math.min(150, extent(cats.map((k) => textWidth(k, 24)))[1] * 0.6 + 30) : 44);
  const axis = valueAxis(...extent(all), top, bottom, w, ctx, type === "bar");
  const band = (w - axis.left) / cats.length;
  const cx = (i: number) => axis.left + band * (i + 0.5);
  const xs = cats
    .map((k, i) =>
      rotate
        ? label(cx(i), bottom + 30, k, "end", t.muted, ` font-size="24" transform="rotate(-35 ${r1(cx(i))} ${r1(bottom + 30)})"`)
        : label(cx(i), bottom + 34, k, "middle", t.muted, ' font-size="24"'),
    )
    .join("");
  let marks = "";
  if (type === "bar") {
    const inner = band * 0.72;
    const bw = inner / ss.length;
    const zero = axis.y(0);
    ss.forEach((s, j) => {
      s.values.forEach((v, i) => {
        const x = cx(i) - inner / 2 + bw * j + 3;
        const y = axis.y(v);
        marks += `<rect x="${r1(x)}" y="${r1(Math.min(y, zero))}" width="${r1(Math.max(1, bw - 6))}" height="${r1(Math.abs(zero - y))}" rx="4" ${paint(t, j, "fill")}/>`;
        if (ss.length === 1 && cats.length <= 12) marks += label(x + (bw - 6) / 2, (v >= 0 ? y : zero) - 12, ctx.fmt.format(v), "middle", t.text);
      });
    });
  } else {
    ss.forEach((s, j) => {
      const pts = s.values.map((v, i) => `${r1(cx(i))},${r1(axis.y(v))}`);
      marks += `<polyline points="${pts.join(" ")}" fill="none" ${paint(t, j, "stroke")} stroke-width="6" stroke-linejoin="round" stroke-linecap="round"/>`;
      marks += s.values.map((v, i) => `<circle cx="${r1(cx(i))}" cy="${r1(axis.y(v))}" r="8" ${paint(t, j, "fill")}/>`).join("");
    });
  }
  return `${key.svg}${axis.svg}${marks}${xs}`;
}

function pie(c: Obj, w: number, ctx: Ctx): string {
  const t = ctx.theme;
  const cats = arr(c.categories).map(str);
  const ss = series(c, cats.length);
  const s = ss.length === 1 ? (ss[0] as { values: number[] }) : bad();
  if (s.values.some((v) => v < 0)) bad();
  const total = s.values.reduce((a, b) => a + b, 0);
  if (total <= 0) bad();
  const r = CHART_H / 2 - 10;
  const cx = r + 10;
  const cy = CHART_H / 2;
  let angle = -Math.PI / 2;
  const at = (a: number): string => `${r1(cx + r * Math.cos(a))} ${r1(cy + r * Math.sin(a))}`;
  const wedges = s.values
    .map((v, i) => {
      if (v === 0) return "";
      const sweep = (v / total) * Math.PI * 2;
      const from = angle;
      angle += sweep;
      const look = `${paint(t, i, "fill")} stroke="${t.bg}" stroke-width="4"`;
      if (v === total) return `<circle cx="${cx}" cy="${cy}" r="${r}" ${look}/>`;
      return `<path d="M${cx} ${cy}L${at(from)}A${r} ${r} 0 ${sweep > Math.PI ? 1 : 0} 1 ${at(angle)}Z" ${look}/>`;
    })
    .join("");
  const row = Math.min(44, (CHART_H - 20) / cats.length);
  const lx = cx + r + 60;
  const vx = Math.min(w, lx + 640);
  const ly = (CHART_H - row * cats.length) / 2;
  const pct = new Intl.NumberFormat(ctx.fmt.resolvedOptions().locale, { style: "percent", maximumFractionDigits: 1 });
  const key = cats
    .map((k, i) => {
      const y = ly + row * i;
      const v = s.values[i] as number;
      return (
        `<rect x="${r1(lx)}" y="${r1(y + row / 2 - 13)}" width="26" height="26" rx="6" ${paint(t, i, "fill")}/>` +
        label(lx + 40, y + row / 2 + 9, k, "start", t.text) +
        label(vx, y + row / 2 + 9, `${ctx.fmt.format(v)} · ${pct.format(v / total)}`, "end", t.muted)
      );
    })
    .join("");
  return `${wedges}${key}`;
}

function scatter(c: Obj, w: number, ctx: Ctx): string {
  const t = ctx.theme;
  const ss = arr(c.series).map((x) => {
    const o = only(x, ["name", "points"]);
    const points = arr(o.points).map((p) => {
      const xy = arr(p);
      if (xy.length !== 2) bad();
      return [num(xy[0]), num(xy[1])] as const;
    });
    return { name: str(o.name), points };
  });
  const pts = ss.flatMap((s) => s.points);
  const key = legend(ss.map((s) => s.name), w, t);
  const top = key.h + 20;
  const bottom = CHART_H - 44;
  const axis = valueAxis(...extent(pts.map((p) => p[1])), top, bottom, w, ctx, false);
  const xt = axisTicks(...extent(pts.map((p) => p[0])));
  const x0 = xt[0] as number;
  const x1 = xt[xt.length - 1] as number;
  const x = (v: number) => axis.left + 20 + ((v - x0) / (x1 - x0)) * (w - axis.left - 40);
  const xs = xt.map((v) => label(x(v), bottom + 34, ctx.fmt.format(v), "middle", t.muted, ' font-size="24"')).join("");
  const marks = ss
    .map((s, j) => s.points.map(([px, py]) => `<circle cx="${r1(x(px))}" cy="${r1(axis.y(py))}" r="9" ${paint(t, j, "fill")}/>`).join(""))
    .join("");
  return `${key.svg}${axis.svg}${marks}${xs}`;
}

// The page. Sizes are in `cqw` of the slide (1cqw = 19.2 px of the 1920 × 1080 stage), so a slide
// is the same drawing at any width. Proportions follow the approved design (SlidesEditor).
function themeCss(t: SlideTheme): string {
  const larger = t.larger === true;
  return `
.vh { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
body { margin: 0; padding: var(--dn-space-6); background: var(--dn-color-surface-sunken); }
main { display: flex; flex-direction: column; gap: var(--dn-space-6); max-width: 1280px; margin: 0 auto; }
.slide { position: relative; aspect-ratio: 16 / 9; overflow: hidden; container-type: inline-size; border-radius: var(--dn-radius-sm); box-shadow: var(--dn-shadow-2); outline: 1px solid var(--dn-color-border); overflow-wrap: anywhere;
  background: ${t.bg}; color: ${t.text}; font-family: ${FAMILY_CSS[t.body]}; --s-head: ${FAMILY_CSS[t.head]}; --s-muted: ${t.muted}; --s-accent: ${t.accent}; }
.slide .in { position: absolute; inset: 0; padding: 6.5cqw 7cqw; display: flex; flex-direction: column; }
:where(.slide h2, .slide h3, .slide p, .slide ul, .slide ol, .slide blockquote, .slide figure) { margin: 0; }
.ttl { font: ${t.titleWeight} 4.6cqw/1.12 var(--s-head); letter-spacing: -.01em; }
.sub { font-size: 2.3cqw; color: var(--s-muted); margin-top: 1.6cqw; }
.slide ul { padding-left: 2.6cqw; margin-top: 3cqw; display: flex; flex-direction: column; gap: 1.4cqw; font-size: ${larger ? 2.6 : 2.2}cqw; line-height: 1.35; }
.slide li::marker { color: var(--s-accent); }
.slide ul ul { margin-top: 1cqw; gap: 1cqw; font-size: ${larger ? 2.2 : 1.9}cqw; color: var(--s-muted); }
.rule { width: 7cqw; height: .5cqw; background: var(--s-accent); border-radius: 1cqw; margin-bottom: 2.4cqw; }
.foot { position: absolute; left: 7cqw; right: 7cqw; bottom: 3.2cqw; display: flex; justify-content: space-between; gap: 4cqw; font-size: 1.25cqw; color: var(--s-muted); }
.l-title .in, .l-closing .in, .l-big-number .in, .l-quote .in { justify-content: center; }
.l-title .ttl { font-size: 7cqw; }
.l-closing .ttl { font-size: 6cqw; }
.l-section .in { justify-content: flex-end; padding-bottom: 12cqw; }
.l-section .ttl { font-size: 5.6cqw; }
.l-section .rule { width: 16cqw; margin: 3cqw 0 0; }
.val { font: ${t.titleWeight} 15cqw/1 var(--s-head); color: var(--s-accent); letter-spacing: -.02em; }
.lab { font-size: 2.8cqw; margin-top: 2cqw; max-width: 62cqw; }
.src { font-size: 1.4cqw; color: var(--s-muted); margin-top: 2cqw; }
.l-quote .in { padding-left: 12cqw; padding-right: 12cqw; }
.q { font: ${t.quoteWeight} 4.4cqw/1.25 var(--s-head); position: relative; }
.q::before { content: "\\201C"; position: absolute; left: -6cqw; top: -2cqw; font-size: 11cqw; color: var(--s-accent); line-height: 1; }
.by { margin-top: 2.6cqw; font-size: 2cqw; color: var(--s-muted); }
.cols { display: grid; grid-template-columns: 1fr 1fr; gap: 5cqw; margin-top: 3cqw; }
.cols h3 { font: ${t.titleWeight} 2.6cqw/1.2 var(--s-head); color: var(--s-accent); }
.cols h3 + ul { margin-top: 1.4cqw; }
.cols > div > ul:first-child { margin-top: 0; }
.l-comparison .cols > div { border-top: .4cqw solid var(--s-accent); padding-top: 2cqw; }
.l-image-left .in, .l-image-right .in { display: grid; grid-template-columns: 1fr 1fr; gap: 5cqw; align-items: stretch; }
.pic { display: flex; align-items: center; justify-content: center; border-radius: 1cqw; background: color-mix(in srgb, currentColor 8%, transparent); color: var(--s-muted); font-size: 1.6cqw; }
.agenda { list-style: none; padding: 0; margin-top: 3cqw; counter-reset: a; display: flex; flex-direction: column; gap: 1.6cqw; font-size: ${larger ? 2.8 : 2.4}cqw; line-height: 1.3; }
.agenda li { counter-increment: a; display: flex; gap: 2.4cqw; }
.agenda li::before { content: counter(a, decimal-leading-zero); font-family: var(--s-head); font-weight: ${t.titleWeight}; color: var(--s-accent); font-variant-numeric: tabular-nums; }
.chartrow { display: flex; gap: 4cqw; margin-top: 3cqw; min-height: 0; }
.chartrow > ul { margin-top: 0; flex: 0 0 34cqw; }
.chart { display: flex; flex-direction: column; gap: 1cqw; }
.ct { font-size: 1.5cqw; color: var(--s-muted); }
.chart svg { display: block; overflow: visible; font-variant-numeric: tabular-nums; }
.slide table { border-collapse: collapse; width: 100%; margin-top: 3cqw; font-size: ${larger ? 2.2 : 1.9}cqw; line-height: 1.3; }
.slide th, .slide td { text-align: left; vertical-align: top; padding: 1cqw 1.4cqw; border-bottom: .1cqw solid color-mix(in srgb, var(--s-muted) 45%, transparent); }
.slide th { color: var(--s-muted); font-weight: 600; border-bottom: .2cqw solid var(--s-muted); }
`;
}
