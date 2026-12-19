import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatWait, RunProgress } from "./RunProgress";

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
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0 }} />);
    tick(5000);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.getByText("5 seconds so far")).toBeTruthy();
    expect(screen.queryByText(/No response/)).toBeNull();
  });

  it("shows how much the model has reasoned", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 1840 }} />);
    expect(screen.getByText("Reasoned 1,840 characters so far")).toBeTruthy();
  });

  it("says how long nothing has arrived once it has been quiet for a while, and the time keeps counting", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 3000, reasoning: 0 }} />);
    tick(14_000);
    expect(screen.queryByText(/No response/)).toBeNull();
    tick(5000);
    expect(screen.getByText("No response for 16 seconds")).toBeTruthy();
    expect(screen.getByText("19 seconds so far")).toBeTruthy();
    tick(120_000);
    expect(screen.getByText("No response for 2 min 16 s")).toBeTruthy();
  });

  it("announces the silence to a screen reader every 30 seconds, not every second", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0 }} />);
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
    const { rerender } = render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0 }} />);
    tick(40_000);
    expect(screen.getByText("No response for 40 seconds")).toBeTruthy();
    rerender(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 40_000, reasoning: 12 }} />);
    expect(screen.queryByText(/No response/)).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("keeps the summarising title", () => {
    render(<RunProgress summarising activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0 }} />);
    expect(screen.getByText("Summarising earlier messages…")).toBeTruthy();
  });
});
