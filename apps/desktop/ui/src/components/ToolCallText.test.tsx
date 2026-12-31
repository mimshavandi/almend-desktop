import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ToolFailure } from "../ipc/types";
import { textOf } from "../messages/useT";
import { firstLine, ToolCallCard, type ToolAttempt, type ToolCallStatus, toolDoing, toolHead } from "./ToolCards";

// Every word of the tool call card, its head, its attempts and what a screen reader is told,
// pinned on the code before the words moved into a catalogue (the full text and the full accessible
// name, for every way a call can end).

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
  vi.setSystemTime(0);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const tries: ToolAttempt[] = [
  { args: { n: 1 }, result: "first failure\nmore" },
  { args: { n: 2 }, result: "" },
];
const head = () => document.querySelector(".tool-head") as HTMLElement;
const status = () => document.querySelector(".tool-status")?.textContent;

describe("the head of a call that was tried once", () => {
  it("names the tool, with its server in front, and says what it is doing", () => {
    const { rerender } = render(<ToolCallCard name="mcp__files__write_file" args={{}} status="running" result="" />);
    expect(document.querySelector(".tool-name")?.textContent).toBe("files · write_file");
    expect(status()).toBe(" Running 0 s");
    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(status()).toBe(" Running 3 s");
    rerender(<ToolCallCard name="mcp__files__write_file" args={{}} status="done" result="" />);
    expect(status()).toBe(" Done");
    rerender(<ToolCallCard name="mcp__files__write_file" args={{}} status="error" result="x" />);
    expect(status()).toBe(" Failed");
    expect(head().getAttribute("aria-label")).toBeNull();
  });

  it("says each way a call can end: failed, not approved, didn't run, cut off", () => {
    const words: [ToolFailure | undefined, string][] = [
      [undefined, " Failed"],
      ["failed", " Failed"],
      ["unreachable", " Failed"],
      ["declined", " Not approved"],
      ["refused", " Didn't run"],
      ["cut_off", " Cut off"],
    ];
    for (const [failure, text] of words) {
      const { unmount } = render(<ToolCallCard name="web_search" args={{}} status="error" result="r" failure={failure} />);
      expect(status()).toBe(text);
      unmount();
    }
  });

  it("an own tool is named in plain words, with its name shown inside", () => {
    render(<ToolCallCard name="artifact_create" args={{ a: 1 }} status="done" result="made" />);
    expect(document.querySelector(".tool-name")?.textContent).toBe("Create artifact");
    fireEvent.click(head());
    const labels = [...document.querySelectorAll(".tool-label")].map((l) => l.textContent);
    expect(labels).toEqual(["Tool", "Arguments", "Result"]);
    expect(document.querySelector(".tool-body")?.textContent).toBe(`Toolartifact_createArguments{\n  "a": 1\n}Resultmade`);
  });

  it("says it asked first because the chat read from outside, once it is no longer running", () => {
    const { rerender } = render(<ToolCallCard name="web_search" args={{}} status="running" result="" afterRead />);
    expect(screen.queryByTestId("tool-after-read")).toBeNull();
    rerender(<ToolCallCard name="web_search" args={{}} status="error" result="r" afterRead failure="declined" />);
    expect(screen.getByTestId("tool-after-read").textContent).toBe(" Asked first because this chat had read content from outside.");
  });
});

describe("the head and the name of a call that was tried more than once", () => {
  const cases: [ToolCallStatus, ToolFailure | undefined, string, string][] = [
    ["running", undefined, "web_search, running, try 3", " Running 0 s · try 3"],
    ["done", undefined, "web_search, done after 3 tries", " Doneafter 3 tries"],
    ["error", undefined, "web_search, failed after 3 tries", " Failed after 3 tries"],
    ["error", "unreachable", "web_search, failed after 3 tries", " Failed after 3 tries"],
    ["error", "declined", "web_search, not approved after 3 tries", " Not approved after 3 tries"],
    ["error", "refused", "web_search, didn't run after 3 tries", " Didn't run after 3 tries"],
    ["error", "cut_off", "web_search, cut off after 3 tries", " Cut off after 3 tries"],
  ];
  for (const [st, failure, name, shown] of cases) {
    it(`${st}${failure ? ` (${failure})` : ""}: "${name}"`, () => {
      render(<ToolCallCard name="web_search" args={{}} status={st} result="r" tries={tries} failure={failure} />);
      expect(head().getAttribute("aria-label")).toBe(name);
      expect(status()).toBe(shown);
    });
  }

  it("a tool server's name goes first in the accessible name", () => {
    render(<ToolCallCard name="mcp__files__write_file" args={{}} status="done" result="" tries={tries} />);
    expect(head().getAttribute("aria-label")).toBe("files · write_file, done after 3 tries");
  });
});

describe("what a screen reader is told when a retried call ends", () => {
  const ends: [ToolCallStatus, ToolFailure | undefined, string, "status" | "alert"][] = [
    ["done", undefined, "web_search, done after 3 tries", "status"],
    ["error", undefined, "web_search, failed after 3 tries", "alert"],
    ["error", "declined", "web_search, failed after 3 tries", "alert"],
    ["error", "cut_off", "web_search, failed after 3 tries", "alert"],
  ];
  for (const [st, failure, said, region] of ends) {
    it(`${st}${failure ? ` (${failure})` : ""}: "${said}" in the ${region}`, () => {
      const { rerender } = render(<ToolCallCard name="web_search" args={{}} status="running" result="" tries={tries} />);
      rerender(<ToolCallCard name="web_search" args={{}} status={st} result="r" tries={tries} failure={failure} />);
      expect(screen.getByTestId(region === "status" ? "tool-outcome" : "tool-outcome-failed").textContent).toBe(said);
      expect(screen.getByTestId(region === "status" ? "tool-outcome-failed" : "tool-outcome").textContent).toBe("");
    });
  }

  it("says nothing for a call that was not retried, and says it once", () => {
    const { rerender } = render(<ToolCallCard name="web_search" args={{}} status="running" result="" />);
    rerender(<ToolCallCard name="web_search" args={{}} status="done" result="" />);
    expect(screen.getByTestId("tool-outcome").textContent).toBe("");
    const r = render(<ToolCallCard name="web_search" args={{}} status="running" result="" tries={tries} />);
    r.rerender(<ToolCallCard name="web_search" args={{}} status="done" result="ok" tries={tries} />);
    r.rerender(<ToolCallCard name="web_search" args={{}} status="done" result="ok again" tries={tries} />);
    expect(screen.getAllByTestId("tool-outcome").at(-1)?.textContent).toBe("web_search, done after 3 tries");
  });
});

describe("what the opened card says", () => {
  it("lists every try with its state, a message, its arguments and its error", () => {
    render(<ToolCallCard name="web_search" args={{ n: 3 }} status="error" result="third failure" tries={tries} />);
    // Failed on every try: it opens by itself.
    expect(head().getAttribute("aria-expanded")).toBe("true");
    const rows = [...document.querySelectorAll(".tool-attempt")];
    expect(rows.map((r) => r.querySelector("summary")?.textContent)).toEqual([
      "Try 1first failureFailed",
      "Try 2No message from the tool.Failed",
      "Try 3third failureFailed",
    ]);
    expect(document.querySelector(".tool-attempts")?.getAttribute("aria-labelledby")).toMatch(/-h$/);
    expect([...document.querySelectorAll(".tool-label")].map((l) => l.textContent)).toEqual(["Attempts", "Error", "Error", "Error", "Arguments", "Result"]);
    expect([...document.querySelectorAll(".tool-attempt pre")].map((p) => p.textContent).filter((t) => t?.startsWith("first") || t === "No message from the tool." || t === "third failure")).toEqual([
      "first failure\nmore",
      "No message from the tool.",
      "third failure",
    ]);
  });

  it("a running last try says Running and the done one says Ran", () => {
    const running = render(<ToolCallCard name="web_search" args={{}} status="running" result="" tries={tries} />);
    fireEvent.click(head());
    expect([...document.querySelectorAll(".tool-attempt summary")].at(-1)?.textContent).toBe("Try 3RunningRunning");
    running.unmount();
    render(<ToolCallCard name="web_search" args={{}} status="done" result="ok" tries={tries} />);
    fireEvent.click(head());
    expect([...document.querySelectorAll(".tool-attempt summary")].at(-1)?.textContent).toBe("Try 3RanDone");
  });

  it("a failed call says why in a line of its own, with Retry and, for an unreachable server, Reconnect", () => {
    const calls: string[] = [];
    render(
      <ToolCallCard
        name="mcp__files__write_file"
        args={{}}
        status="error"
        result={"\n  Server not reachable  \nmore"}
        failure="unreachable"
        onRetry={() => calls.push("retry")}
        onReconnect={() => calls.push("reconnect")}
      />,
    );
    fireEvent.click(head());
    const message = document.querySelector(".tool-body [role='alert'], .tool-body .dn-inline-message, .tool-body > div");
    expect(message?.textContent).toContain("Server not reachable");
    const buttons = [...document.querySelectorAll(".tool-body button")].map((b) => b.textContent);
    expect(buttons).toEqual(["Reconnect", "Retry"]);
    fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(calls).toEqual(["reconnect", "retry"]);
  });

  it("offers neither Retry nor Reconnect for a call that didn't run, or a server that isn't one", () => {
    render(<ToolCallCard name="web_search" args={{}} status="error" result="r" failure="unreachable" onRetry={() => {}} onReconnect={() => {}} />);
    fireEvent.click(head());
    expect([...document.querySelectorAll(".tool-body button")].map((b) => b.textContent)).toEqual(["Retry"]);
  });

  it("a call the output limit cut off says so in plain words, not in the model's text", () => {
    render(<ToolCallCard name="artifact_create" args={{}} status="error" result="Not run: your reply hit its limit" failure="cut_off" onRetry={() => {}} />);
    fireEvent.click(head());
    expect(document.querySelector(".tool-body")?.textContent).toContain("Cut off at the model's output limit. It's continuing in smaller steps.");
    expect(document.querySelector(".tool-body")?.textContent).not.toContain("Not run");
    expect([...document.querySelectorAll(".tool-label")].map((l) => l.textContent)).toEqual(["Tool", "Arguments", "Result"]);
  });

  it("a failure with no message says there is none", () => {
    render(<ToolCallCard name="web_search" args={{}} status="error" result="" onRetry={() => {}} />);
    fireEvent.click(head());
    expect(document.querySelector(".tool-body")?.textContent).toContain("No message from the tool.");
  });
});

describe("the plain words for a call", () => {
  const t = textOf("tools", "en");
  it("names the app's own tools and says what it is writing", () => {
    expect(toolHead("artifact_create", t)).toEqual({ label: "Create artifact", raw: "artifact_create", server: null });
    expect(toolHead("artifact_rewrite", t).label).toBe("Rewrite artifact");
    expect(toolHead("artifact_update", t).label).toBe("Edit artifact");
    expect(toolHead("artifact_guide", t).label).toBe("Read the artifact guide");
    expect(toolHead("mcp__files__write_file", t)).toEqual({ label: "write_file", raw: null, server: "files" });
    expect(toolHead("web_search", t)).toEqual({ label: "web_search", raw: null, server: null });
    expect(toolDoing("artifact_create", t)).toBe("Writing the artifact");
    expect(toolDoing("artifact_rewrite", t)).toBe("Rewriting the artifact");
    expect(toolDoing("artifact_update", t)).toBe("Editing the artifact");
    expect(toolDoing("artifact_guide", t)).toBe("Reading the artifact guide");
    expect(toolDoing("mcp__files__write_file", t)).toBe("Writing a call to write_file");
    expect(toolDoing("web_search", t)).toBe("Writing a call to web_search");
  });

  it("takes the first line of a tool's message, or says there is none", () => {
    expect(firstLine("\n \n  hello  \nmore", t)).toBe("hello");
    expect(firstLine("", t)).toBe("No message from the tool.");
    expect(firstLine("  \n ", t)).toBe("No message from the tool.");
  });
});
