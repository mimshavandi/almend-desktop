// Sidebar search (design: SidebarSearch): which titles match what was typed. Titles and names
// only; case and accents are ignored and every word typed must be found.

/** One character, lower case, accents removed (a final sigma is a sigma). */
function foldChar(ch: string): string {
  return ch.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/ς/g, "σ");
}

/** Lower case, accents removed. A letter and its decomposed form match; the length may change. */
export function fold(s: string): string {
  let out = "";
  for (const ch of s) out += foldChar(ch);
  return out;
}

/** The words typed, folded; none for an empty or blank query. */
export function words(query: string): string[] {
  return fold(query).split(/\s+/).filter((w) => w !== "");
}

/** The words to mark in a message: the typed words, folded, split where the search index splits them (letters, digits, `_`). */
export function textWords(query: string): string[] {
  return fold(query).split(/[^\p{L}\p{N}_]+/u).filter((w) => w !== "");
}

/** Whether every word is somewhere in the title. An empty list of words matches nothing. */
export function matches(title: string, ws: string[]): boolean {
  if (ws.length === 0) return false;
  const t = fold(title);
  return ws.every((w) => t.includes(w));
}

/** The parts of a title to show bold: `[start, end)` ranges, merged, in order. */
export function highlights(title: string, ws: string[]): [number, number][] {
  // Each folded character remembers the stretch of the title it came from, so the ranges are
  // offsets into the title the person sees (a pair of UTF-16 units stays whole, and an accent
  // written as a separate mark is part of its letter).
  let folded = "";
  const starts: number[] = [];
  const ends: number[] = [];
  let i = 0;
  for (const ch of title) {
    const f = foldChar(ch);
    if (f === "") {
      if (ends.length > 0) ends[ends.length - 1] = i + ch.length;
    } else {
      for (let k = 0; k < f.length; k++) {
        starts.push(i);
        ends.push(i + ch.length);
      }
      folded += f;
    }
    i += ch.length;
  }
  const found: [number, number][] = [];
  for (const w of ws) {
    const at = folded.indexOf(w);
    if (at === -1) continue;
    const first = starts[at];
    const last = ends[at + w.length - 1];
    if (first === undefined || last === undefined) continue;
    found.push([first, last]);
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
