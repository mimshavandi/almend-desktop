// The deterministic design check (ADR-0040 §5.2), run by the host's own view on the source it holds.
import { expect, test } from "@playwright/test";
import { checkDesign, designIssue } from "../src/design-check";

const one = (content: string, path = "index.html") => checkDesign([{ path, content }]);

test("finds hex, rgb, hsl and oklch literals and palette classes, with the first line", () => {
  const src = [
    "<div>",
    '<p style="color: #ff0000">a</p>',
    '<p style="background: rgb(1, 2, 3)">b</p>',
    '<p class="bg-indigo-500 text-slate-900">c</p>',
    "<style>.x { color: hsl(10 20% 30%); fill: oklch(0.5 0.1 200) }</style>",
  ].join("\n");
  expect(one(src)).toEqual([{ path: "index.html", count: 6, first_line: 2 }]);
});

test("the design's own variables, system keywords and anchors are not raw colours", () => {
  const src = [
    '<a href="#section">x</a>',
    '<p style="color: var(--dn-color-accent); background: transparent; border: 1px solid currentColor">y</p>',
    '<div class="bg-primary text-foreground border-border">z</div>',
    "<p>Issue &#39;42&#39; and #1234 in the text</p>",
  ].join("\n");
  expect(one(src)).toEqual([]);
});

test("a drawing keeps its own colours: inside svg and in canvas calls", () => {
  const src = [
    '<svg viewBox="0 0 1 1"><rect fill="#123456"/>',
    "</svg>",
    "const c = canvas.getContext('2d'); c.fillStyle = '#abcdef'; c.strokeStyle = 'rgb(0,0,0)';",
    "grad.addColorStop(0, '#fff');",
  ].join("\n");
  expect(one(src, "app.tsx")).toEqual([]);
});

test("each file is reported on its own and the list is capped", () => {
  const files = Array.from({ length: 30 }, (_, i) => ({ path: `f${i}.css`, content: `a{color:#${"abcdef"}}` }));
  expect(checkDesign(files)).toHaveLength(20);
});

test("a finding becomes one capped issue that names the count, file and line", () => {
  const issue = designIssue([{ path: "a.css", count: 3, first_line: 7 }, { path: "b.css", count: 1, first_line: 2 }]);
  expect(issue?.kind).toBe("design");
  expect(issue?.message).toContain("4 raw colours");
  expect(issue?.detail).toContain("a.css:7");
  expect(designIssue([])).toBeNull();
});
