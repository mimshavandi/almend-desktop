import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { didSummary, Reasoning, WhatItDid, type DidStep } from "./AnswerSteps";

afterEach(cleanup);

describe("Reasoning (#1544)", () => {
  it("is closed, says whose words they are, and opens to the text", () => {
    render(<Reasoning notes={{ text: "First, check the list.", cut: false }} />);
    const box = screen.getByTestId("reasoning") as HTMLDetailsElement;
    expect(box.open).toBe(false);
    expect(screen.getByText("Reasoning")).toBeTruthy();
    expect(screen.getByText("The model's notes, not checked")).toBeTruthy();
    fireEvent.click(screen.getByText("Reasoning"));
    expect(box.open).toBe(true);
    expect(screen.getByTestId("reasoning-text").textContent).toBe("First, check the list.");
  });

  it("shows the text as text, never as markup", () => {
    render(<Reasoning notes={{ text: '<img src=x onerror="alert(1)"> **bold**', cut: false }} />);
    expect(screen.getByTestId("reasoning-text").querySelector("img")).toBeNull();
    expect(screen.getByTestId("reasoning-text").textContent).toBe('<img src=x onerror="alert(1)"> **bold**');
  });

  it("stays open while more text arrives", () => {
    const { rerender } = render(<Reasoning notes={{ text: "a", cut: false }} />);
    const box = screen.getByTestId("reasoning") as HTMLDetailsElement;
    fireEvent.click(screen.getByText("Reasoning"));
    rerender(<Reasoning notes={{ text: "ab", cut: false }} />);
    expect(screen.getByTestId("reasoning") as HTMLDetailsElement).toBe(box);
    expect(box.open).toBe(true);
    expect(screen.getByTestId("reasoning-text").textContent).toBe("ab");
  });

  it("says when the start of very long notes is left out", () => {
    render(<Reasoning notes={{ text: "the end", cut: true }} />);
    expect(screen.getByText("The start of the notes is left out.")).toBeTruthy();
  });

  it("can be reached with the keyboard when it scrolls", () => {
    render(<Reasoning notes={{ text: "a", cut: false }} />);
    const text = screen.getByTestId("reasoning-text");
    expect(text.tabIndex).toBe(0);
    expect(screen.getByRole("region", { name: "Reasoning" })).toBe(text);
  });

  it("is not a live region: its text is not announced as it grows", () => {
    const { container } = render(<Reasoning notes={{ text: "a", cut: false }} />);
    expect(container.querySelector("[aria-live], [role=status], [role=alert]")).toBeNull();
  });
});

const tool = (over: Partial<Extract<DidStep, { kind: "tool" }>> = {}): DidStep => ({ kind: "tool", name: "search_chats", failed: false, tries: 0, result: "", ...over });

describe("didSummary", () => {
  it("counts tools, names artifacts and gives the time", () => {
    const steps: DidStep[] = [tool(), tool({ name: "x" }), { kind: "artifact", title: "Snake game", version: 5 }];
    expect(didSummary(steps, 42_000)).toBe("Used 2 tools · updated “Snake game” to v5 · 42 seconds");
  });

  it("says made for a first version, one tool in the singular, and how many failed", () => {
    expect(didSummary([{ kind: "artifact", title: "Plan", version: 1 }], undefined)).toBe("Made “Plan”");
    expect(didSummary([tool()], undefined)).toBe("Used 1 tool");
    expect(didSummary([tool({ failed: true }), tool()], undefined)).toBe("Used 2 tools (1 failed)");
  });

  it("has nothing to say when nothing was used, whatever the time", () => {
    expect(didSummary([], 90_000)).toBeNull();
  });

  it("leaves out a time under a second, and an unknown one", () => {
    expect(didSummary([tool()], 400)).toBe("Used 1 tool");
    expect(didSummary([tool()], undefined)).toBe("Used 1 tool");
  });
});

describe("WhatItDid (#1544)", () => {
  it("is closed, says what happened, and opens to the steps", () => {
    const steps: DidStep[] = [tool({ name: "artifact_guide" }), { kind: "artifact", title: "Snake game", version: 2 }];
    render(<WhatItDid steps={steps} tookMs={61_000} />);
    const box = screen.getByTestId("what-it-did") as HTMLDetailsElement;
    expect(box.open).toBe(false);
    expect(screen.getByTestId("what-it-did-summary").textContent).toBe("Used 1 tool · updated “Snake game” to v2 · 1 min 1 s");
    fireEvent.click(screen.getByText("What it did"));
    expect(box.open).toBe(true);
    const rows = Array.from(box.querySelectorAll("li")).map((li) => li.textContent);
    expect(rows).toEqual(["Read the artifact guide · done", "Updated “Snake game” to v2"]);
  });

  it("says why a tool failed and how many tries it took", () => {
    render(<WhatItDid steps={[tool({ failed: true, tries: 2, result: "The file is locked.\nTry later." })]} />);
    const row = screen.getByTestId("what-it-did").querySelector("li");
    expect(row?.textContent).toBe("search_chats · failed after 3 triesThe file is locked.");
  });

  it("renders nothing when there is nothing to say", () => {
    const { container } = render(<WhatItDid steps={[]} tookMs={5000} />);
    expect(container.firstChild).toBeNull();
  });
});
