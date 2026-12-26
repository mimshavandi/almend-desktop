// What `dn eval artifacts` asks of a React page: does it compile the way the sandbox compiles
// it, does a top-level name get defined twice, and what "Ask to fix" message would the app send.
// Reads {"content", "id", "title", "version"} from stdin, writes one JSON line. Needs the
// sandbox's node_modules (a developer machine), so the eval only calls it for cases that ask.
import { transform } from "sucrase";
import { buildFixPrompt } from "../src/fix.ts";

const input = JSON.parse(await new Promise((res) => {
  let s = "";
  process.stdin.setEncoding("utf8").on("data", (d) => (s += d)).on("end", () => res(s));
}));

const issues = [];
try {
  transform(input.content, {
    transforms: ["jsx", "typescript", "imports"],
    jsxRuntime: "automatic",
    production: true,
    filePath: "artifact.tsx",
  });
} catch (e) {
  issues.push({
    kind: "error",
    message: "React artifact has a syntax error",
    detail: String(e && e.message ? e.message : e),
  });
}

// A top-level `function Name` or `const Name =` defined more than once (the second silently
// wins, or the file fails to compile).
const seen = new Map();
for (const m of input.content.matchAll(/^(?:export\s+)?(?:default\s+)?(?:async\s+)?(?:function\s*\*?\s*|(?:const|let|var|class)\s+)([A-Za-z_$][\w$]*)/gm)) {
  seen.set(m[1], (seen.get(m[1]) ?? 0) + 1);
}
const duplicates = [...seen].filter(([, n]) => n > 1).map(([name]) => name);

const prompt = issues.length > 0
  ? buildFixPrompt(input.id, input.title, input.version, issues, { kind: "react", sources: process.env.EVAL_NO_PAGE_LINES ? undefined : [{ path: "the page", content: input.content }] })
  : null;
process.stdout.write(JSON.stringify({ compiles: issues.length === 0, issues, duplicates, prompt }) + "\n");
