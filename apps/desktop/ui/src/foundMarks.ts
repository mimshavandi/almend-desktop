// Marks the words Search found in the message it opened (design: MessageSearch), with the
// browser's highlight registry: no element is added to or taken out of the message, so its
// text and its links are as they were. Where the browser has no such registry the words are
// not marked; the message is still highlighted as a whole.

import { highlights } from "./searchMatch";

/** The name of the highlight (`::highlight(search-found)` in styles.css). */
export const FOUND_HIGHLIGHT = "search-found";

/** Marks in one message at most. */
const MAX_MARKS = 200;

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
  for (let n = walker.nextNode(); n !== null && ranges.length < MAX_MARKS; n = walker.nextNode()) {
    const text = n as Text;
    // The message's own words, not a button's label (Copy, Retry).
    if (text.parentElement?.closest("button") != null) continue;
    // `highlights` gives the first place of each word: go on after it for the rest.
    let from = 0;
    for (;;) {
      const found = highlights(text.data.slice(from), words);
      if (found.length === 0 || ranges.length >= MAX_MARKS) break;
      for (const [a, b] of found) {
        const r = document.createRange();
        r.setStart(text, from + a);
        r.setEnd(text, from + b);
        ranges.push(r);
      }
      from += Math.max(...found.map(([, b]) => b));
    }
  }
  registry.set(FOUND_HIGHLIGHT, new Highlight(...ranges));
  return () => registry.delete(FOUND_HIGHLIGHT);
}

/** The name of the highlight for a memory's quote (`::highlight(memory-quote)` in styles.css). */
export const QUOTE_HIGHLIGHT = "memory-quote";

/**
 * Marks the first place `phrase` occurs in `root`'s text, across text nodes, with case and runs
 * of white space ignored (the message is shown rendered, so its spacing can differ from the
 * stored text). Returns the function that removes the mark; nothing is marked when the phrase
 * isn't found or the browser has no highlight registry (the message is still highlighted).
 */
export function markPhrase(root: HTMLElement, phrase: string): () => void {
  const registry = (globalThis.CSS as unknown as { highlights?: Registry } | undefined)?.highlights;
  const Highlight = (globalThis as unknown as { Highlight?: new (...r: Range[]) => unknown }).Highlight;
  if (registry === undefined || Highlight === undefined) return () => {};
  const range = phraseRange(root, phrase);
  if (range === null) return () => {};
  registry.set(QUOTE_HIGHLIGHT, new Highlight(range));
  return () => registry.delete(QUOTE_HIGHLIGHT);
}

/** Where `phrase` first is in `root`'s text (see `markPhrase`), or null. */
export function phraseRange(root: Node, phrase: string): Range | null {
  const want = fold(plainMarkdown(phrase)).split(/\s+/).filter((w) => w !== "").join(" ");
  if (want === "") return null;
  // The text folded the same way, with the node and offset each folded character came from.
  let text = "";
  const at: [Text, number][] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
    const t = n as Text;
    if (t.parentElement?.closest("button") != null) continue;
    for (let i = 0; i < t.data.length; i++) {
      const c = t.data[i]!;
      if (MARKUP.test(c)) continue;
      if (/\s/.test(c)) {
        if (text !== "" && !text.endsWith(" ")) {
          text += " ";
          at.push([t, i]);
        }
        continue;
      }
      const l = c.toLowerCase();
      text += l;
      for (let k = 0; k < l.length; k++) at.push([t, i]);
    }
  }
  const i = text.indexOf(want);
  if (i < 0) return null;
  const [startNode, startOffset] = at[i]!;
  const [endNode, endOffset] = at[i + want.length - 1]!;
  const r = document.createRange();
  r.setStart(startNode, startOffset);
  r.setEnd(endNode, endOffset + 1);
  return r;
}

/** Emphasis, code and heading marks: skipped on both sides, since the quote keeps them as
 * written and the message shows them rendered (or not at all). */
const MARKUP = /[*_`~#>]/;

function fold(s: string): string {
  return [...s.toLowerCase()].filter((c) => !MARKUP.test(c)).join("");
}

/** A quote as written in markdown, as the rendered message reads: links as their text, no
 * code fence lines, no list or quote markers at the start of a line. */
export function plainMarkdown(s: string): string {
  return s
    .replace(/^\s*```.*$/gm, "")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/^\s*(?:[-+]|\d+[.)])\s+/gm, "");
}
