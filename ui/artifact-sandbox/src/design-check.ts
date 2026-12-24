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
    // A hex literal in a value position (after `:`, `,`, `(`, `=`, or a quote), not an anchor or an entity.
    String.raw`(?<![\w&])(?<!href=["']?)#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})(?![\w-])`,
    String.raw`\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(`,
    String.raw`\b(?:bg|text|border|ring|fill|stroke|from|to|via|divide|outline|shadow|accent|caret|decoration|placeholder)-(?:${PALETTE})-\d{2,3}\b`,
  ].join("|"),
  "g",
);
// A hex literal also matches ordinary text like "#1234"; only a value position counts.
const HEX_VALUE_POSITION = /(?:[:,(=]\s*|["'`])$/;
const DRAWING_CALL = /\b(?:fillStyle|strokeStyle|shadowColor|addColorStop)\b/;

/** Blank out `<svg>` blocks (keeping line breaks) so a drawing's own colours are left alone. */
function withoutSvg(src: string): string {
  return src.replace(/<svg\b[\s\S]*?<\/svg>/gi, (m) => m.replace(/[^\n]/g, " "));
}

export function checkDesign(files: Pick<ArtifactFile, "path" | "content">[]): DesignFinding[] {
  const out: DesignFinding[] = [];
  for (const f of files) {
    if (out.length >= MAX_FINDINGS) break;
    const lines = withoutSvg(f.content).split("\n");
    let count = 0;
    let first = 0;
    lines.forEach((line, i) => {
      if (DRAWING_CALL.test(line)) return;
      for (const m of line.matchAll(RAW_COLOUR)) {
        if (m[0].startsWith("#") && !HEX_VALUE_POSITION.test(line.slice(0, m.index))) continue;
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
    detail: findings.map((f) => `${f.path}:${f.first_line} (${f.count})`).join("\n"),
  };
}
