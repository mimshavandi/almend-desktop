/**
 * One bracket scanner for the fix prompt and the region picker: which `( [ {` are left open and
 * which closers have no opener, by a plain scan that skips quoted text, template literals, `//`
 * and block comments and (simply) regex literals. A hint, not a parse: JSX text and odd
 * constructs can still fool it, but the common false positives (a `:)` in a string, a bracket in
 * a comment, an apostrophe in a word) do not.
 */
export interface Bracket { ch: string; line: number }
export interface BracketScan { open: Bracket[]; stray: Bracket[] }

const PAIRS: Record<string, string> = { ")": "(", "]": "[", "}": "{" };
const REGEX_AFTER = "(,=:[!&|?{};";

/** `firstLine` numbers the first of `lines` (default 1). */
export function scanBrackets(lines: string[], firstLine = 1): BracketScan {
  const open: Bracket[] = [];
  const stray: Bracket[] = [];
  let block = false;
  let template = false;
  lines.forEach((text, n) => {
    let quote = "";
    let prev = "";
    for (let k = 0; k < text.length; k++) {
      const c = text[k] as string;
      if (block) {
        if (c === "*" && text[k + 1] === "/") { block = false; k++; }
        continue;
      }
      if (template) {
        if (c === "\\") k++;
        else if (c === "`") template = false;
        continue;
      }
      if (quote) {
        if (c === "\\") k++;
        else if (c === quote) { quote = ""; prev = c; }
        continue;
      }
      if (c === "/" && text[k + 1] === "/") break;
      if (c === "/" && text[k + 1] === "*") { block = true; k++; continue; }
      if (c === "`") { template = true; continue; }
      // A `'` is a quote unless it follows a word character (an apostrophe in text), except after
      // a keyword that takes a value (`return '('`, `case 'a'`, `from 'x'`).
      if (c === '"' || (c === "'" && (!/[A-Za-z0-9]/.test(prev) || /(?:return|case|from|typeof|in|of)\s*$/.test(text.slice(0, k))))) { quote = c; continue; }
      if (c === "/" && (prev === "" || REGEX_AFTER.includes(prev))) {
        let j = k + 1;
        let closed = false;
        while (j < text.length) {
          if (text[j] === "\\") j++;
          else if (text[j] === "/") { closed = true; break; }
          j++;
        }
        if (closed) { k = j; prev = "/"; continue; }
      }
      if ("([{".includes(c)) open.push({ ch: c, line: firstLine + n });
      else if (PAIRS[c]) {
        if (open.length > 0 && open[open.length - 1]?.ch === PAIRS[c]) open.pop();
        else stray.push({ ch: c, line: firstLine + n });
      }
      if (c.trim() !== "") prev = c;
    }
  });
  return { open, stray };
}
