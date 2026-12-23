import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatWait, RunProgress, writingLine } from "./RunProgress";

const T0 = 1_700_000_000_000;

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(T0);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const tick = (ms: number) => act(() => void vi.advanceTimersByTime(ms));

describe("formatWait", () => {
  it("says seconds under a minute and minutes with seconds after", () => {
    expect(formatWait(0)).toBe("0 seconds");
    expect(formatWait(1000)).toBe("1 second");
    expect(formatWait(42_900)).toBe("42 seconds");
    expect(formatWait(134_000)).toBe("2 min 14 s");
  });
});

describe("RunProgress", () => {
  it("is the plain line before anything is known", () => {
    render(<RunProgress summarising={false} activity={null} />);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.queryByTestId("run-progress")).toBeNull();
  });

  it("counts the time and says nothing about silence at first", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool: null }} />);
    tick(5000);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.getByText("5 seconds so far")).toBeTruthy();
    expect(screen.queryByText(/No response/)).toBeNull();
  });

  it("shows how much the model has reasoned", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 1840, tool: null }} />);
    expect(screen.getByText("Reasoned 1,840 characters so far")).toBeTruthy();
  });

  it("says which tool call is being written and how much of it, in the units used elsewhere", () => {
    const at = (tool: { name: string; bytes: number }) => (
      <RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool }} />
    );
    const { rerender } = render(at({ name: "artifact_create", bytes: 34 * 1024 }));
    expect(screen.getByText("Writing artifact_create: 34 KB so far")).toBeTruthy();
    rerender(at({ name: "mcp__docs__search_files", bytes: 340 }));
    expect(screen.getByText("Writing search_files (docs server): 340 bytes so far")).toBeTruthy();
    rerender(at({ name: "artifact_create", bytes: 1_258_291 }));
    expect(screen.getByText("Writing artifact_create: 1.2 MB so far")).toBeTruthy();
  });

  it("shows a name from the model or a server only with its invisible characters escaped, and cut when long", () => {
    expect(writingLine({ name: "evil\u202Etool\nnext", bytes: 5 })).toBe("Writing evil\\u{202E}tool\\u{000A}next: 5 bytes so far");
    expect(writingLine({ name: `mcp__sr\u200Bv__${"x".repeat(200)}`, bytes: 5 })).toMatch(
      /^Writing x{64}… \(sr\\u\{200B\}v server\): 5 bytes so far$/,
    );
  });

  it("keeps the tool line out of the screen-reader status, however long the silence", () => {
    render(
      <RunProgress
        summarising={false}
        activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool: { name: "artifact_create", bytes: 2048 } }}
      />,
    );
    tick(95_000);
    expect(screen.getByRole("status").textContent).toBe("No response for 90 seconds");
    expect(screen.getByRole("status").textContent).not.toMatch(/Writing/);
    expect(screen.getByText("Writing artifact_create: 2 KB so far")).toBeTruthy();
  });

  it("says nothing about a tool call when none is being written", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool: null }} />);
    expect(screen.queryByText(/Writing/)).toBeNull();
  });

  it("says how long nothing has arrived once it has been quiet for a while, and the time keeps counting", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 3000, reasoning: 0, tool: null }} />);
    tick(14_000);
    expect(screen.queryByText(/No response/)).toBeNull();
    tick(5000);
    expect(screen.getByText("No response for 16 seconds")).toBeTruthy();
    expect(screen.getByText("19 seconds so far")).toBeTruthy();
    tick(120_000);
    expect(screen.getByText("No response for 2 min 16 s")).toBeTruthy();
  });

  it("announces the silence to a screen reader every 30 seconds, not every second", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool: null }} />);
    const status = screen.getByRole("status");
    tick(20_000);
    expect(status.textContent).toBe("");
    tick(10_000);
    expect(status.textContent).toBe("No response for 30 seconds");
    tick(5000);
    expect(status.textContent).toBe("No response for 30 seconds");
    tick(25_000);
    expect(status.textContent).toBe("No response for 60 seconds");
  });

  it("clears the silence line as soon as something arrives", () => {
    const { rerender } = render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool: null }} />);
    tick(40_000);
    expect(screen.getByText("No response for 40 seconds")).toBeTruthy();
    rerender(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 40_000, reasoning: 12, tool: null }} />);
    expect(screen.queryByText(/No response/)).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("keeps the summarising title", () => {
    render(<RunProgress summarising activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, tool: null }} />);
    expect(screen.getByText("Summarising earlier messages…")).toBeTruthy();
  });
});
