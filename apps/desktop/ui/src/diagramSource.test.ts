import { describe, expect, it } from "vitest";
import { normaliseDiagram } from "../../../../ui/artifact-sandbox/src/runtime/diagram";

const D = "graph TD\n  A --> B";

describe("normaliseDiagram", () => {
  it("takes off a surrounding fence, whatever its kind", () => {
    for (const c of ["```mermaid\n" + D + "\n```", "```\n" + D + "\n```\n", "````mermaid\n" + D + "\n````", "~~~mermaid\n" + D + "\n~~~", "```mermaid\r\n" + D + "\r\n```"]) {
      expect(normaliseDiagram(c).replace(/\r/g, "")).toBe(D);
    }
  });
  it("takes off the language word left at the start", () => {
    expect(normaliseDiagram("mermaid graph LR A --> B")).toBe("graph LR A --> B");
    expect(normaliseDiagram("mermaid\n" + D)).toBe(D);
    expect(normaliseDiagram("```mermaid\nmermaid\n" + D + "\n```")).toBe(D);
  });
  it("never takes half a fence and leaves a plain diagram alone", () => {
    expect(normaliseDiagram("```mermaid\n" + D)).toBe("```mermaid\n" + D);
    expect(normaliseDiagram(D)).toBe(D);
    expect(normaliseDiagram("mermaid")).toBe("mermaid");
    expect(normaliseDiagram("mermaidish x")).toBe("mermaidish x");
  });
});
