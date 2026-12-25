import mermaid from "mermaid";
import { normaliseDiagram } from "./diagram";
import { readSource, showError } from "./source";

// dagre layout: mermaid 12 defaults to ELK, which is stubbed out of the bundle (licence, see build.mjs).
mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: "default", layout: "dagre" });

/**
 * Mermaid's "No diagram type detected" echoes the text back, which hides what is wrong from a
 * model that wrapped it in a fence. Say what the diagram must look like.
 */
export const TYPE_HINT = "The diagram must start with its type (for example `graph TD`), with no ``` fences.";
function withHint(e: unknown): unknown {
  if (!(e instanceof Error) || !/no diagram type detected/i.test(e.message)) return e;
  const hinted = new Error(`${e.message}\n\n${TYPE_HINT}`);
  if (e.stack) hinted.stack = e.stack;
  return hinted;
}

const root = document.getElementById("root");
mermaid
  .render("dn-mermaid", normaliseDiagram(readSource()))
  .then(({ svg }) => {
    if (root) root.innerHTML = svg;
  })
  .catch((e: unknown) => showError("Mermaid diagram has an error", withHint(e)));
