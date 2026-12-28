import mermaid from "mermaid";
import { normaliseDiagram } from "./diagram";
import { readSource, showError } from "./source";
import { mountViewer } from "./viewer";

// dagre layout: mermaid 12 defaults to ELK, which is stubbed out of the bundle (licence, see build.mjs).
// Colours come from the app's tokens for its theme (the document sets them), so a diagram looks
// like the app in light and in dark. Labels are SVG text, never HTML (`htmlLabels: false`), and
// `securityLevel: "strict"` encodes any HTML in a label.
const css = getComputedStyle(document.documentElement);
const v = (name: string): string => css.getPropertyValue(name).trim();
const dark = (): boolean => {
  const m = /^#([0-9a-f]{6})$/i.exec(v("--dn-color-bg"));
  if (!m) return false;
  const n = Number.parseInt(m[1] as string, 16);
  return (0.2126 * (n >> 16) + 0.7152 * ((n >> 8) & 255) + 0.0722 * (n & 255)) / 255 < 0.5;
};
const configure = (): void => {
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: "strict",
    layout: "dagre",
    htmlLabels: false,
    flowchart: { htmlLabels: false },
    theme: "base",
    darkMode: dark(),
    themeVariables: {
      background: v("--dn-color-surface"),
      fontFamily: v("--dn-font-sans"),
      primaryColor: v("--dn-color-surface-raised"),
      primaryTextColor: v("--dn-color-text"),
      primaryBorderColor: v("--dn-color-border-strong"),
      secondaryColor: v("--dn-color-accent-soft"),
      tertiaryColor: v("--dn-color-surface-sunken"),
      lineColor: v("--dn-color-border-strong"),
      textColor: v("--dn-color-text"),
      mainBkg: v("--dn-color-surface-raised"),
      nodeBorder: v("--dn-color-border-strong"),
      clusterBkg: v("--dn-color-surface-sunken"),
      clusterBorder: v("--dn-color-border"),
      edgeLabelBackground: v("--dn-color-surface"),
    },
  });
};

/**
 * Mermaid's "No diagram type detected" echoes the text back, which hides what is wrong from a
 * model that wrapped it in a fence. Say what the diagram must look like.
 */
export const TYPE_HINT = "The diagram must start with its type (for example `graph TD`), with no ``` fences.";
function withHint(e: unknown): unknown {
  if (!(e instanceof Error) || !/no diagram type detected/i.test(e.message)) return e;
  const hinted = new Error(`${e.message}\n\n${TYPE_HINT}`);
  if (e.stack) hinted.stack = e.stack;
  return hinted;
}

const root = document.getElementById("root");
const source = normaliseDiagram(readSource());
let drawn = 0;
let end: (() => void) | null = null;

function draw(): Promise<void> {
  configure();
  const n = ++drawn;
  return mermaid
    .render(`dn-mermaid-${n}`, source)
    .then(({ svg }) => {
      if (!root || n !== drawn) return;
      end?.();
      root.innerHTML = svg;
      const el = root.querySelector("svg");
      if (!el) return;
      const own = (tag: string): string => Array.from(el.children).find((c) => c.tagName.toLowerCase() === tag)?.textContent?.trim() ?? "";
      end = mountViewer(root, el as SVGSVGElement, own("title").slice(0, 200) || "Diagram", own("desc").slice(0, 500));
    })
    .catch((e: unknown) => showError("Mermaid diagram has an error", withHint(e)));
}

void draw();
// The colours are read when the diagram is drawn, so a change of the system's theme draws it again.
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => void draw());
