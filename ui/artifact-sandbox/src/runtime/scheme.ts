// The page's own scheme (#1685). A page that paints itself light inside the dark app (a white
// card, a white body) would otherwise keep the app's dark `color-scheme`, so native inputs,
// selects, checkboxes and range tracks draw dark, and text it leaves uncoloured inherits the
// dark theme's near-white. This looks at the ground behind the page's text and controls and,
// when most of it reads as light or as dark, sets `data-dn-scheme` on <html>; the starter tokens (ADR-0010 Amendment A)
// carry a block for each value that switches `color-scheme` and the theme's colours. Colours
// equal to a `--dn-color-` token in force (the app's, a custom design's, or the flipped ones)
// never count, so a page drawn with the tokens follows the app as before, and a flip holds.
// Cosmetic only: artifact code can change any of this, which harms nothing but its own look.

import { ARTIFACT_COLORS } from "../../../design-tokens/artifact-tokens";

// Roles by name: inks colour text, grounds are painted behind it.
const INK = /^--dn-color-(text(-[a-z-]+)?|accent-text|focus|accent|danger|warning|success)$/;
const NOT_GROUND = /^--dn-color-(text(-[a-z-]+)?|accent-text|focus|border(-[a-z]+)?)$/;
const INKS = ARTIFACT_COLORS.filter((n) => INK.test(n));
const GROUNDS = ARTIFACT_COLORS.filter((n) => !NOT_GROUND.test(n));
const POINTS = 64; // text and controls looked at, spread over the page
const WALK = 4000; // text nodes read at most
const CONTROLS = "input,select,textarea,button,progress,meter";
const MIN_GAP = 250; // ms between looks
const MAX_GAP = 4000; // on a page that keeps changing, the gap doubles up to this
const CACHE = 256; // colours remembered

type Rgba = [number, number, number, number]; // sRGB bytes, alpha 0..255
type Vote = "light" | "dark" | "neutral" | null; // null: nothing known at this point

export function followPageScheme(): void {
  // Only documents with the starter tokens (html and react) can switch.
  if (!document.getElementById("dn-starter")) return;
  const root = document.documentElement;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;
  const seen = new Map<string, Rgba>();
  // Any CSS colour (hex, rgb, oklch...) as sRGB bytes and alpha, by drawing it.
  const srgb = (c: string): Rgba => {
    const hit = seen.get(c);
    if (hit) return hit;
    if (seen.size >= CACHE) seen.clear();
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = "transparent";
    ctx.fillStyle = c;
    ctx.fillRect(0, 0, 1, 1);
    const d = ctx.getImageData(0, 0, 1, 1).data;
    const v: Rgba = [d[0] ?? 0, d[1] ?? 0, d[2] ?? 0, d[3] ?? 0];
    seen.set(c, v);
    return v;
  };
  const key = (c: Rgba): string => c.join();
  const lum = ([r, g, b]: Rgba): number => {
    const ch = (x: number): number => { const s = x / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
  };
  // Layers (the top one first) painted over `base`.
  const composite = (layers: Rgba[], base: Rgba): Rgba => {
    let out = base;
    for (let i = layers.length - 1; i >= 0; i--) {
      const l = layers[i] as Rgba;
      const a = l[3] / 255;
      out = [l[0] * a + out[0] * (1 - a), l[1] * a + out[1] * (1 - a), l[2] * a + out[2] * (1 - a), 255];
    }
    return out;
  };

  // The elements that carry the page's content: parents of its text, and its controls.
  const content = (): Element[] => {
    const found = new Set<Element>();
    const walker = document.createTreeWalker(document.body ?? root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(), i = 0; n && i < WALK; n = walker.nextNode(), i++) {
      const p = n.parentElement;
      if (p && n.nodeValue?.trim() && !/^(SCRIPT|STYLE|TEMPLATE|NOSCRIPT)$/.test(p.tagName)) found.add(p);
    }
    for (const c of document.querySelectorAll(CONTROLS)) found.add(c);
    const all = [...found].filter((e) => e.getClientRects().length > 0);
    const step = Math.max(1, all.length / POINTS);
    const out: Element[] = [];
    for (let i = 0; i < all.length; i += step) out.push(all[Math.floor(i)] as Element);
    return out;
  };

  // What one piece of content says: the ground behind it, or the colour of its own text.
  const sample = (top: Element, grounds: Set<string>, inks: Set<string>, bg: Rgba): Vote => {
    const layers: Rgba[] = [];
    let [base, gradient, token] = [bg, false, false];
    // A control paints its own field; what counts is what it sits on.
    const from = top.matches(CONTROLS) ? top.parentElement : top;
    for (let e: Element | null = from; e; e = e.parentElement) {
      const st = getComputedStyle(e);
      if (st.backgroundImage.includes("url(")) return null; // a picture: unknown, not light
      if (st.backgroundImage.includes("gradient")) { gradient = true; break; }
      const c = srgb(st.backgroundColor);
      if (c[3] < 5) continue;
      if (grounds.has(key(c))) { [base, token] = [c, layers.length === 0]; break; }
      layers.push(c);
      if (c[3] >= 250) break;
    }
    if (layers.length > 0 && !gradient && !token) {
      const l = lum(composite(layers, base));
      return l > 0.5 ? "light" : l < 0.2 ? "dark" : "neutral";
    }
    // Nothing of its own painted here, or a gradient: text it coloured itself still says which
    // page it expects, dark text a light one.
    const t = srgb(getComputedStyle(top).color);
    if (t[3] >= 128 && !inks.has(key(t))) {
      const l = lum(t);
      if (l < 0.1) return "light";
      if (l > 0.6) return "dark";
    }
    return gradient ? null : "neutral";
  };

  // "light" or "dark" when most of the page's content sits on such a ground; null keeps the
  // current state.
  const decide = (): "light" | "dark" | null => {
    const style = getComputedStyle(root);
    // Token values in force; a value that isn't set is skipped, not read as black.
    const values = (names: readonly string[]): Rgba[] =>
      names.map((n) => style.getPropertyValue(n).trim()).filter((v) => v !== "").map(srgb);
    const [grounds, inks] = [new Set(values(GROUNDS).map(key)), new Set(values(INKS).map(key))];
    const bg = values(["--dn-color-bg"])[0] ?? srgb("Canvas");
    let [light, dark, known] = [0, 0, 0];
    for (const e of content()) {
      const v = sample(e, grounds, inks, bg);
      if (v === null) continue;
      // A control on the app's own ground with no text (an icon button, a checkbox) says nothing
      // about the page: counting it as "neither" would turn a card of text against two such
      // buttons into a tie, and a tie keeps the dark scheme under white buttons (#1746).
      if (v === "neutral" && e.matches(CONTROLS) && !e.textContent?.trim()) continue;
      known++;
      if (v === "light") light++;
      else if (v === "dark") dark++;
    }
    if (light * 2 > known) return "light";
    if (dark * 2 > known) return "dark";
    return null;
  };

  let [timer, last, gap] = [0, 0, MIN_GAP];
  const run = (): void => {
    timer = 0;
    const now = Date.now();
    gap = now - last < 2 * gap ? Math.min(MAX_GAP, gap * 2) : MIN_GAP;
    last = now;
    const v = decide();
    if (v !== null && root.getAttribute("data-dn-scheme") !== v) root.setAttribute("data-dn-scheme", v);
  };
  // Pages draw late (React renders, Tailwind injects its styles), so look again after changes,
  // at most once per gap.
  const soon = (): void => {
    if (timer) return;
    timer = window.setTimeout(run, Math.max(0, last + gap - Date.now()));
  };
  new MutationObserver(soon).observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "style"] });
  addEventListener("resize", soon);
  // The app following the system theme changes its palette when the system does: start over.
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
    root.removeAttribute("data-dn-scheme");
    soon();
  });
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", soon);
  else soon();
  addEventListener("load", soon);
}
