/**
 * Repair mode, step 1: the app (not the model) picks the part of a page that a build error is
 * about. Language-agnostic: a "unit" is a run of lines that starts at a line with no indent that
 * declares a name (`function X`, `const X =`, `class X`, `def x`...), up to the next such line.
 * The region is the unit holding the error line, the unit before it when the error is on the
 * first line of a unit or at the end of the page (a lost closing bracket is reported where the
 * NEXT thing starts), and every other unit that declares the same name (a duplicate: both
 * copies). `widen` adds the neighbouring units once more.
 */
import { scanBrackets } from "./brackets.ts";

export interface Region { from: number; to: number; units: number }

const DECL = /^(?:export\s+)?(?:default\s+)?(?:async\s+)?(?:function\s*\*?\s*|(?:const|let|var|class|def|fn|struct|enum|interface|type|trait)\s+)([A-Za-z_$][\w$]*)/;
/** The most lines one region may hold (measured on 19 broken pages: 87 on average, the fault inside in 17, 19 after one widen); a larger unit is cut to this many around the error line. */
export const REGION_MAX_LINES = 200;
const PAD = 2;

/** True when the unit has an opening with no closing, or a closing with no opening (brackets.ts). */
function unbalanced(lines: string[], u: Unit): boolean {
  const scan = scanBrackets(lines.slice(u.from - 1, u.to), u.from);
  return scan.open.length > 0 || scan.stray.length > 0;
}

interface Unit { from: number; to: number; name?: string | undefined }

function units(lines: string[]): Unit[] {
  const starts: { at: number; name?: string | undefined }[] = [];
  lines.forEach((l, i) => {
    const m = DECL.exec(l);
    if (m) starts.push({ at: i + 1, name: m[1] });
  });
  if (starts.length === 0 || starts[0]!.at > 1) starts.unshift({ at: 1 });
  return starts.map((s, i) => ({ from: s.at, to: (starts[i + 1]?.at ?? lines.length + 1) - 1, name: s.name }));
}

/** The 1-based line of "(line:col)" in an error message, or undefined. */
export function errorLine(message: string): number | undefined {
  const m = /\((\d+):(\d+)\)/.exec(message);
  return m ? Number(m[1]) : undefined;
}

export function pickRegion(content: string, line: number, widenBy = 0): Region {
  const lines = content.split("\n");
  const us = units(lines);
  const at = Math.min(Math.max(line, 1), lines.length);
  let i = us.findIndex((u) => at >= u.from && at <= u.to);
  if (i < 0) i = us.length - 1;
  const pick = new Set<number>([i]);
  const u = us[i]!;
  if ((at === u.from || at >= lines.length - 1) && i > 0) {
    pick.add(i - 1);
    // A lost or extra bracket is reported where the next thing starts, or at the end of the page;
    // the unit whose brackets do not balance is where it is.
    us.forEach((o, k) => { if (k !== i && unbalanced(lines, o)) pick.add(k); });
  }
  for (const p of [...pick]) {
    const name = us[p]!.name;
    if (!name) continue;
    us.forEach((o, k) => { if (o.name === name) pick.add(k); });
  }
  for (let w = 0; w < widenBy; w++) {
    for (const p of [...pick]) { if (p > 0) pick.add(p - 1); if (p < us.length - 1) pick.add(p + 1); }
  }
  const idx = [...pick].sort((a, b) => a - b);
  let from = Math.max(1, us[idx[0]!]!.from - PAD);
  let to = Math.min(lines.length, us[idx[idx.length - 1]!]!.to + PAD);
  const cap = REGION_MAX_LINES * (1 + widenBy);
  if (to - from + 1 > cap) {
    if (idx.length === 1) {
      // One long unit: the lines around the error.
      from = Math.max(from, at - cap / 2);
      to = Math.min(to, from + cap - 1);
    } else {
      // Several units (a duplicate, the unit that does not balance): the first of them is where
      // the fault is, so the region starts there and the error line may fall outside it.
      to = Math.min(to, from + cap - 1);
    }
  }
  return { from, to, units: idx.length };
}
