// Finds words a person reads that are written in the code instead of in a catalogue (ADR-0048).
//
// It reads a source file the way the compiler does (`parseAst`, which Vite ships) and reports:
//   - text between JSX tags (`<button>Save</button>`),
//   - a string given to a prop that is shown or spoken (`title`, `aria-label`, `placeholder`, `label`, …),
//     and an object property with such a name (`{ label: "Rename" }`),
//   - a string a JSX child expression picks (`{ok ? "Saved" : "Failed"}`, `{`Hello ${name}`}`),
//   - a string given to a call that shows text (`toast(…)`, `notify.error(…)`; see `SINKS`).
// A string with no word in it (`·`, `…`, `/`, the `N` of ⌘N) is not text. Names, ids and CSS classes are not in
// those places, so they are not reported.
//
// A line that must keep an English word on purpose (a name, a code) says why with
// `// i18n-ok: <reason>` on that line or the one above; without a reason it does not count.
//
// `converted.test.ts` runs this over the files whose text has moved to a catalogue, so a new
// hard-coded string in one of them fails CI (a ratchet: files are added there, never removed).
// Test tooling only: the app never imports this file.

import { parseAst } from "vite";

export interface Finding {
  line: number;
  /** Where the string is: `text`, `prop title`, `child`, `call toast`. */
  where: string;
  text: string;
}

/** Props (and object properties) whose value a person sees, hears or reads out. */
export const TEXT_PROPS: ReadonlySet<string> = new Set([
  "title",
  "label",
  "aria-label",
  "aria-description",
  "aria-roledescription",
  "aria-valuetext",
  "placeholder",
  "alt",
  "description",
  "hint",
  "heading",
  "message",
  "caption",
  "tooltip",
  "emptyText",
  "unavailable",
]);

/** Calls whose string arguments are shown: `toast(…)`, `toast.error(…)`. */
export const SINKS: ReadonlySet<string> = new Set(["toast", "showToast", "notify"]);

type Node = { type: string; start: number; end: number; [key: string]: unknown };

/** A word: two letters in a row. One letter is a key (`N` in ⌘N) or a symbol, not text to translate. */
const hasLetter = (s: string) => /\p{L}{2}/u.test(s);

/** A capital letter, a word, a space, another word: how a message starts (`Couldn't save it.`). */
const SENTENCE = /^\p{Lu}\p{L}*['’]?\p{L}*\s+\p{L}/u;

/** The strings an expression can evaluate to, through `?:`, `&&`, `||`, `??`, `+` and templates. */
function stringsOf(e: Node | null | undefined, out: { node: Node; text: string }[] = [], quasi?: (q: Node) => void): { node: Node; text: string }[] {
  if (e === null || e === undefined) return out;
  switch (e.type) {
    case "Literal":
      if (typeof e.value === "string") out.push({ node: e, text: e.value });
      break;
    case "TemplateLiteral":
      for (const q of e.quasis as Node[]) quasi?.(q);
      out.push({ node: e, text: (e.quasis as { value: { cooked: string | null } }[]).map((q) => q.value.cooked ?? "").join("…") });
      break;
    case "ConditionalExpression":
      stringsOf(e.consequent as Node, out, quasi);
      stringsOf(e.alternate as Node, out, quasi);
      break;
    case "LogicalExpression":
      stringsOf(e.left as Node, out, quasi);
      stringsOf(e.right as Node, out, quasi);
      break;
    case "BinaryExpression":
      if (e.operator === "+") {
        stringsOf(e.left as Node, out, quasi);
        stringsOf(e.right as Node, out, quasi);
      }
      break;
    case "ParenthesizedExpression":
    case "TSAsExpression":
    case "TSNonNullExpression":
      stringsOf(e.expression as Node, out, quasi);
      break;
  }
  return out;
}

export function findHardcoded(source: string, file: string): Finding[] {
  const ast = parseAst(source, { lang: file.endsWith("x") ? "tsx" : "ts" }) as unknown as Node;
  const lineAt = (offset: number) => source.slice(0, offset).split("\n").length;
  const lines = source.split("\n");
  const found: Finding[] = [];

  /** `// i18n-ok: reason` on the line or the one above. */
  const allowed = (line: number) =>
    [lines[line - 1], lines[line - 2]].some((l) => l !== undefined && /\/\/\s*i18n-ok:\s*\S/.test(l)) ||
    [lines[line - 1], lines[line - 2]].some((l) => l !== undefined && /\{\s*\/\*\s*i18n-ok:\s*\S[^*]*\*\/\s*\}/.test(l));

  /** Strings already reported, so the sentence rule doesn't report them twice. */
  const seen = new Set<Node>();
  const add = (node: Node, where: string, text: string) => {
    seen.add(node);
    const line = lineAt(node.start);
    if (!allowed(line)) found.push({ line, where, text: text.replace(/\s+/g, " ").trim() });
  };

  const strings = (e: Node | null | undefined) => stringsOf(e, [], (q) => seen.add(q));
  const report = (e: Node | null | undefined, where: string) => {
    for (const s of strings(e)) if (hasLetter(s.text)) add(s.node, where, s.text);
  };

  const calleeName = (callee: Node): string | null => {
    if (callee.type === "Identifier") return callee.name as string;
    if (callee.type === "MemberExpression") return calleeName(callee.object as Node);
    return null;
  };

  const visit = (n: unknown): void => {
    if (Array.isArray(n)) return n.forEach(visit);
    if (n === null || typeof n !== "object") return;
    const node = n as Node;
    if (typeof node.type === "string") {
      switch (node.type) {
        case "JSXText": {
          const text = node.value as string;
          if (hasLetter(text)) add(node, "text", text);
          break;
        }
        case "JSXAttribute": {
          const name = (node.name as { type: string; name?: string }).name;
          if (name !== undefined && TEXT_PROPS.has(name) && node.value) {
            const value = node.value as Node;
            if (value.type === "JSXExpressionContainer") report(value.expression as Node, `prop ${name}`);
            else report(value, `prop ${name}`);
          }
          break;
        }
        case "JSXExpressionContainer": {
          // A child, not a prop's value: props are handled with their attribute.
          if (node.parentKind === "child") report(node.expression as Node, "child");
          break;
        }
        case "Property": {
          const key = node.key as { type: string; name?: string; value?: unknown };
          const name = key.type === "Identifier" ? key.name : typeof key.value === "string" ? key.value : undefined;
          if (name !== undefined && TEXT_PROPS.has(name)) report(node.value as Node, `property ${name}`);
          break;
        }
        case "Literal": {
          // A sentence wherever it is: a capital letter, then words (`"Couldn't save it."`). Imports and
          // JSX attribute strings that are not text (`className="Foo bar"` is lower case) don't match.
          if (typeof node.value === "string" && SENTENCE.test(node.value) && !seen.has(node)) add(node, "sentence", node.value);
          break;
        }
        case "TemplateElement": {
          const cooked = (node.value as { cooked: string | null }).cooked;
          if (cooked !== null && SENTENCE.test(cooked) && !seen.has(node)) add(node, "sentence", cooked);
          break;
        }
        case "CallExpression": {
          const name = calleeName(node.callee as Node);
          if (name !== null && SINKS.has(name)) for (const a of node.arguments as Node[]) report(a, `call ${name}`);
          break;
        }
        case "JSXElement":
        case "JSXFragment":
          for (const c of node.children as Node[]) if (c.type === "JSXExpressionContainer") c.parentKind = "child";
          break;
      }
    }
    for (const key of Object.keys(node)) if (key !== "parentKind") visit(node[key]);
  };
  visit(ast);
  return found.sort((a, b) => a.line - b.line);
}

/** The names a screen gives its text function: `const t = useT("sidebar")`, and `tc` for a second area. */
const TEXT_FUNCTION = /^(?:t|tc)$/;

/**
 * The message ids a file asks for: `t("new-chat")`, `t.attr("step", "title")`, and both arms of
 * `t(ok ? "saved" : "failed")`. An id built at run time can't be found; write it out in full.
 */
export function usedMessageIds(source: string, file: string): string[] {
  const ast = parseAst(source, { lang: file.endsWith("x") ? "tsx" : "ts" }) as unknown as Node;
  const ids = new Set<string>();
  const visit = (n: unknown): void => {
    if (Array.isArray(n)) return n.forEach(visit);
    if (n === null || typeof n !== "object") return;
    const node = n as Node;
    if (node.type === "CallExpression") {
      const callee = node.callee as Node;
      const first = (node.arguments as Node[])[0];
      const direct = callee.type === "Identifier" && TEXT_FUNCTION.test(callee.name as string);
      const attr =
        callee.type === "MemberExpression" &&
        (callee.object as Node).type === "Identifier" &&
        TEXT_FUNCTION.test((callee.object as Node).name as string) &&
        (callee.property as Node).name === "attr";
      if ((direct || attr) && first !== undefined) for (const s of stringsOf(first)) ids.add(s.text);
    }
    for (const key of Object.keys(node)) visit(node[key]);
  };
  visit(ast);
  return [...ids].sort();
}
