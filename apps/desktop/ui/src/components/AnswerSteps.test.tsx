import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { textOf } from "../messages/useT";
import { didSummary, Reasoning, WhatItDid, type DidStep } from "./AnswerSteps";

afterEach(cleanup);

const t = textOf("chat", "en");

describe("Reasoning (#1544)", () => {
  it("is closed, says whose words they are, and opens to the text", async () => {
    render(<Reasoning notes={{ text: "First, check the list.", cut: false }} />);
    const box = screen.getByTestId("reasoning") as HTMLDetailsElement;
    expect(box.open).toBe(false);
    expect(screen.getByText("Reasoning")).toBeTruthy();
    expect(screen.getByText("The model's notes, not checked")).toBeTruthy();
    fireEvent.click(screen.getByText("Reasoning"));
    expect(box.open).toBe(true);
    expect((await screen.findByTestId("reasoning-text")).textContent).toBe("First, check the list.");
  });

  it("draws no text while it is closed, however much arrives", async () => {
    const { rerender } = render(<Reasoning notes={{ text: "a".repeat(50_000), cut: false }} />);
    expect(screen.queryByTestId("reasoning-text")).toBeNull();
    rerender(<Reasoning notes={{ text: "a".repeat(60_000), cut: true }} />);
    expect(screen.queryByTestId("reasoning-text")).toBeNull();
    expect(screen.queryByText("The start of the notes is left out.")).toBeNull();
    fireEvent.click(screen.getByText("Reasoning"));
    expect((await screen.findByTestId("reasoning-text")).textContent).toHaveLength(60_000);
    expect(screen.getByText("The start of the notes is left out.")).toBeTruthy();
    fireEvent.click(screen.getByText("Reasoning"));
    await waitFor(() => expect(screen.queryByTestId("reasoning-text")).toBeNull());
  });

  it("shows the text as text, never as markup", async () => {
    render(<Reasoning notes={{ text: '<img src=x onerror="alert(1)"> **bold**', cut: false }} />);
    fireEvent.click(screen.getByText("Reasoning"));
    const text = await screen.findByTestId("reasoning-text");
    expect(text.querySelector("img")).toBeNull();
    expect(text.textContent).toBe('<img src=x onerror="alert(1)"> **bold**');
  });

  it("stays open while more text arrives", async () => {
    const { rerender } = render(<Reasoning notes={{ text: "a", cut: false }} />);
    const box = screen.getByTestId("reasoning") as HTMLDetailsElement;
    fireEvent.click(screen.getByText("Reasoning"));
    await screen.findByTestId("reasoning-text");
    rerender(<Reasoning notes={{ text: "ab", cut: false }} />);
    expect(screen.getByTestId("reasoning") as HTMLDetailsElement).toBe(box);
    expect(box.open).toBe(true);
    expect(screen.getByTestId("reasoning-text").textContent).toBe("ab");
  });

  it("says when the start of very long notes is left out", async () => {
    render(<Reasoning notes={{ text: "the end", cut: true }} />);
    fireEvent.click(screen.getByText("Reasoning"));
    expect(await screen.findByText("The start of the notes is left out.")).toBeTruthy();
  });

  it("can be reached with the keyboard when it scrolls", async () => {
    render(<Reasoning notes={{ text: "a", cut: false }} />);
    fireEvent.click(screen.getByText("Reasoning"));
    const text = await screen.findByTestId("reasoning-text");
    expect(text.tabIndex).toBe(0);
    expect(screen.getByRole("group", { name: "Reasoning" })).toBe(text);
  });

  it("is not a live region: its text is not announced as it grows", async () => {
    const { container } = render(<Reasoning notes={{ text: "a", cut: false }} />);
    fireEvent.click(screen.getByText("Reasoning"));
    await screen.findByTestId("reasoning-text");
    expect(container.querySelector("[aria-live], [role=status], [role=alert]")).toBeNull();
  });
});

const tool = (over: Partial<Extract<DidStep, { kind: "tool" }>> = {}): DidStep => ({
  kind: "tool",
  name: "search_chats",
  failure: undefined,
  failed: false,
  tries: 0,
  result: "",
  ...over,
});
const iso = (t: string) => `\u2068${t}\u2069`;

describe("didSummary", () => {
  it("counts tools, names artifacts and gives the time", () => {
    const steps: DidStep[] = [tool(), tool({ name: "x" }), { kind: "artifact", title: "Snake game", version: 5 }];
    expect(didSummary(steps, 42_000, t)).toBe(`Used 2 tools · updated “${iso("Snake game")}” to v5 · 42 seconds`);
  });

  it("says made for a first version, one tool in the singular, and how many failed", () => {
    expect(didSummary([{ kind: "artifact", title: "Plan", version: 1 }], undefined, t)).toBe(`Made “${iso("Plan")}”`);
    expect(didSummary([tool()], undefined, t)).toBe("Used 1 tool");
    expect(didSummary([tool({ failed: true }), tool()], undefined, t)).toBe("Used 2 tools (1 failed)");
  });

  it("has nothing to say when nothing was used, whatever the time", () => {
    expect(didSummary([], 90_000, t)).toBeNull();
  });

  it("leaves out a time under a second, and an unknown one", () => {
    expect(didSummary([tool()], 400, t)).toBe("Used 1 tool");
    expect(didSummary([tool()], undefined, t)).toBe("Used 1 tool");
  });
});

describe("WhatItDid (#1544)", () => {
  it("is closed, says what happened, and opens to the steps", () => {
    const steps: DidStep[] = [tool({ name: "artifact_guide" }), { kind: "artifact", title: "Snake game", version: 2 }];
    render(<WhatItDid steps={steps} tookMs={61_000} />);
    const box = screen.getByTestId("what-it-did") as HTMLDetailsElement;
    expect(box.open).toBe(false);
    expect(screen.getByTestId("what-it-did-summary").textContent).toBe(`Used 1 tool · updated “${iso("Snake game")}” to v2 · 1 min 1 s`);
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

  it("says a call that wasn't allowed or didn't run in the card's words, and doesn't count it as used", () => {
    const steps: DidStep[] = [
      tool({ name: "search_chats" }),
      tool({ name: "mcp__files__write", failed: true, failure: "declined", result: "You didn't allow it." }),
      tool({ name: "mcp__files__delete", failed: true, failure: "refused" }),
      tool({ name: "artifact_create", failed: true, failure: "cut_off" }),
      tool({ name: "read", failed: true, failure: "unreachable", result: "No answer." }),
    ];
    expect(didSummary(steps, undefined, t)).toBe("Used 2 tools (1 failed) · 3 didn't run");
    render(<WhatItDid steps={steps} />);
    const rows = Array.from(screen.getByTestId("what-it-did").querySelectorAll("li")).map((li) => li.textContent ?? "");
    expect(rows[1]).toContain(" · Not approved");
    expect(rows[2]).toContain(" · Didn't run");
    expect(rows[3]).toContain(" · Cut off");
    expect(rows[4]).toContain(" · failed");
    expect(rows[1]).not.toContain("failed");
  });

  it("says nothing was used when every call was declined, and still names them", () => {
    const steps: DidStep[] = [tool({ failed: true, failure: "declined" })];
    expect(didSummary(steps, undefined, t)).toBe("1 didn't run");
  });

  it("sets a title of the other direction apart, in the steps and the summary", () => {
    const steps: DidStep[] = [{ kind: "artifact", title: "لعبة الثعبان", version: 3 }];
    render(<WhatItDid steps={steps} />);
    expect(screen.getByTestId("what-it-did").querySelector("li bdi")?.textContent).toBe("لعبة الثعبان");
    expect(screen.getByTestId("what-it-did-summary").textContent).toContain("\u2068لعبة الثعبان\u2069");
  });

  it("renders nothing when there is nothing to say", () => {
    const { container } = render(<WhatItDid steps={[]} tookMs={5000} />);
    expect(container.firstChild).toBeNull();
  });
});
