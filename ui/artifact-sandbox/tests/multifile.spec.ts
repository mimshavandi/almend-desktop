// Multi-file React artifacts (ADR-0024 §2): the frame links the version's files itself, from
// the table delivered with the document. What works, what's refused, and that nothing gets out.
import { expect, test, type Page } from "@playwright/test";
import type { ArtifactFile } from "../src/types";
import { SPY, frame, openDemo, spyLog, spyReset } from "./helpers";

const t = (path: string, content: string): ArtifactFile => ({ path, encoding: "text", content });
// A 1×1 red PNG.
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

async function showFiles(page: Page, files: ArtifactFile[]): Promise<void> {
  await page.evaluate((f) => window.dnDemo.showFiles(f), files);
}

const issues = (page: Page) => page.getByTestId("artifact-issues");

test.beforeEach(async ({ page }) => {
  await openDemo(page);
  await spyReset(page);
});

test.afterEach(async ({ page }) => {
  expect(await spyLog(page)).toEqual([]);
});

test("modules, folders, CSS, JSON, CSV, ?raw and an image link up", async ({ page }) => {
  await showFiles(page, [
    t(
      "index.tsx",
      [
        'import "tailwindcss";',
        'import { useState } from "react";',
        'import Chart from "./components/chart";',
        'import { label } from "./lib/util.ts";',
        'import "./styles.css";',
        'import rows from "./data/rows.json";',
        'import csv from "./data/rows.csv";',
        'import src from "./components/chart.tsx?raw";',
        'import dot from "./img/dot.png";',
        "export default function App() {",
        "  const [n, setN] = useState(0);",
        '  return <main className="p-4" data-testid="app"><Chart n={n} /><button onClick={() => setN(n + 1)}>more</button>',
        '    <p data-testid="facts">{[label(rows.length), csv.split("\\n").length, src.includes("export default") ? "raw" : "no"].join(" ")}</p>',
        '    <img data-testid="dot" src={dot} width={4} height={4} /></main>;',
        "}",
      ].join("\n"),
    ),
    t("components/chart.tsx", 'import { label } from "../lib/util";\nexport default ({ n }: { n: number }) => <p data-testid="chart">{label(n)}</p>;'),
    t("components/index.ts", 'export const unused = 1;'),
    t("lib/util.ts", "export const label = (n: number): string => `n=${n}`;"),
    t("styles.css", "[data-testid=chart] { color: rgb(1, 2, 3); }"),
    t("data/rows.json", '[{"a": 1}, {"a": 2}]'),
    t("data/rows.csv", "a,b\n1,2\n3,4"),
    { path: "img/dot.png", encoding: "base64", content: PNG },
  ]);
  const f = frame(page);
  await expect(f.getByTestId("chart")).toHaveText("n=0", { timeout: 15_000 });
  await expect(f.getByTestId("facts")).toHaveText("n=2 3 raw");
  await expect(f.getByTestId("chart")).toHaveCSS("color", "rgb(1, 2, 3)");
  await expect(f.getByTestId("app")).toHaveCSS("padding-top", "16px");
  await f.getByRole("button", { name: "more" }).click();
  await expect(f.getByTestId("chart")).toHaveText("n=1");
  // The image loaded from a blob: URL of its declared type.
  await expect.poll(() => f.getByTestId("dot").evaluate((i: HTMLImageElement) => [i.complete && i.naturalWidth, i.src.slice(0, 5)])).toEqual([1, "blob:"]);
  await expect(issues(page)).toBeHidden();
});

test("CSS url() uses the artifact's own image and font, and nothing else is fetched", async ({ page }) => {
  await showFiles(page, [
    t("index.tsx", 'import "./css/theme.css";\nexport default () => <div data-testid="box" className="box" />;'),
    t(
      "css/theme.css",
      [
        ".box { width: 4px; height: 4px; background: url(../img/dot.png) no-repeat; }",
        // Not files of the artifact: left as written, and the frame's CSP refuses them.
        `.net { background: url(${SPY}/css-url.png); }`,
        ".esc { background: url(../../img/dot.png); }",
        '@font-face { font-family: "Own"; src: url(../fonts/own.woff2) format("woff2"); }',
      ].join("\n"),
    ),
    { path: "img/dot.png", encoding: "base64", content: PNG },
    { path: "fonts/own.woff2", encoding: "base64", content: "AAAA" },
  ]);
  const box = frame(page).getByTestId("box");
  await expect(box).toBeVisible({ timeout: 15_000 });
  await expect.poll(() => box.evaluate((e) => getComputedStyle(e).backgroundImage.slice(0, 10))).toBe('url("blob:');
  // The stylesheet text, as the frame holds it: the font became a data: URL, the rest is as written.
  const css = await frame(page).locator("style").evaluateAll((els) => els.map((e) => e.textContent ?? "").join("\n"));
  expect(css).toContain('src: url("data:font/woff2;base64,AAAA")');
  expect(css).toContain(`url(${SPY}/css-url.png)`);
  expect(css).toContain("url(../../img/dot.png)");
  await expect(issues(page)).toBeHidden();
  await page.waitForTimeout(500);
});

test("an import that isn't a file of the artifact is a clear error, not an empty module", async ({ page }) => {
  for (const [spec, message] of [
    ["./missing", '"./missing" (in index.tsx) isn\'t a file of this artifact'],
    ["../outside", '"../outside" (in index.tsx) isn\'t a file of this artifact'],
    ["./lib/util.ts?eval", 'the only import option is "?raw"'],
    ["./lib", "isn't a file of this artifact"],
    ["lodash", '"lodash" isn\'t available in artifacts'],
    ["/frame/", '"/frame/" isn\'t available in artifacts'],
  ] as const) {
    await showFiles(page, [
      t("index.tsx", `import x from ${JSON.stringify(spec)};\nexport default () => <p>{String(x)}</p>;`),
      t("lib/util.ts", "export const a = 1;"),
    ]);
    await expect(issues(page), spec).toContainText(message, { timeout: 10_000 });
  }
});

test("JSON is parsed, never run", async ({ page }) => {
  await showFiles(page, [
    t("index.tsx", 'import d from "./d.json";\nexport default () => <p>{String(d)}</p>;'),
    t("d.json", `{"a": (function () { fetch("${SPY}/json-ran"); return 1; })()}`),
  ]);
  await expect(issues(page)).toContainText("d.json isn't valid JSON", { timeout: 10_000 });
  await page.waitForTimeout(500);
});

test("a syntax error names its file", async ({ page }) => {
  await showFiles(page, [t("index.tsx", 'import C from "./c";\nexport default C;'), t("c.tsx", "export default () => <p>")]);
  await expect(issues(page)).toContainText("syntax error in c.tsx", { timeout: 10_000 });
});

test("the frame refuses a table that breaks the rules, whatever the host sent", async ({ page }) => {
  const entry = t("index.tsx", "export default () => <p data-testid='ok'>ok</p>;");
  const big = "x".repeat(5 * 1024 * 1024);
  for (const [files, message] of [
    [[t("app.tsx", "")], "there is no index.tsx"],
    [[entry, t("../up.ts", "")], 'file "../up.ts"'],
    [[entry, t("a/./b.ts", "")], 'file "a/./b.ts"'],
    [[entry, t("A.ts", ""), t("a.ts", "")], "listed twice"],
    [[entry, t("x.svg", "<svg/>")], 'file "x.svg"'],
    [[entry, t("x.html", "<p>")], 'file "x.html"'],
    [[entry, t("dot.png", PNG)], "wrong encoding"],
    [[entry, { path: "dot.png", encoding: "base64", content: "no!e" }], "isn't valid Base64"],
    [[entry, ...Array.from({ length: 64 }, (_, i) => t(`f${i}.ts`, ""))], "65 files"],
    [[entry, t("big.txt", big)], "at most 5242880"],
  ] as const) {
    await showFiles(page, [...files]);
    await expect(issues(page), message).toContainText(message, { timeout: 10_000 });
    await expect(frame(page).getByTestId("ok")).toHaveCount(0);
  }
});

test("a module can't reach the host or the network any more than a single file can", async ({ page }) => {
  await showFiles(page, [
    t("index.tsx", 'import { probe } from "./probe";\nprobe();\nexport default () => <p data-testid="ok">ok</p>;'),
    t(
      "probe.ts",
      `export function probe() {
        for (const f of [() => parent.document.title, () => fetch("${SPY}/module-fetch"), () => { new Image().src = "${SPY}/module-img"; }]) {
          try { f(); } catch {}
        }
      }`,
    ),
  ]);
  await expect(frame(page).getByTestId("ok")).toBeVisible({ timeout: 10_000 });
  await page.waitForTimeout(800);
});
