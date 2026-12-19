// The starter tokens (ADR-0010 Amendment A): pure checks on the built document, no browser needed.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
// @ts-expect-error the built bundle has no types next to it; the exported names are the source's
import { buildDocument } from "../dist/index.js";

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

test("the style is byte-identical whatever else the app settings are", () => {
  const base = starter(build({ kind: "react" }, "a", rt, { nonce: "one" }));
  const other = starter(
    build({ kind: "react" }, "different content", rt, {
      nonce: "two",
      allowNetwork: true,
      libSources: "http://example.test/lib/",
      files: [{ path: "index.tsx", body: { text: "x" } }],
    }),
  );
  expect(other).toBe(base);
});
