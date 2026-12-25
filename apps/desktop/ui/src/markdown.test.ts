import { describe, expect, it } from "vitest";
import { renderMarkdown } from "./markdown";

describe("renderMarkdown", () => {
  it("renders gfm basics", () => {
    const html = renderMarkdown("**bold** and `code`\n\n- a\n- b");
    expect(html).toContain("<strong>bold</strong>");
    expect(html).toContain("<code>code</code>");
    expect(html).toContain("<li>a</li>");
  });

  it("highlights known languages and escapes unknown ones", () => {
    const rust = renderMarkdown("```rust\nfn main() {}\n```");
    expect(rust).toContain('class="hljs language-rust"');
    expect(rust).toContain('<span class="hljs-keyword">fn</span>');
    const other = renderMarkdown("```weird\n<b>x</b>\n```");
    expect(other).toContain("&lt;b&gt;x&lt;/b&gt;");
    expect(other).not.toContain("<b>");
  });

  it("never renders raw html, scripts or javascript: links", () => {
    const html = renderMarkdown(
      '<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n[x](javascript:alert(1)) <iframe src="https://e.com"></iframe>',
    );
    // Raw HTML survives only as escaped text: no real tags, no live attributes or hrefs.
    expect(html).not.toMatch(/<(script|img|iframe)/i);
    expect(html).not.toMatch(/href=/i);
    expect(html).toContain("&lt;script&gt;");
  });

  it("never loads an image: markdown images read as links, with no img tag or src", () => {
    for (const src of [
      "![chart](https://evil.example/p.png?d=secret)",
      "![](https://evil.example/p.gif)",
      "![x][r]\n\n[r]: https://evil.example/p.png?d=secret",
      "![x](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=)",
      '<img src="https://evil.example/p.png">',
    ]) {
      const html = renderMarkdown(src);
      // No real tag that loads anything (escaped text such as `&lt;img` is only text).
      expect(html, src).not.toMatch(/<(img|picture|source|video|audio|link|object|embed)\b|\ssrcset=|<[^>]*\ssrc=/i);
    }
    const linked = renderMarkdown("![chart](https://evil.example/p.png)");
    expect(linked).toContain('<a href="https://evil.example/p.png">chart (image)</a>');
    // A data: image has no allowed address, so it is text only.
    expect(renderMarkdown("![x](data:image/png;base64,AAAA)")).not.toContain("href=");
  });

  it("keeps only highlighting classes", () => {
    const html = renderMarkdown('```rust\nfn x() {}\n```');
    expect(html).toContain('class="hljs language-rust"');
    // Model-written HTML is escaped, so it cannot carry app classes either.
    const sneaky = renderMarkdown('<span class="dn-btn hljs-keyword">x</span>');
    expect(sneaky).not.toMatch(/<span class=/);
  });

  it("puts each table in a box of its own, and text that looks like a table tag stays text", () => {
    const html = renderMarkdown("| a | b |\n| - | - |\n| 1 | 2 |\n\n`<table>` and </table> in prose");
    expect(html.match(/<div class="md-table"><table>/g)).toHaveLength(1);
    expect(html.match(/<\/table><\/div>/g)).toHaveLength(1);
    expect(html).toContain("&lt;table&gt;");
    // The model cannot make the box or any other class of ours.
    expect(renderMarkdown('<div class="md-table">x</div>')).not.toContain('<div class="md-table">x');
  });

  it("keeps https links", () => {
    expect(renderMarkdown("[site](https://example.com)")).toContain('href="https://example.com"');
  });
});
