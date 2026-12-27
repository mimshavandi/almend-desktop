// Generates tokens.css + tokens.ts from tokens.json and verifies WCAG contrast pairs.
// Usage: node scripts/build.mjs            (write files)
//        node scripts/build.mjs --check    (fail if files are stale or contrast fails)
import { baseProblems, minify as baseMinify, selfTest as baseSelfTest } from "./base-check.mjs";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const t = JSON.parse(readFileSync(join(root, "tokens.json"), "utf8"));
const check = process.argv.includes("--check");

const lum = (hex) => {
  const n = hex.replace("#", "");
  const c = [0, 2, 4].map((i) => parseInt(n.slice(i, i + 2), 16) / 255)
    .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

let failures = 0;
const report = [];
for (const mode of ["light", "dark"]) {
  for (const [fg, bg, min] of t.contrast) {
    const r = ratio(t.color[mode][fg], t.color[mode][bg]);
    const ok = r >= min;
    if (!ok) failures++;
    report.push(`${ok ? "ok  " : "FAIL"} ${mode.padEnd(5)} ${fg} on ${bg}: ${r.toFixed(2)} (min ${min})`);
  }
}

const vars = (obj, prefix) => Object.entries(obj).map(([k, v]) => `  --dn-${prefix}${k}: ${v};`).join("\n");
const textVars = Object.entries(t.text).map(([k, [s, l]]) => `  --dn-text-${k}: ${s};\n  --dn-leading-${k}: ${l};`).join("\n");
const common = [
  vars(t.font, "font-"), textVars, vars(t.weight, "weight-"), vars(t.space, "space-"),
  vars(t.radius, "radius-"), vars(t.motion, "motion-"), vars(t.layout, ""), vars(t.z, "z-"),
].join("\n");
const mode = (m) => `${vars(t.color[m], "color-")}\n${vars(t.shadow[m], "shadow-")}\n  color-scheme: ${m};`;

const css = `/* GENERATED from tokens.json by scripts/build.mjs — do not edit. ADR-0010. */
:root {
${common}
${mode("light")}
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
${mode("dark").replace(/^/gm, "  ")}
  }
}
:root[data-theme="dark"] {
${mode("dark")}
}
@media (prefers-reduced-motion: reduce) {
  :root { --dn-motion-fast: 0ms; --dn-motion-base: 0ms; --dn-motion-slow: 0ms; }
}
`;

const names = (obj, prefix) => Object.keys(obj).map((k) => `"${prefix}${k}"`).join(" | ");
const ts = `// GENERATED from tokens.json by scripts/build.mjs — do not edit. ADR-0010.
export type ColorToken = ${names(t.color.light, "")};
export type SpaceToken = ${names(t.space, "")};
export type RadiusToken = ${names(t.radius, "")};
export type TextToken = ${names(t.text, "")};
/** \`var(--dn-color-…)\` for a colour role. Never use raw hex in components. */
export const color = (role: ColorToken): string => \`var(--dn-color-\${role})\`;
export const space = (step: SpaceToken): string => \`var(--dn-space-\${step})\`;
export const radius = (r: RadiusToken): string => \`var(--dn-radius-\${r})\`;
`;

// The starter tokens for html and react artifacts (ADR-0010 Amendment A): only the names in
// artifact-tokens.allowlist, generated from the JSON above (never scraped from tokens.css).
const ALLOWED_PREFIX = /^--dn-(color|space|radius|font|text|leading|weight|shadow|motion)-/;
const NEVER = /^--dn-(color-(local|sidebar|overlay)|space-0$|z-|sidebar|chat|artifact|titlebar|composer|hit)/;
const allowlist = readFileSync(join(root, "artifact-tokens.allowlist"), "utf8")
  .split("\n").map((l) => l.trim()).filter((l) => l !== "" && !l.startsWith("#"));
const flat = (m) => {
  const own = (obj, prefix) => Object.entries(obj).map(([k, v]) => [`--dn-${prefix}${k}`, v]);
  const text = Object.entries(t.text).flatMap(([k, [s, l]]) => [[`--dn-text-${k}`, s], [`--dn-leading-${k}`, l]]);
  return new Map([
    ...own(t.font, "font-"), ...text, ...own(t.weight, "weight-"), ...own(t.space, "space-"),
    ...own(t.radius, "radius-"), ...own(t.motion, "motion-"),
    ...own(t.color[m], "color-"), ...own(t.shadow[m], "shadow-"),
  ]);
};
const byMode = { light: flat("light"), dark: flat("dark") };
let allowFail = false;
const seen = new Set();
for (const n of allowlist) {
  if (seen.has(n)) { console.error(`artifact-tokens.allowlist: ${n} is listed twice`); allowFail = true; }
  seen.add(n);
  if (!ALLOWED_PREFIX.test(n) || NEVER.test(n)) { console.error(`artifact-tokens.allowlist: ${n} may not be exposed to artifacts`); allowFail = true; }
  if (!byMode.light.has(n) || !byMode.dark.has(n)) { console.error(`artifact-tokens.allowlist: ${n} is not in tokens.json`); allowFail = true; }
}
if (allowFail) process.exit(1);
const block = (m) => allowlist.map((n) => `${n}:${byMode[m].get(n)};`).join("");
const motion = allowlist.filter((n) => /^--dn-motion-(fast|base|slow)$/.test(n));
const reduced = motion.length ? `@media (prefers-reduced-motion:reduce){:root{${motion.map((n) => `${n}:0ms;`).join("")}}}` : "";
const differ = (m) => allowlist.filter((n) => byMode.light.get(n) !== byMode.dark.get(n)).map((n) => `${n}:${byMode[m].get(n)};`).join("");
// A page that paints itself light in the dark app, or dark in the light app, gets its own scheme:
// the frame's bridge sets data-dn-scheme on <html> (runtime/scheme.ts, #1685). Same names, so the
// set stays the 64 of ADR-0010 Amendment A; only the theme's colours and shadows change. The
// attribute sits in :where() so these blocks weigh as much as :root: they follow the theme above,
// and a custom design's own :root (the dn-design style, later in the document) still wins.
const pageScheme = `:root:where([data-dn-scheme=light]){${differ("light")}color-scheme:light}:root:where([data-dn-scheme=dark]){${differ("dark")}color-scheme:dark}`;
const artifact = {
  system: `:root{${block("light")}color-scheme:light dark}@media (prefers-color-scheme:dark){:root{${differ("dark")}}}${pageScheme}${reduced}`,
  light: `:root{${block("light")}color-scheme:light}${pageScheme}${reduced}`,
  dark: `:root{${block("dark")}color-scheme:dark}${pageScheme}${reduced}`,
};
// The Design System card (docs/design/artifact-starter.html) shows the same values: its token
// blocks must equal the generated ones, name for name. A missing card fails the build.
const cardPath = join(root, "..", "..", "docs", "design", "artifact-starter.html");
const card = existsSync(cardPath) ? readFileSync(cardPath, "utf8") : null;
if (card === null) { console.error("docs/design/artifact-starter.html is missing: the card is part of the starter tokens (ADR-0010 Amendment A)"); process.exit(1); }
for (const m of ["light", "dark"]) {
  const body = new RegExp(`^\\.theme-${m}\\{([^}]*)\\}`, "m").exec(card)?.[1];
  if (body === undefined) { console.error(`artifact-starter.html has no .theme-${m} block`); process.exit(1); }
  const shown = new Map([...body.matchAll(/(--dn-[a-z0-9-]+):([^;]*);/g)].map((x) => [x[1], x[2]]));
  const bad = allowlist.filter((n) => shown.get(n) !== String(byMode[m].get(n)));
  if (bad.length || shown.size !== allowlist.length) {
    console.error(`artifact-starter.html .theme-${m} differs from the generated tokens (${bad.length ? bad.join(", ") : "extra names"}); copy them from artifact-tokens.css`);
    process.exit(1);
  }
}

// The emitted text is checked as text, in both themes: exactly the allowlist, nothing else.
const declared = (text) => [...text.matchAll(/(--dn-[a-z0-9-]+):/g)].map((m) => m[1]);
const sameSet = (x, y) => x.length === y.length && x.every((n) => y.includes(n));
for (const m of ["light", "dark"]) {
  if (!sameSet([...new Set(declared(artifact[m]))], allowlist)) {
    console.error(`artifact style (${m}): its names differ from artifact-tokens.allowlist`); process.exit(1);
  }
}
const systemLight = artifact.system.split("@media")[0];
if (!sameSet([...new Set(declared(systemLight))], allowlist) || declared(artifact.system).some((n) => !allowlist.includes(n))) {
  console.error("artifact style (system): its names differ from artifact-tokens.allowlist"); process.exit(1);
}
if (allowlist.length !== 64) { console.error(`artifact-tokens.allowlist has ${allowlist.length} names; the accepted set is 64 (ADR-0010 Amendment A): change the ADR first`); process.exit(1); }

const artifactCss = `/* GENERATED from tokens.json and artifact-tokens.allowlist by scripts/build.mjs — do not edit. ADR-0010 Amendment A. The style an html or react artifact gets when the app follows the system theme. */\n${artifact.system}\n`;
// The scroll bar's colour (token color.scrollbar) for every artifact document, as one plain rule on
// :where(:root) (no specificity: any page rule wins) and not as an exposed variable (the exposed set is fixed by ADR-0010 Amendment A). The
// artifact's own CSS comes later and may override it.
const bar = () => `${t.color.dark.scrollbar} transparent`;
const scrollbar = {
  system: `@media (prefers-color-scheme:dark){:where(:root){scrollbar-color:${bar()}}}`,
  light: "",
  dark: `:where(:root){scrollbar-color:${bar()}}`,
};
const artifactTs = `// GENERATED from tokens.json and artifact-tokens.allowlist by scripts/build.mjs — do not edit. ADR-0010 Amendment A.
/** The style text an html or react artifact document gets, by the app's theme: following the system, or forced. */
export const ARTIFACT_STYLE = ${JSON.stringify(artifact, null, 2)} as const;
export type ArtifactTheme = keyof typeof ARTIFACT_STYLE;
/** The colour names of the allowlist, for the frame's page-scheme check (runtime/scheme.ts). */
export const ARTIFACT_COLORS = ${JSON.stringify(allowlist.filter((n) => n.startsWith("--dn-color-")))} as const;
/** The scroll bar colour of every artifact document (token color.scrollbar), by theme. */
export const SCROLLBAR_STYLE = ${JSON.stringify(scrollbar, null, 2)} as const;
`;

// The base layer (ADR-0024 Amendment D, D.8 item 1): one @layer dn-base block, :where() selectors only,
// allowlisted tokens only, no forbidden construct, and within the size budget (D.6).
const BASE_BUDGET = 5000;
const baseSrc = readFileSync(join(root, "artifact-base.css"), "utf8");
const baseFail = (list) => { for (const m of list) console.error(`artifact-base.css: ${m}`); process.exit(1); };
const selfBad = baseSelfTest(allowlist);
if (selfBad.length) { for (const m of selfBad) console.error(`base-check self-test: ${m}`); process.exit(1); }
const baseBad = baseProblems(baseSrc, allowlist, BASE_BUDGET);
if (baseBad.length) baseFail(baseBad);
const baseMin = baseMinify(baseSrc);
const baseTs = `// GENERATED from artifact-base.css by scripts/build.mjs — do not edit. ADR-0024 Amendment D.
/** The base layer html and react artifact documents get after the starter tokens, minified. */
export const ARTIFACT_BASE = ${JSON.stringify(baseMin)};
`;

const out = { "tokens.css": css, "tokens.ts": ts, "artifact-tokens.css": artifactCss, "artifact-tokens.ts": artifactTs, "artifact-base.ts": baseTs };
let stale = false;
for (const [f, body] of Object.entries(out)) {
  const p = join(root, f);
  if (check) { if (!existsSync(p) || readFileSync(p, "utf8") !== body) { stale = true; console.error(`stale: ${f} (run node scripts/build.mjs)`); } }
  else writeFileSync(p, body);
}
console.log(report.join("\n"));
if (failures) console.error(`${failures} contrast pair(s) below minimum`);
process.exit(failures || stale ? 1 : 0);
