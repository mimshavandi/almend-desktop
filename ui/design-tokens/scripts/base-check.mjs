// The checks on the artifact base layer (ADR-0024 Amendment D, D.8 item 1), kept apart from the
// build so they can test themselves. No CSS parser (that would be a new dependency): the sheet is
// held to a small subset that plain text checks can police, and anything outside it is refused.

/** The minified form of a source sheet: comments gone, whitespace collapsed. */
export function minify(src) {
  return src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\s+/g, " ").replace(/\s*([{};,])\s*/g, "$1").trim();
}

const SELECTOR = /^:where\([^()]*(\([^()]*\)[^()]*)*\)(,:where\([^()]*(\([^()]*\)[^()]*)*\))*$/;
const FORBIDDEN = [
  [/!\s*important/, "!important"],
  [/@import/, "@import"],
  [/url\(/, "url()"],
  [/image-set|src\(/, "image-set or src()"],
  [/position\s*:/, "position"],
  [/expression\(|behavior\s*:|-moz-binding/, "script-like values"],
  [/@(?!layer)/, "an at-rule other than @layer"],
  [/(^|[{;])\s*--/, "a custom-property definition"],
];

/** Everything wrong with a source sheet; an empty list means it passes. `budget` is in bytes. */
export function baseProblems(src, allowlist, budget) {
  const out = [];
  const bare = src.replace(/\/\*[\s\S]*?\*\//g, "");
  // No escapes, no strings, no markup: nothing can hide a word from the checks below or end the
  // <style> element it is placed in, and a "}" inside a string cannot confuse the rule split.
  for (const [ch, name] of [["\\", "a backslash"], ['"', "a double quote"], ["'", "a single quote"], ["<", "a '<'"]]) {
    if (bare.includes(ch)) out.push(`${name} is not allowed`);
  }
  const min = minify(src).toLowerCase();
  const m = /^@layer dn-base\{([\s\S]*)\}$/.exec(min);
  if (!m) { out.push("it must be one @layer dn-base block and nothing else"); return out; }
  // The layer's closing brace must be the last character: nothing may follow the block.
  let depth = 0;
  for (let i = 0; i < min.length; i++) {
    if (min[i] === "{") depth++;
    else if (min[i] === "}" && --depth === 0 && i !== min.length - 1) { out.push("something follows the @layer dn-base block"); return out; }
  }
  for (const rule of m[1].split("}").map((r) => r.trim()).filter(Boolean)) {
    const [sel, body] = [rule.split("{")[0], rule.split("{").slice(1).join("{")];
    if (!SELECTOR.test(sel)) out.push(`selector ${sel} is not made of :where() only`);
    if (body.includes("{")) out.push(`a nested block in ${sel} is not allowed`);
  }
  for (const v of min.matchAll(/var\((--[a-z0-9-]+)/g)) if (!allowlist.includes(v[1])) out.push(`${v[1]} is not in artifact-tokens.allowlist`);
  for (const [re, name] of FORBIDDEN) if (re.test(min)) out.push(`${name} is not allowed`);
  const bytes = Buffer.byteLength(min, "utf8");
  if (bytes > budget) out.push(`${bytes} bytes minified; the budget is ${budget} (ADR-0024 D.6): raise it by amendment`);
  return out;
}

const OK = "@layer dn-base { :where(p) { margin: 0 0 var(--dn-space-3); } }";
const wrap = (decl) => `@layer dn-base { :where(p) { ${decl} } }`;
/** Sheets that must each fail, by what they try. The self-test refuses a check that lets one through. */
export const BAD_SHEETS = {
  "plain position": wrap("position: fixed;"),
  "upper-case position": wrap("POSITION:fixed;"),
  "escaped position": wrap("pos\\ition: fixed;"),
  "important": wrap("color: red !important;"),
  "upper-case important": wrap("color: red !IMPORTANT;"),
  "spaced important": wrap("color: red ! important;"),
  "url": wrap("background: url(x);"),
  "upper-case url": wrap("background: URL(x);"),
  "image-set": wrap("background: image-set(x 1x);"),
  "src()": wrap("background: src(x);"),
  "import": `@import "x.css"; ${OK}`,
  "an unknown at-rule": `@media print { :where(p) { margin: 0; } } ${OK}`,
  "a string with a brace": wrap('content: "}";'),
  "a single-quoted string": wrap("content: 'x';"),
  "a '<'": wrap("content: x</style>;"),
  "a name outside the allowlist": wrap("color: var(--dn-color-sidebar);"),
  "an upper-case name outside the allowlist": wrap("color: VAR(--DN-COLOR-SIDEBAR);"),
  "a selector that is not :where()": "@layer dn-base { p { margin: 0; } }",
  "a mixed selector list": "@layer dn-base { :where(p), a { margin: 0; } }",
  "a custom property": wrap("--x: 1;"),
  "a second block": `${OK} ${OK}`,
  "a rule outside the layer": `${OK} :where(p) { margin: 0; }`,
  "no layer": ":where(p) { margin: 0; }",
  "an expression": wrap("width: expression(1);"),
  "over budget": OK,
};

/** Run the self-test: the good sheet passes, each bad sheet fails. Returns the failures. */
export function selfTest(allowlist) {
  const bad = [];
  if (baseProblems(OK, allowlist, 5000).length) bad.push("the plain good sheet was refused");
  for (const [name, sheet] of Object.entries(BAD_SHEETS)) {
    const budget = name === "over budget" ? 10 : 5000;
    if (baseProblems(sheet, allowlist, budget).length === 0) bad.push(`a sheet with ${name} was let through`);
  }
  return bad;
}
