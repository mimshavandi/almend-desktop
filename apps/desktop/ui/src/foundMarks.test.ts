import { afterEach, describe, expect, it } from "vitest";
import { FOUND_HIGHLIGHT, markWords, phraseRange } from "./foundMarks";

const g = globalThis as unknown as { CSS?: { highlights?: unknown }; Highlight?: unknown };

afterEach(() => {
  document.body.innerHTML = "";
  delete g.CSS;
  delete g.Highlight;
});

describe("markWords", () => {
  it("marks the words in the message's text, with accents and capitals ignored, and removes the marks", () => {
    const set = new Map<string, unknown>();
    g.CSS = { highlights: { set: (k: string, v: unknown) => set.set(k, v), delete: (k: string) => set.delete(k) } };
    g.Highlight = class {
      ranges: Range[];
      constructor(...r: Range[]) {
        this.ranges = r;
      }
    };
    document.body.innerHTML = "<article><p>Un <b>Café</b> à Lisbonne, un autre café</p></article>";
    const article = document.querySelector("article") as HTMLElement;
    const off = markWords(article, ["cafe"]);
    const made = set.get(FOUND_HIGHLIGHT) as { ranges: Range[] };
    expect(made.ranges.map((r) => r.toString())).toEqual(["Café", "café"]);
    // The text is as it was: nothing added to the message.
    expect(article.innerHTML).toBe("<p>Un <b>Café</b> à Lisbonne, un autre café</p>");
    off();
    expect(set.has(FOUND_HIGHLIGHT)).toBe(false);
  });

  it("marks every place a word occurs, and none in a button's label", () => {
    const set = new Map<string, unknown>();
    g.CSS = { highlights: { set: (k: string, v: unknown) => set.set(k, v), delete: (k: string) => set.delete(k) } };
    g.Highlight = class {
      ranges: Range[];
      constructor(...r: Range[]) {
        this.ranges = r;
      }
    };
    document.body.innerHTML = "<article><p>copy one, Copy two, COPY three</p><button>Copy</button></article>";
    markWords(document.querySelector("article") as HTMLElement, ["copy"]);
    const made = set.get(FOUND_HIGHLIGHT) as { ranges: Range[] };
    expect(made.ranges.map((r) => r.toString())).toEqual(["copy", "Copy", "COPY"]);
  });

  it("marks nothing where the browser has no highlight registry, and for no words", () => {
    document.body.innerHTML = "<article>tomato</article>";
    const article = document.querySelector("article") as HTMLElement;
    expect(() => markWords(article, ["tomato"])()).not.toThrow();
    g.CSS = { highlights: { set: () => {}, delete: () => {} } };
    g.Highlight = class {};
    expect(() => markWords(article, [])()).not.toThrow();
  });
});

describe("phraseRange", () => {
  it("finds a memory's quote across the message's elements, ignoring case and spacing", () => {
    document.body.innerHTML = `<div id="m"><p>Well, I <strong>ALWAYS</strong>\n  fly from Hamburg, sadly.</p><button>Copy</button></div>`;
    const r = phraseRange(document.getElementById("m")!, "i always fly from hamburg");
    expect(r?.toString()).toBe("I ALWAYS\n  fly from Hamburg");
  });

  it("finds nothing for words that aren't there, or in a button, or an empty quote", () => {
    document.body.innerHTML = `<div id="m"><p>I fly from Bremen.</p><button>fly from Hamburg</button></div>`;
    const m = document.getElementById("m")!;
    expect(phraseRange(m, "fly from Hamburg")).toBeNull();
    expect(phraseRange(m, "   ")).toBeNull();
  });
});
