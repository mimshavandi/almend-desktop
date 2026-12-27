// Marks the words Search found in the message it opened (design: MessageSearch), with the
// browser's highlight registry: no element is added to or taken out of the message, so its
// text and its links are as they were. Where the browser has no such registry the words are
// not marked; the message is still highlighted as a whole.

import { highlights } from "./searchMatch";

/** The name of the highlight (`::highlight(search-found)` in styles.css). */
export const FOUND_HIGHLIGHT = "search-found";

interface Registry {
  set(name: string, highlight: unknown): void;
  delete(name: string): void;
}

/** Marks `words` (folded, as `textWords` makes them) in `root`; returns the function that removes the marks. */
export function markWords(root: HTMLElement, words: string[]): () => void {
  const registry = (globalThis.CSS as unknown as { highlights?: Registry } | undefined)?.highlights;
  const Highlight = (globalThis as unknown as { Highlight?: new (...r: Range[]) => unknown }).Highlight;
  if (registry === undefined || Highlight === undefined || words.length === 0) return () => {};
  const ranges: Range[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
    const text = n as Text;
    for (const [a, b] of highlights(text.data, words)) {
      const r = document.createRange();
      r.setStart(text, a);
      r.setEnd(text, b);
      ranges.push(r);
    }
  }
  registry.set(FOUND_HIGHLIGHT, new Highlight(...ranges));
  return () => registry.delete(FOUND_HIGHLIGHT);
}
