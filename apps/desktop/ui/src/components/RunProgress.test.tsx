import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatSize, formatWait, RunProgress, StreamNote } from "./RunProgress";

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
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null }} />);
    tick(5000);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.getByText("5 seconds so far")).toBeTruthy();
    expect(screen.queryByText(/No response/)).toBeNull();
  });

  it("shows how much the model has reasoned", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 1840, loading: null, writing: null }} />);
    expect(screen.getByText("Reasoned 1,840 characters so far")).toBeTruthy();
  });

  it("says how long nothing has arrived once it has been quiet for a while, and the time keeps counting", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 3000, reasoning: 0, loading: null, writing: null }} />);
    tick(14_000);
    expect(screen.queryByText(/No response/)).toBeNull();
    tick(5000);
    expect(screen.getByText("No response for 16 seconds")).toBeTruthy();
    expect(screen.getByText("19 seconds so far")).toBeTruthy();
    tick(120_000);
    expect(screen.getByText("No response for 2 min 16 s")).toBeTruthy();
  });

  it("announces the silence to a screen reader every 30 seconds, not every second", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null }} />);
    const status = screen.getByTestId("run-silence");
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
    const { rerender } = render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null }} />);
    tick(40_000);
    expect(screen.getByText("No response for 40 seconds")).toBeTruthy();
    rerender(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 40_000, reasoning: 12, loading: null, writing: null }} />);
    expect(screen.queryByText(/No response/)).toBeNull();
    expect(screen.getByTestId("run-silence").textContent).toBe("");
  });

  it("keeps the summarising title", () => {
    render(<RunProgress summarising activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null }} />);
    expect(screen.getByText("Summarising earlier messages…")).toBeTruthy();
  });
});

describe("RunProgress while a model loads", () => {
  it("says Loading with the model's name, then Thinking once it is loaded", () => {
    const a = { id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: "local:big", writing: null };
    const { rerender } = render(<RunProgress summarising={false} activity={a} modelName="Llama 3.3 70B" />);
    expect(screen.getByText("Loading Llama 3.3 70B…")).toBeTruthy();
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("loading");
    rerender(<RunProgress summarising={false} activity={{ ...a, loading: null, writing: null }} />);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("waiting");
  });

  it("offers Stop beside the time", () => {
    const onStop = vi.fn();
    render(
      <RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null }} onStop={onStop} />,
    );
    // Not "Stop answer": that is the message box's own button, and the two must tell apart.
    act(() => screen.getByRole("button", { name: "Stop this answer" }).click());
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("announces its stage in a live region, not the per-second counter", () => {
    const a = { id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: "local:big", writing: null };
    const { rerender } = render(<RunProgress summarising={false} activity={a} modelName="Big" />);
    expect(screen.getByText("Loading Big…").getAttribute("role")).toBe("status");
    rerender(<RunProgress summarising={false} activity={{ ...a, loading: null, writing: null }} />);
    expect(screen.getByText("Thinking…").getAttribute("role")).toBe("status");
    expect(screen.getByText(/so far/).getAttribute("role")).toBeNull();
  });
});

describe("StreamNote (#1541)", () => {
  const a = { id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null };

  it("says nothing while words keep arriving, then that nothing new has for a few seconds", () => {
    render(<StreamNote activity={a} />);
    tick(2000);
    expect(screen.queryByTestId("stream-note")).toBeNull();
    tick(1000);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("quiet");
    expect(screen.getByText("Waiting for the model…")).toBeTruthy();
    expect(screen.getByText("Nothing new for 3 seconds")).toBeTruthy();
    tick(70_000);
    expect(screen.getByText("Nothing new for 1 min 13 s")).toBeTruthy();
  });

  it("goes away when something arrives", () => {
    const { rerender } = render(<StreamNote activity={a} />);
    tick(5000);
    expect(screen.getByTestId("stream-note")).toBeTruthy();
    rerender(<StreamNote activity={{ ...a, lastAt: T0 + 5000 }} />);
    expect(screen.queryByTestId("stream-note")).toBeNull();
  });

  it("names a tool call that is being written, with its size, at once", () => {
    render(<StreamNote activity={{ ...a, writing: { name: "artifact_update", bytes: 4300 } }} />);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("writing");
    expect(screen.getByText("Writing a call to artifact_update…")).toBeTruthy();
    expect(screen.getByText("4.2 KB so far")).toBeTruthy();
  });

  it("a call being written that then goes silent says so, with the size", () => {
    render(<StreamNote activity={{ ...a, writing: { name: "artifact_update", bytes: 5120 } }} />);
    expect(screen.getByText("5.0 KB so far")).toBeTruthy();
    tick(20_000);
    expect(screen.getByText("5.0 KB so far · nothing new for 20 seconds")).toBeTruthy();
  });

  it("says Summarising while the earlier messages are summarised between steps", () => {
    render(<StreamNote activity={a} summarising />);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("summarising");
    expect(screen.getByText("Summarising earlier messages…")).toBeTruthy();
    expect(screen.queryByText(/Waiting for the model/)).toBeNull();
  });

  it("offers Stop, and announces only the title, not the running count", () => {
    const stop = vi.fn();
    render(<StreamNote activity={a} onStop={stop} />);
    tick(4000);
    screen.getByRole("button", { name: "Stop this answer" }).click();
    expect(stop).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status").textContent).toBe("Waiting for the model…");
  });

  it("is nothing without an activity", () => {
    const { container } = render(<StreamNote activity={null} />);
    expect(container.textContent).toBe("");
  });
});

describe("formatSize", () => {
  it("says bytes under 1 KB and KB with one decimal after", () => {
    expect(formatSize(900)).toBe("900 bytes");
    expect(formatSize(1024)).toBe("1.0 KB");
    expect(formatSize(4300)).toBe("4.2 KB");
  });
});
