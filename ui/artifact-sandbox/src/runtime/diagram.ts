/**
 * A diagram's source is the diagram only. Content stored before the host stripped fences
 * (and anything that still reaches the frame) may carry the model's Markdown fence or the
 * fence's language word. Mirrors the host's rule (`strip_diagram_fence`, `strip_mermaid_word`
 * in dn-artifacts): both fence lines go together or not at all; a leading `mermaid` word is
 * never part of a diagram.
 */
export function normaliseDiagram(src: string): string {
  let s = src.trim();
  const lines = s.split(/\r?\n/);
  if (lines.length >= 2) {
    const opener = (lines[0] ?? "").trim();
    const closer = (lines[lines.length - 1] ?? "").trim();
    const ch = opener[0];
    if (ch === "`" || ch === "~") {
      const run = opener.length - opener.replace(new RegExp(`^\\${ch}+`), "").length;
      const closerRun = closer.length - closer.replace(new RegExp(`^\\${ch}+`), "").length;
      const infoOk = ch === "~" || !opener.slice(run).includes("`");
      if (run >= 3 && infoOk && closerRun >= run && closerRun === closer.length) {
        s = lines.slice(1, -1).join("\n").trim();
      }
    }
  }
  const m = /^mermaid(?=\s)\s*([\s\S]+)$/i.exec(s.trimStart());
  const rest = m?.[1]?.trim();
  return rest ? rest : s;
}
