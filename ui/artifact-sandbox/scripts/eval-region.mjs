// Repair mode for `dn eval artifacts --show repair`: the build error of a React page and the
// region of it that the app would show the model (src/region.ts). Reads {"content", "widen"}
// from stdin, writes one JSON line {error, line, from, to, total}. `error` is null when the page
// compiles.
import { transform } from "sucrase";
import { duplicatedNames } from "../src/fix.ts";
import { errorLine, pickRegion } from "../src/region.ts";

const input = JSON.parse(await new Promise((res) => {
  let s = "";
  process.stdin.setEncoding("utf8").on("data", (d) => (s += d)).on("end", () => res(s));
}));
let error = null;
try {
  transform(input.content, { transforms: ["jsx", "typescript", "imports"], jsxRuntime: "automatic", production: true, filePath: "artifact.tsx" });
} catch (e) {
  error = String(e && e.message ? e.message : e);
}
const total = input.content.split("\n").length;
let line = error ? errorLine(error) : undefined;
// A page that compiles but defines a top-level name twice: the app's own duplicate check names the
// second copy.
let note = null;
if (error === null) {
  const dup = duplicatedNames(input.content)[0];
  if (dup) { line = dup.lines[1]; note = `\`${dup.name}\` is defined more than once (lines ${dup.lines.join(", ")})`; }
}
if (!line) {
  process.stdout.write(JSON.stringify({ error: error ?? note, line: null, from: null, to: null, total }) + "\n");
} else {
  const r = pickRegion(input.content, line, input.widen ?? 0);
  process.stdout.write(JSON.stringify({ error: error ?? note, line, from: r.from, to: r.to, total }) + "\n");
}
