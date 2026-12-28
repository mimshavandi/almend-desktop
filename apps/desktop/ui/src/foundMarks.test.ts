import { afterEach, describe, expect, it } from "vitest";
import { FOUND_HIGHLIGHT, focusFound, markWords, phraseRange, plainMarkdown } from "./foundMarks";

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

  it("finds a quote written in markdown in the rendered message (#1789)", () => {
    document.body.innerHTML = `<div id="m"><ul><li>I <strong>always</strong> fly from <a href="#">Hamburg</a></li>\n<li>with <code>snake_case</code> bags</li></ul></div>`;
    const m = document.getElementById("m")!;
    const r = phraseRange(m, "- I **always** fly from [Hamburg](https://example.com)\n- with `snake_case` bags");
    expect(r?.toString()).toBe("I always fly from Hamburg\nwith snake_case bags");
    document.body.innerHTML = `<div id="m"><pre><code>let x = 1;</code></pre></div>`;
    expect(phraseRange(document.getElementById("m")!, "```rust\nlet x = 1;\n```")?.toString()).toBe("let x = 1;");
  });

  it("finds a very long quote, and one with special characters", () => {
    const long = Array.from({ length: 400 }, (_, i) => `word${i}`).join(" ");
    document.body.innerHTML = `<div id="m"><p>Start. ${long} End.</p></div>`;
    expect(phraseRange(document.getElementById("m")!, long)?.toString()).toBe(long);
    document.body.innerHTML = `<div id="m"><p>Price (net): 5$ + 20% [sic]? &lt;b&gt; café 🚀 a.b|c\\d</p></div>`;
    const q = "(net): 5$ + 20% [sic]? <b> CAFÉ 🚀 a.b|c\\d";
    expect(phraseRange(document.getElementById("m")!, q)?.toString()).toBe("(net): 5$ + 20% [sic]? <b> café 🚀 a.b|c\\d");
  });

  it("reads blocks with nothing between them as separate words", () => {
    document.body.innerHTML = `<div id="m"><ul><li>fly from Hamburg</li><li>with bags</li></ul><p>then</p><p>home</p></div>`;
    const m = document.getElementById("m")!;
    expect(phraseRange(m, "- fly from Hamburg\n- with bags")?.toString()).toBe("fly from Hamburgwith bags");
    expect(phraseRange(m, "then home")).not.toBeNull();
    expect(phraseRange(m, "hamburgwith")).toBeNull();
  });

  it("keeps inline code, links with brackets in the URL, and stays fast on odd input", () => {
    expect(plainMarkdown("use ```x()``` here")).toBe("use ```x()``` here");
    expect(plainMarkdown("see [Foo](https://w.org/wiki/Foo_(bar)) now")).toBe("see Foo now");
    expect(plainMarkdown("* one\n  2) two")).toBe("one\ntwo");
    const t0 = performance.now();
    plainMarkdown("[".repeat(20000) + " ".repeat(20000) + "(".repeat(20000));
    plainMarkdown(" ".repeat(50000) + "x");
    expect(performance.now() - t0).toBeLessThan(500);
  });
});

describe("focusFound", () => {
  it("focuses a message, keeping a tabindex it already had", () => {
    document.body.innerHTML = `<article id="a"></article><article id="b" tabindex="0"></article>`;
    const a = document.getElementById("a")!;
    const b = document.getElementById("b")!;
    focusFound(a);
    expect(document.activeElement).toBe(a);
    expect(a.getAttribute("tabindex")).toBe("-1");
    focusFound(b);
    expect(document.activeElement).toBe(b);
    expect(b.getAttribute("tabindex")).toBe("0");
  });
});
