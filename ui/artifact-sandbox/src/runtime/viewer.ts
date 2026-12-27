// The diagram viewer (Design System: DiagramViewer): a pan and zoom view around one SVG, for
// mermaid and svg documents. It opens fitted to the pane (never above 100%, and at 100% when
// fitting would make the text unreadable), and has zoom, fit, 100%, drag, Ctrl/⌘ + scroll, pinch,
// keys, an overview for diagrams bigger than the pane, and full screen.
// Pan and zoom come from @panzoom/panzoom (MIT). Everything here runs inside the sandboxed
// frame.
import Panzoom from "@panzoom/panzoom";

const MIN_SCALE = 0.25;
const MAX_SCALE = 4;
const STEP = 1.25;
const MARGIN = 24;
/** Text smaller than this (in screen pixels) is not readable: fit gives way to 100%. */
const MIN_TEXT_PX = 10;
const PAN_STEP = 40;

const ICONS = {
  out: '<circle cx="11" cy="11" r="7"/><path d="m21 21-4.3-4.3M8 11h6"/>',
  in: '<circle cx="11" cy="11" r="7"/><path d="m21 21-4.3-4.3M11 8v6M8 11h6"/>',
  fit: '<path d="M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3"/>',
  one: '<rect x="4" y="4" width="16" height="16" rx="2"/><path d="M10 9l2-1v8"/>',
  full: '<path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7"/>',
};
const icon = (k: keyof typeof ICONS): string => `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[k]}</svg>`;

// Only token variables (the exposed set): the glass is the surface colour at 82%. The artifact
// frame has no shadow token, so the bar is lifted by its border and the blur alone.
const VIEWER_CSS = `
html.dn-vw-on, html.dn-vw-on body { margin: 0; height: 100%; overflow: hidden; background: var(--dn-color-surface); }
.dn-vw { position: fixed; inset: 0; font: var(--dn-weight-regular) var(--dn-text-sm)/var(--dn-leading-sm) var(--dn-font-sans); color: var(--dn-color-text); }
.dn-vw-view { position: absolute; inset: 0; overflow: hidden; cursor: grab; touch-action: none; background-image: radial-gradient(circle, var(--dn-color-border) 1px, transparent 1.2px); background-size: 18px 18px; outline: none; }
.dn-vw-view:active { cursor: grabbing; }
.dn-vw-view:focus-visible { outline: 2px solid var(--dn-color-focus); outline-offset: -2px; }
.dn-vw-stage { position: absolute; left: 0; top: 0; transform-origin: 0 0; }
.dn-vw-stage svg { display: block; max-width: none; }
.dn-vw-ctl, .dn-vw-mini { position: absolute; bottom: var(--dn-space-3); background: color-mix(in srgb, var(--dn-color-surface) 82%, transparent); -webkit-backdrop-filter: blur(10px) saturate(1.2); backdrop-filter: blur(10px) saturate(1.2); border: 1px solid var(--dn-color-border) }
.dn-vw-ctl { right: var(--dn-space-3); display: flex; align-items: center; gap: 0; padding: var(--dn-space-1); border-radius: var(--dn-radius-lg); }
.dn-vw-sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
.dn-vw-ctl button { position: relative; width: 32px; height: 32px; display: grid; place-items: center; padding: 0; border: 0; border-radius: var(--dn-radius-md); background: transparent; color: var(--dn-color-text); cursor: pointer; font: inherit; }
.dn-vw-ctl button:hover:not([aria-disabled=true]) { background: var(--dn-color-surface-sunken); }
.dn-vw-ctl button[aria-disabled=true] { color: var(--dn-color-text-subtle); cursor: default; }
.dn-vw-ctl button[aria-pressed=true] { background: var(--dn-color-accent-soft); color: var(--dn-color-accent-text); }
.dn-vw-ctl button[hidden] { display: none; }
.dn-vw-ctl button:focus-visible { outline: 2px solid var(--dn-color-focus); outline-offset: 1px; }
.dn-vw-ctl .dn-vw-pct { display: inline-block; text-align: center; min-width: 48px; font-size: var(--dn-text-xs); font-variant-numeric: tabular-nums; color: var(--dn-color-text-muted); cursor: default; }
.dn-vw-sep { width: 1px; height: 18px; background: var(--dn-color-border); margin: 0 var(--dn-space-1); }
.dn-vw-ctl button[data-tip]:hover::after, .dn-vw-ctl button[data-tip]:focus-visible::after { content: attr(data-tip); position: absolute; right: 0; bottom: calc(100% + 8px); white-space: nowrap; background: var(--dn-color-text); color: var(--dn-color-bg); font-size: var(--dn-text-xs); padding: var(--dn-space-1) var(--dn-space-2); border-radius: var(--dn-radius-sm); pointer-events: none; }
.dn-vw-mini { left: var(--dn-space-3); width: 140px; height: 92px; border-radius: var(--dn-radius-md); overflow: hidden; cursor: pointer; touch-action: none; }
.dn-vw-mini[hidden] { display: none; }
.dn-vw-mini svg { position: absolute; pointer-events: none; opacity: .8; }
.dn-vw-vp { position: absolute; border: 1.5px solid var(--dn-color-accent); background: color-mix(in srgb, var(--dn-color-accent) 12%, transparent); border-radius: var(--dn-radius-sm); pointer-events: none; }
.dn-vw[data-big] .dn-vw-ctl, .dn-vw[data-big] .dn-vw-mini { opacity: .5; transition: opacity var(--dn-motion-fast); }
.dn-vw[data-big] .dn-vw-ctl:hover, .dn-vw[data-big] .dn-vw-ctl:focus-within, .dn-vw[data-big] .dn-vw-mini:hover, .dn-vw[data-big] .dn-vw-mini:focus-within { opacity: 1; }
@media (prefers-reduced-motion: reduce) { .dn-vw[data-big] .dn-vw-ctl, .dn-vw[data-big] .dn-vw-mini { transition: none; } }
`;

interface Natural { w: number; h: number; vb: string }

/**
 * The size the diagram opens at and the box it draws in. Its own pixel size when it gives one
 * (not a percentage), else its viewBox, else the box its content fills (which may not start at 0).
 */
function natural(svg: SVGSVGElement): Natural {
  const px = (a: string): number => (/^\s*[\d.]+(px)?\s*$/.test(svg.getAttribute(a) ?? "") ? Number.parseFloat(svg.getAttribute(a) as string) : 0);
  const vb = svg.viewBox.baseVal;
  const hasVb = vb !== null && vb.width > 0 && vb.height > 0;
  const w = px("width");
  const h = px("height");
  if (w > 0 && h > 0) return { w, h, vb: hasVb ? `${vb.x} ${vb.y} ${vb.width} ${vb.height}` : `0 0 ${w} ${h}` };
  if (hasVb) return { w: vb.width, h: vb.height, vb: `${vb.x} ${vb.y} ${vb.width} ${vb.height}` };
  const b = svg.getBBox();
  const bw = Math.max(1, b.width);
  const bh = Math.max(1, b.height);
  return { w: bw, h: bh, vb: `${b.x} ${b.y} ${bw} ${bh}` };
}

/**
 * The smallest text on the page, in pixels when the diagram is shown at 100%: the font size in user
 * units times the scale from user units to pixels, which getCTM() gives whole (the groups the text
 * sits in and the viewBox together, so neither is counted twice). 16 when there is none.
 */
function smallestText(svg: SVGSVGElement): number {
  let min = Number.POSITIVE_INFINITY;
  for (const t of svg.querySelectorAll<SVGGraphicsElement>("text, tspan")) {
    if (!(t.textContent ?? "").trim()) continue;
    const size = Number.parseFloat(getComputedStyle(t).fontSize);
    if (!(size > 0)) continue;
    const m = t.getCTM();
    const local = m ? Math.sqrt(Math.abs(m.a * m.d - m.b * m.c)) : 1;
    min = Math.min(min, size * (local > 0 ? local : 1));
  }
  return Number.isFinite(min) ? min : 16;
}

const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, attrs: Record<string, string> = {}): HTMLElementTagNameMap[K] => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  return e;
};

/**
 * A copy of the diagram for the overview whose ids (and what refers to them: url(#id), href, the
 * selectors of its own <style>) are renamed, so the page holds no id twice.
 */
function overviewCopy(svg: SVGSVGElement): SVGSVGElement {
  const copy = svg.cloneNode(true) as SVGSVGElement;
  const ids = [svg, ...svg.querySelectorAll("[id]")].map((e) => e.id).filter((i) => i !== "");
  if (ids.length === 0) return copy;
  const alt = ids.sort((a, b) => b.length - a.length).map((i) => i.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
  const ref = new RegExp(`#(${alt})(?![\\w-])`, "g");
  const rename = (v: string): string => v.replace(ref, "#$1-overview");
  for (const e of [copy, ...copy.querySelectorAll("*")]) {
    if (e.id) e.id = `${e.id}-overview`;
    for (const a of Array.from(e.attributes)) {
      if (a.name === "id") continue;
      if (a.value.includes("#")) e.setAttribute(a.name, rename(a.value));
    }
    if (e.tagName.toLowerCase() === "style") e.textContent = rename(e.textContent ?? "");
  }
  return copy;
}

/** Wraps `svg` (already in the document) in the viewer. `root` is the element that holds it. Returns what ends it. */
export function mountViewer(root: HTMLElement, svg: SVGSVGElement, title: string, description = ""): () => void {
  const motion = matchMedia("(prefers-reduced-motion: reduce)");
  let reduced = motion.matches;
  const onMotion = (): void => { reduced = motion.matches; };
  motion.addEventListener("change", onMotion);

  // Given a viewBox it scales to the size set here; without one it needs the box it draws in.
  const nat = natural(svg);
  const { w, h } = nat;
  svg.setAttribute("viewBox", nat.vb);
  svg.setAttribute("width", String(w));
  svg.setAttribute("height", String(h));
  for (const p of ["width", "height", "max-width", "max-height", "min-width", "min-height"]) svg.style.removeProperty(p);
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");

  document.getElementById("dn-viewer")?.remove();
  const style = document.createElement("style");
  style.id = "dn-viewer";
  style.textContent = VIEWER_CSS;
  document.head.appendChild(style);
  document.documentElement.classList.add("dn-vw-on");

  const vw = el("div", "dn-vw");
  // One group for the pane and its controls: the keys work with focus anywhere inside it.
  vw.setAttribute("role", "group");
  vw.setAttribute("aria-roledescription", "diagram viewer");
  vw.setAttribute("aria-label", title);
  vw.setAttribute("aria-describedby", "dn-vw-help");
  const view = el("div", "dn-vw-view", { tabindex: "0", role: "group", "aria-label": "Diagram" });
  const help = el("div", "dn-vw-sr", { id: "dn-vw-help" });
  help.textContent = `${description ? `${description} ` : ""}Plus and minus zoom, 0 fits the diagram to the pane, 1 shows it at 100%, arrow keys move it.`;
  const stage = el("div", "dn-vw-stage");
  stage.appendChild(svg);
  view.appendChild(stage);

  const btn = (name: string, ic: keyof typeof ICONS, tip: string): HTMLButtonElement => {
    const b = el("button", "", { type: "button", "aria-label": name, "data-tip": tip });
    b.innerHTML = icon(ic);
    return b;
  };
  // aria-disabled, not disabled: a button that disables itself under the keyboard drops focus to the page.
  const setDisabled = (b: HTMLElement, v: boolean): void => { b.setAttribute("aria-disabled", String(v)); };
  const ctl = el("div", "dn-vw-ctl", { role: "toolbar", "aria-label": "Diagram zoom" });
  const out = btn("Zoom out", "out", "Zoom out (−)");
  const pct = el("output", "dn-vw-pct", { "aria-live": "off" });
  const zin = btn("Zoom in", "in", "Zoom in (+)");
  const fit = btn("Fit to pane", "fit", "Fit (0)");
  const one = btn("Actual size", "one", "100% (1)");
  const full = btn("Full screen", "full", "Full screen");
  full.setAttribute("aria-pressed", "false");
  const sep = (): HTMLElement => el("span", "dn-vw-sep", { "aria-hidden": "true" });
  ctl.append(out, pct, zin, sep(), fit, one, sep(), full);

  const mini = el("div", "dn-vw-mini", { hidden: "", "aria-hidden": "true" });
  const mSvg = overviewCopy(svg);
  const vp = el("div", "dn-vw-vp");
  mini.append(mSvg, vp);

  vw.append(view, mini, ctl, help);
  root.replaceChildren(vw);

  // The smallest text is measured where the diagram now is: in the document, with its final size.
  const minText = smallestText(svg);

  const pz = Panzoom(stage, {
    maxScale: MAX_SCALE,
    minScale: MIN_SCALE,
    origin: "0 0",
    cursor: "grab",
    // Drag from anywhere on the pane, not only from the diagram.
    canvas: true,
    // Off by default: every call below says whether it animates, and fit-on-open never does.
    animate: false,
    duration: 150,
    easing: "ease-out",
  });
  let touched = false;

  const size = (): { cw: number; ch: number } => ({ cw: view.clientWidth, ch: view.clientHeight });
  // One transform, one transition: scale and position change together, so the diagram does not
  // fly across the pane while it zooms.
  const place = (s: number, ox: number, oy: number, animate: boolean): void => {
    const o = { animate: animate && !reduced, force: true };
    pz.zoom(s, o);
    pz.pan(ox / s, oy / s, o);
  };
  const fitScale = (): number => {
    const { cw, ch } = size();
    const s = Math.min((cw - 2 * MARGIN) / w, (ch - 2 * MARGIN) / h, 1);
    // Fitting must not make the text unreadable: then the diagram opens at 100% and is panned.
    return s * minText < MIN_TEXT_PX ? 1 : Math.max(s, MIN_SCALE);
  };
  const doFit = (animate: boolean): void => {
    const { cw, ch } = size();
    // No size yet (the frame has not been laid out): the resize observer fits it when it has.
    if (cw < 1 || ch < 1) return;
    const s = fitScale();
    const ox = w * s <= cw ? (cw - w * s) / 2 : MARGIN;
    const oy = h * s <= ch ? (ch - h * s) / 2 : MARGIN;
    place(s, ox, oy, animate);
    touched = false;
    update();
  };
  const zoomBy = (f: number): void => {
    touched = true;
    const { cw, ch } = size();
    const s0 = pz.getScale();
    const s1 = Math.min(MAX_SCALE, Math.max(MIN_SCALE, s0 * f));
    const p = pz.getPan();
    // About the centre of the view.
    const cx = (cw / 2 - p.x * s0) / s0;
    const cy = (ch / 2 - p.y * s0) / s0;
    place(s1, cw / 2 - cx * s1, ch / 2 - cy * s1, true);
    update();
  };
  const actual = (): void => {
    touched = true;
    const { cw, ch } = size();
    place(1, (cw - w) / 2, (ch - h) / 2, true);
    update();
  };
  const move = (dx: number, dy: number): void => {
    touched = true;
    const p = pz.getPan();
    const s = pz.getScale();
    pz.pan(p.x + dx / s, p.y + dy / s, { animate: false, force: true });
  };

  function update(): void {
    const s = pz.getScale();
    const p = pz.getPan();
    const { cw, ch } = size();
    pct.textContent = `${Math.round(s * 100)}%`;
    setDisabled(zin, s >= MAX_SCALE - 0.001);
    setDisabled(out, s <= MIN_SCALE + 0.001);
    setDisabled(one, Math.abs(s - 1) < 0.005);
    setDisabled(fit, !touched && Math.abs(s - fitScale()) < 0.005);
    const big = w * s > cw + 1 || h * s > ch + 1;
    if (big) vw.setAttribute("data-big", ""); else vw.removeAttribute("data-big");
    mini.hidden = !big;
    if (big) {
      const m = Math.min(128 / w, 80 / h);
      mSvg.setAttribute("width", String(w * m));
      mSvg.setAttribute("height", String(h * m));
      const offX = (140 - w * m) / 2;
      const offY = (92 - h * m) / 2;
      mSvg.style.left = `${offX}px`;
      mSvg.style.top = `${offY}px`;
      const clampv = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v));
      const left = clampv(offX + -p.x * m, offX, offX + w * m);
      const top = clampv(offY + -p.y * m, offY, offY + h * m);
      const right = clampv(offX + (-p.x + cw / s) * m, offX, offX + w * m);
      const bottom = clampv(offY + (-p.y + ch / s) * m, offY, offY + h * m);
      Object.assign(vp.style, { left: `${left}px`, top: `${top}px`, width: `${Math.max(4, right - left)}px`, height: `${Math.max(4, bottom - top)}px` });
    }
  }

  stage.addEventListener("panzoomchange", update);
  // A change that came from the person (drag, wheel) stops the refit on resize; a plain click does not.
  stage.addEventListener("panzoomchange", (e) => {
    if ((e as CustomEvent<{ originalEvent?: unknown }>).detail?.originalEvent) touched = true;
  });
  // Ctrl or ⌘ with the wheel (and a trackpad pinch, which arrives the same way) zooms about the
  // pointer; a plain wheel does nothing here, so the page or chat around keeps scrolling.
  view.addEventListener("wheel", (e) => {
    if (!(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    touched = true;
    pz.zoomWithWheel(e);
  }, { passive: false });
  // Safari reports a trackpad pinch as gesture events.
  let gestureStart = 1;
  view.addEventListener("gesturestart", (e) => { e.preventDefault(); gestureStart = pz.getScale(); });
  view.addEventListener("gesturechange", (e) => {
    e.preventDefault();
    touched = true;
    const g = e as unknown as { scale: number; clientX: number; clientY: number };
    pz.zoomToPoint(Math.min(MAX_SCALE, Math.max(MIN_SCALE, gestureStart * g.scale)), { clientX: g.clientX, clientY: g.clientY }, { animate: false });
  });

  // The keys work with focus anywhere in the viewer, the toolbar included.
  vw.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key;
    // On a toolbar button the arrows move between the buttons; they pan only from the pane.
    if (e.target instanceof HTMLElement && ctl.contains(e.target) && k.startsWith("Arrow")) {
      if (k === "ArrowLeft" || k === "ArrowRight") {
        const bs = Array.from(ctl.querySelectorAll<HTMLButtonElement>("button")).filter((b) => !b.hidden);
        const i = bs.indexOf(e.target as HTMLButtonElement);
        const next = bs[(i + (k === "ArrowRight" ? 1 : -1) + bs.length) % bs.length];
        if (i >= 0 && next) { next.focus(); e.preventDefault(); }
      }
      return;
    }
    if (k === "+" || k === "=") zoomBy(STEP);
    else if (k === "-" || k === "_") zoomBy(1 / STEP);
    else if (k === "0") doFit(true);
    else if (k === "1") actual();
    else if (k === "ArrowLeft") move(PAN_STEP, 0);
    else if (k === "ArrowRight") move(-PAN_STEP, 0);
    else if (k === "ArrowUp") move(0, PAN_STEP);
    else if (k === "ArrowDown") move(0, -PAN_STEP);
    else return;
    e.preventDefault();
  });

  const act = (b: HTMLElement, f: () => void): void => {
    b.addEventListener("click", () => { if (b.getAttribute("aria-disabled") !== "true") f(); });
  };
  act(out, () => zoomBy(1 / STEP));
  act(zin, () => zoomBy(STEP));
  act(fit, () => doFit(true));
  act(one, actual);
  let onFullscreen: (() => void) | null = null;
  // Full screen is the frame's own: shown only where the frame is allowed it and the engine has it.
  if (document.fullscreenEnabled) {
    act(full, () => {
      // The engine can refuse after all (a policy, a missing gesture): then there is no button.
      if (document.fullscreenElement) void document.exitFullscreen().catch(() => { full.hidden = true; });
      else void vw.requestFullscreen().catch(() => { full.hidden = true; });
    });
    onFullscreen = (): void => {
      const on = document.fullscreenElement !== null;
      full.setAttribute("aria-pressed", String(on));
      full.setAttribute("aria-label", on ? "Exit full screen" : "Full screen");
      full.setAttribute("data-tip", on ? "Exit full screen (Esc)" : "Full screen");
    };
    document.addEventListener("fullscreenchange", onFullscreen);
  } else {
    full.hidden = true;
  }

  // The overview: click or drag to move the view there.
  const toward = (e: PointerEvent): void => {
    touched = true;
    const r = mini.getBoundingClientRect();
    const m = Math.min(128 / w, 80 / h);
    const dx = (e.clientX - r.left - (140 - w * m) / 2) / m;
    const dy = (e.clientY - r.top - (92 - h * m) / 2) / m;
    const s = pz.getScale();
    const { cw, ch } = size();
    pz.pan(-(dx - cw / s / 2), -(dy - ch / s / 2), { animate: false, force: true });
  };
  mini.addEventListener("pointerdown", (e) => { mini.setPointerCapture(e.pointerId); toward(e); });
  mini.addEventListener("pointermove", (e) => { if (mini.hasPointerCapture(e.pointerId)) toward(e); });

  const ro = new ResizeObserver(() => { if (!touched) doFit(false); else update(); });
  ro.observe(view);
  doFit(false);
  return () => {
    ro.disconnect();
    motion.removeEventListener("change", onMotion);
    if (onFullscreen) document.removeEventListener("fullscreenchange", onFullscreen);
    pz.destroy();
    style.remove();
  };
}
