// The deterministic design check (ADR-0040 §5.2), first slice: raw colours.
// It reads the source the host's own view already holds, so a running artifact can't forge or
// suppress it (unlike the frame's reports). Findings carry no source text: a path, a count and a
// line number. The caller decides what to do with them; this file only measures.

import type { ArtifactFile, SandboxIssue } from "./types";

export interface DesignFinding {
  path: string;
  count: number;
  first_line: number;
}

const MAX_FINDINGS = 20;

const PALETTE =
  "slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose";
const RAW_COLOUR = new RegExp(
  [
    // A hex literal (3, 4, 6 or 8 digits).
    String.raw`(?<![\w&#])#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})(?![\w-])`,
    // Functional notation with a number or `from` inside, not a JS call like `color(x)` or `d3.rgb(r, g, b)`.
    String.raw`(?<![\w.$])(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(\s*(?:[\d.+-])`,
    String.raw`(?<![\w.$])color\(\s*(?:srgb|display-p3|a98-rgb|prophoto-rgb|rec2020|xyz)`,
    String.raw`\b(?:bg|text|border(?:-[trblxyse])?|ring(?:-offset)?|fill|stroke|from|to|via|divide|outline|shadow|accent|caret|decoration|placeholder)-(?:${PALETTE})-\d{2,3}\b`,
  ].join("|"),
  "g",
);
// A hex literal also matches ordinary text ("#add", "#1234"). It counts only in a colour position:
// inside a CSS declaration value (after a colon, up to the next `;` or brace; this covers inline
// styles, quoted values and `border: 1px solid #ccc`) or inside a Tailwind bracket (`bg-[#fff]`).
// Anchors, selectors, prose and issue numbers don't. A bare quoted hex (`['#fff']`) is not found.
const HEX_IN_VALUE = /(?:\[|:[^;{}]*)$/;
const COLOUR_DECLARATION = /(?:color|background|border|fill|stroke|shadow|outline)[\w-]*\s*:[^;{}]*$/i;
const NOT_COLOUR_CONTEXT = /\b(?:href|to|src|data-[\w-]+|id|for|querySelector\w*|getElementById|location\.hash)\s*[=(:]?\s*["'`]?$/i;
const DRAWING_CALL = /\b(?:fillStyle|strokeStyle|shadowColor|addColorStop)\b/;
const DRAWING_REACH = 120;

/** Blank out `<svg>` blocks (keeping line breaks) so a drawing's own colours are left alone. */
function withoutSvg(src: string): string {
  const blank = (m: string) => m.replace(/[^\n]/g, " ");
  return src.replace(/<svg\b[^>]*\/>/gi, blank).replace(/<svg\b[\s\S]*?<\/svg>/gi, blank);
}

function isRaw(line: string, m: RegExpMatchArray): boolean {
  const at = m.index ?? 0;
  const before = line.slice(0, at);
  if (DRAWING_CALL.test(before.slice(-DRAWING_REACH))) return false;
  if (!m[0].startsWith("#")) return true;
  // "#123" is a number unless a colour property is being set ("color:#900"); "#000" is black anyway.
  if (/^#\d{3,4}$/.test(m[0]) && !/^#(\d)\1+$/.test(m[0]) && !COLOUR_DECLARATION.test(before)) return false;
  if (NOT_COLOUR_CONTEXT.test(before)) return false;
  return HEX_IN_VALUE.test(before);
}

export function checkDesign(files: Pick<ArtifactFile, "path" | "content">[]): DesignFinding[] {
  const out: DesignFinding[] = [];
  for (const f of files) {
    if (out.length >= MAX_FINDINGS) break;
    const lines = withoutSvg(f.content).split("\n");
    let count = 0;
    let first = 0;
    lines.forEach((line, i) => {
      for (const m of line.matchAll(RAW_COLOUR)) {
        if (!isRaw(line, m)) continue;
        count++;
        if (first === 0) first = i + 1;
      }
    });
    if (count > 0) out.push({ path: f.path, count, first_line: first });
  }
  return out;
}
/** The one issue the pane and the repair message carry for a set of findings; null when clean. */
export function designIssue(findings: DesignFinding[]): SandboxIssue | null {
  if (findings.length === 0) return null;
  const total = findings.reduce((n, f) => n + f.count, 0);
  return {
    kind: "design",
    message: `${total} raw colour${total === 1 ? "" : "s"} in the source: use the design's variables or the base classes (bg-primary, text-foreground) instead.`,
    detail: findings.map((f) => `${safePath(f.path)}:${f.first_line} (${f.count})`).join("\n"),
  };
}

/** A path is model-written: keep it to path characters and a short length before it joins a message. */
function safePath(p: string): string {
  return p.replace(/[^\w./@-]/g, "_").slice(0, 80);
}
