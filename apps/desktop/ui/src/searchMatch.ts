// Sidebar search (design: SidebarSearch): which titles match what was typed. Titles and names
// only; case and accents are ignored and every word typed must be found.

/** Lower case, accents removed. A letter and its decomposed form match; the length may change. */
export function fold(s: string): string {
  return s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

/** The words typed, folded; none for an empty or blank query. */
export function words(query: string): string[] {
  return fold(query).split(/\s+/).filter((w) => w !== "");
}

/** Whether every word is somewhere in the title. An empty list of words matches nothing. */
export function matches(title: string, ws: string[]): boolean {
  if (ws.length === 0) return false;
  const t = fold(title);
  return ws.every((w) => t.includes(w));
}

/** The parts of a title to show bold: `[start, end)` ranges, merged, in order. */
export function highlights(title: string, ws: string[]): [number, number][] {
  // Folding per character keeps the offsets in step with the title the person sees.
  let folded = "";
  const at: number[] = [];
  let i = 0;
  for (const ch of title) {
    const f = fold(ch);
    for (let k = 0; k < f.length; k++) at.push(i);
    folded += f;
    i += ch.length;
  }
  const found: [number, number][] = [];
  for (const w of ws) {
    const start = folded.indexOf(w);
    if (start === -1) continue;
    const first = at[start];
    const last = at[start + w.length - 1];
    if (first === undefined || last === undefined) continue;
    found.push([first, last + 1]);
  }
  found.sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const r of found) {
    const prev = merged.at(-1);
    if (prev !== undefined && r[0] <= prev[1]) prev[1] = Math.max(prev[1], r[1]);
    else merged.push([r[0], r[1]]);
  }
  return merged;
}
