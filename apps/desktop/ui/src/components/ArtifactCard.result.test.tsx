import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { ArtifactCard, resultLine } from "./ArtifactPane";

const html = { kind: "html" } as const;

afterEach(cleanup);

describe("the result line under an artifact card", () => {
  it("says Not tested when nothing tested the version", () => {
    render(<ArtifactCard title="Snake" type={html} version={2} onOpen={() => {}} />);
    expect(screen.getByTestId("artifact-card-result").textContent).toBe("Not tested.");
  });

  it("says what the test found, in the app's words", () => {
    expect(resultLine(html, { status: "passed" })).toBe("Tested: runs without errors.");
    expect(resultLine(html, { status: "failed", first: "ctx.nothere is undefined.  " })).toBe("Not working yet: ctx.nothere is undefined.");
  });

  it("is on every type that runs and on none that has nothing to run", () => {
    for (const kind of ["html", "react", "svg", "mermaid"] as const) expect(resultLine({ kind })).toBe("Not tested.");
    for (const t of [{ kind: "markdown" }, { kind: "doc" }, { kind: "slides" }, { kind: "code", language: "rust" }] as const) {
      expect(resultLine(t)).toBeNull();
    }
    render(<ArtifactCard title="Notes" type={{ kind: "markdown" }} version={1} onOpen={() => {}} />);
    expect(screen.queryByTestId("artifact-card-result")).toBeNull();
  });
});
