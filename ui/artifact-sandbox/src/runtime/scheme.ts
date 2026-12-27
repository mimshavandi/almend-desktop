// The page's own scheme (#1685). A page that paints itself light inside the dark app (a white
// card, a white body) would otherwise keep the app's dark `color-scheme`, so native inputs,
// selects, checkboxes and range tracks draw dark, and text it leaves uncoloured inherits the
// dark theme's near-white. This looks at what the page paints and, when it is clearly light or
// dark, sets `data-dn-scheme` on <html>; the starter tokens (ADR-0010 Amendment A) carry a block
// for each value that switches `color-scheme` and the theme's colours. Colours equal to a
// `--dn-color-` token of the app's theme never count, so a page drawn with the tokens follows the app as before.
// Cosmetic only: artifact code can change any of this, which harms nothing but its own look.

// The app theme's colours, by what they colour: a page drawn with these follows the app.
const GROUNDS = ["bg", "surface", "surface-sunken", "surface-raised", "accent", "accent-hover", "accent-soft", "danger", "danger-soft", "warning-soft", "success-soft", "code-bg"];
const INKS = ["text", "text-muted", "text-subtle", "text-on-accent", "text-on-danger", "accent", "accent-text", "danger", "warning", "success", "focus"];
const GRID = 6;

export function followPageScheme(): void {
  const root = document.documentElement;
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return;
  const seen = new Map<string, [number, number, number, number]>();
  // Any CSS colour (rgb, oklch, hex...) as sRGB bytes and alpha, by drawing it.
  const rgba = (c: string): [number, number, number, number] => {
    const hit = seen.get(c);
    if (hit) return hit;
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = "rgba(0,0,0,0)";
    ctx.fillStyle = c;
    ctx.fillRect(0, 0, 1, 1);
    const d = ctx.getImageData(0, 0, 1, 1).data;
    const v: [number, number, number, number] = [d[0] ?? 0, d[1] ?? 0, d[2] ?? 0, d[3] ?? 0];
    seen.set(c, v);
    return v;
  };
  const lum = ([r, g, b]: [number, number, number, number]): number => {
    const ch = (x: number): number => { const s = x / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
  };

  let palette: [Set<string>, Set<string>] | null = null;
  const decide = (): "light" | "dark" | null => {
    // The app theme's values, read once before the page's own scheme is set.
    if (!palette) {
      const style = getComputedStyle(root);
      const set = (names: string[]): Set<string> => new Set(names.map((n) => rgba(style.getPropertyValue(`--dn-color-${n}`).trim()).join()));
      palette = [set(GROUNDS), set(INKS)];
    }
    const [grounds, inks] = palette;
    let [light, dark, lightText, darkText] = [0, 0, 0, 0];
    for (let i = 0; i < GRID; i++) {
      for (let j = 0; j < GRID; j++) {
        const top = document.elementFromPoint(((i + 0.5) * innerWidth) / GRID, ((j + 0.5) * innerHeight) / GRID);
        if (!top) continue;
        // What is painted here: the nearest mostly opaque background colour.
        for (let e: Element | null = top; e; e = e.parentElement) {
          const s = getComputedStyle(e);
          if (s.backgroundImage.includes("gradient")) break;
          const c = rgba(s.backgroundColor);
          if (c[3] < 128) continue;
          if (!grounds.has(c.join())) {
            const l = lum(c);
            if (l > 0.5) light++;
            else if (l < 0.2) dark++;
          }
          break;
        }
        // Text the page coloured itself: dark text means it expects a light page, and back.
        const t = rgba(getComputedStyle(top).color);
        if (t[3] >= 128 && !inks.has(t.join())) {
          const l = lum(t);
          if (l < 0.1) lightText++;
          else if (l > 0.6) darkText++;
        }
      }
    }
    const [l, d] = light + dark > 0 ? [light, dark] : [lightText, darkText];
    return l > d ? "light" : d > l ? "dark" : null;
  };

  let pending = false;
  const run = (): void => {
    pending = false;
    const s = decide();
    if (s === null) root.removeAttribute("data-dn-scheme");
    else if (root.getAttribute("data-dn-scheme") !== s) root.setAttribute("data-dn-scheme", s);
  };
  // Pages draw late (React renders, Tailwind injects its styles), so look again after changes.
  const soon = (): void => {
    if (pending) return;
    pending = true;
    setTimeout(run, 60);
  };
  new MutationObserver(soon).observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "style"] });
  addEventListener("resize", soon);
  // The app following the system theme changes its palette when the system does.
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
    palette = null;
    root.removeAttribute("data-dn-scheme");
    soon();
  });
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", soon);
  else soon();
  addEventListener("load", soon);
}
