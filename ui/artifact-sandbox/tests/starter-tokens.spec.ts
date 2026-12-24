// The starter tokens (ADR-0010 Amendment A): pure checks on the built document, no browser needed.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
// @ts-expect-error the built bundle has no types next to it; the exported names are the source's
import { buildDocument } from "../dist/index.js";
import { frame, openDemo, show } from "./helpers";

type Build = (type: unknown, content: string, rt: { bridge: string; renderer?: string }, opts: Record<string, unknown>) => string;
const build = buildDocument as Build;
const rt = { bridge: "/*bridge*/", renderer: "/*renderer*/" };
const allowlist = readFileSync(new URL("../../design-tokens/artifact-tokens.allowlist", import.meta.url), "utf8")
  .split("\n")
  .map((l) => l.trim())
  .filter((l) => l !== "" && !l.startsWith("#"));
const starter = (html: string): string | null => /<style id="dn-starter">([^<]*)<\/style>/.exec(html)?.[1] ?? null;
const names = (css: string): string[] => [...new Set([...css.matchAll(/(--dn-[a-z0-9-]+):/g)].map((m) => m[1] as string))];

const kinds: [string, unknown, string][] = [
  ["html", { kind: "html" }, "<p>hi</p>"],
  ["react", { kind: "react" }, "export default () => null"],
  ["svg", { kind: "svg" }, "<svg></svg>"],
  ["markdown", { kind: "markdown" }, "# hi"],
  ["mermaid", { kind: "mermaid" }, "graph TD; A-->B"],
  ["code", { kind: "code", language: "js" }, "x"],
];

test("only html and react documents get the starter style", () => {
  for (const [name, type, content] of kinds) {
    const css = starter(build(type, content, rt, { nonce: "n" }));
    if (name === "html" || name === "react") expect(css, name).not.toBeNull();
    else expect(css, name).toBeNull();
  }
});

test("the style holds exactly the allowlist, in every theme, and no app-only name", () => {
  expect(allowlist).toHaveLength(64);
  for (const theme of ["system", "light", "dark"]) {
    const css = starter(build({ kind: "html" }, "<p>x</p>", rt, { nonce: "n", theme })) as string;
    const found = names(css);
    expect(found.sort(), theme).toEqual([...allowlist].sort());
    expect(css).not.toMatch(/--dn-(color-(local|sidebar|overlay)|space-0|z-|sidebar|chat|titlebar|composer|hit)/);
  }
  const system = starter(build({ kind: "html" }, "", rt, { nonce: "n" })) as string;
  expect(system).toContain("color-scheme:light dark");
  expect(system).toContain("prefers-color-scheme:dark");
  expect(starter(build({ kind: "html" }, "", rt, { nonce: "n", theme: "light" }))).toContain("color-scheme:light}");
  expect(starter(build({ kind: "html" }, "", rt, { nonce: "n", theme: "dark" }))).not.toContain("prefers-color-scheme");
  expect(system).toContain("prefers-reduced-motion:reduce");
});

// Pinned: a change to a token value, the allowlist or the generator changes these and must be
// made on purpose (rerun `node ui/design-tokens/scripts/build.mjs`, then update the hashes).
const GOLDEN: Record<string, string> = {
  system: "97c338fd5f4bc23485cc81dde09dfb1549f7f8998649b742e09d73ed7e85d26c",
  light: "ffc71f0369cc9b754a8aba81565a2682219234cb1c93306cbc7bba59c3f378d3",
  dark: "ef982008adfe71b2394030a7b26f6edb163bd08c57fe172cea4bce5d7dd84040",
};

test("the style is the pinned one, whatever else the app settings are", () => {
  const options: Record<string, unknown>[] = [
    { nonce: "one" },
    {
      nonce: "two",
      allowNetwork: true,
      libSources: "http://example.test/lib/",
      files: [{ path: "index.tsx", body: { text: "x" } }],
    },
  ];
  for (const [theme, hash] of Object.entries(GOLDEN)) {
    for (const o of options) {
      for (const [type, content] of [[{ kind: "html" }, "<p>a</p>"], [{ kind: "react" }, "different"]] as const) {
        const css = starter(build(type, content, rt, { ...o, theme })) as string;
        expect(createHash("sha256").update(css).digest("hex"), `${theme} ${type.kind}`).toBe(hash);
      }
    }
  }
});

test("the theme the host gives the view reaches the artifact's document", async ({ page }) => {
  for (const theme of ["light", "dark"] as const) {
    await page.goto(`/demo/index.html?theme=${theme}`);
    await expect(page.getByTestId("op-create")).toBeVisible();
    await show(page, { kind: "html" }, "<p>themed</p>");
    const f = frame(page);
    await expect(f.getByText("themed")).toBeVisible();
    const css = (await f.locator("#dn-starter").textContent()) ?? "";
    expect(createHash("sha256").update(css).digest("hex")).toBe(GOLDEN[theme]);
    expect(css).not.toContain("prefers-color-scheme");
  }
  await openDemo(page);
  await show(page, { kind: "html" }, "<p>system</p>");
  const css = (await frame(page).locator("#dn-starter").textContent()) ?? "";
  expect(createHash("sha256").update(css).digest("hex")).toBe(GOLDEN["system"]);
});

// The artifact's design (ADR-0040): CSS the host compiled, set again after the starter tokens.
const designOf = (html: string): string | null => /<style id="dn-design">([^<]*)<\/style>/.exec(html)?.[1] ?? null;

test("a design's CSS follows the starter style in html and react documents only", () => {
  const css = ":root{--dn-color-accent:#A8501C;}";
  for (const [name, type, content] of kinds) {
    const html = build(type, content, rt, { nonce: "n", designCss: css });
    if (name === "html" || name === "react") {
      expect(designOf(html), name).toBe(css);
      expect(html.indexOf('id="dn-design"'), name).toBeGreaterThan(html.indexOf('id="dn-starter"'));
    } else {
      expect(designOf(html), name).toBeNull();
    }
  }
  // No design, no style: the document is the one it was before designs existed.
  expect(designOf(build({ kind: "html" }, "<p>x</p>", rt, { nonce: "n" }))).toBeNull();
  expect(starter(build({ kind: "html" }, "", rt, { nonce: "n", designCss: css }))).not.toContain("A8501C");
});

test("the frame refuses a design that is too long or could end the style element", () => {
  const html = (designCss: string) => build({ kind: "html" }, "", rt, { nonce: "n", designCss });
  expect(() => html("</style><script>alert(1)</script>")).toThrow(/refused/);
  expect(() => html("a{}<")).toThrow(/refused/);
  expect(() => html(`:root{${"a".repeat(20000)}}`)).toThrow(/refused/);
  // The same text for a type that takes no design is never looked at.
  expect(() => build({ kind: "markdown" }, "x", rt, { nonce: "n", designCss: "</style>" })).not.toThrow();
});
