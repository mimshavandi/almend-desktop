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
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true }} />);
    tick(5000);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.getByText("5 seconds so far")).toBeTruthy();
    expect(screen.queryByText(/No response/)).toBeNull();
  });

  it("shows how much the model has reasoned", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 1840, loading: null, writing: null, thinking: false, startKnown: true }} />);
    expect(screen.getByText("Reasoned 1,840 characters so far")).toBeTruthy();
  });

  it("says how long nothing has arrived once it has been quiet for a while, and the time keeps counting", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 3000, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true }} />);
    tick(14_000);
    expect(screen.queryByText(/No response/)).toBeNull();
    tick(5000);
    expect(screen.getByText("No response for 16 seconds")).toBeTruthy();
    expect(screen.getByText("19 seconds so far")).toBeTruthy();
    tick(120_000);
    expect(screen.getByText("No response for 2 min 16 s")).toBeTruthy();
  });

  it("announces the silence to a screen reader every 30 seconds, not every second", () => {
    render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true }} />);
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
    const { rerender } = render(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true }} />);
    tick(40_000);
    expect(screen.getByText("No response for 40 seconds")).toBeTruthy();
    rerender(<RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0 + 40_000, reasoning: 12, loading: null, writing: null, thinking: false, startKnown: true }} />);
    expect(screen.queryByText(/No response/)).toBeNull();
    expect(screen.getByTestId("run-silence").textContent).toBe("");
  });

  it("keeps the summarising title", () => {
    render(<RunProgress summarising activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true }} />);
    expect(screen.getByText("Summarising earlier messages…")).toBeTruthy();
  });
});

describe("RunProgress while a model loads", () => {
  it("says Loading with the model's name, then Thinking once it is loaded", () => {
    const a = { id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: "local:big", writing: null, thinking: false, startKnown: true };
    const { rerender } = render(<RunProgress summarising={false} activity={a} modelName="Llama 3.3 70B" />);
    expect(screen.getByText("Loading Llama 3.3 70B…")).toBeTruthy();
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("loading");
    rerender(<RunProgress summarising={false} activity={{ ...a, loading: null, writing: null, thinking: false, startKnown: true }} />);
    expect(screen.getByText("Thinking…")).toBeTruthy();
    expect(screen.getByTestId("run-progress").getAttribute("data-stage")).toBe("waiting");
  });

  it("offers Stop beside the time", () => {
    const onStop = vi.fn();
    render(
      <RunProgress summarising={false} activity={{ id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true }} onStop={onStop} />,
    );
    // Not "Stop answer": that is the message box's own button, and the two must tell apart.
    act(() => screen.getByRole("button", { name: "Stop this answer" }).click());
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("announces its stage in a live region, not the per-second counter", () => {
    const a = { id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: "local:big", writing: null, thinking: false, startKnown: true };
    const { rerender } = render(<RunProgress summarising={false} activity={a} modelName="Big" />);
    expect(screen.getByText("Loading Big…").getAttribute("role")).toBe("status");
    rerender(<RunProgress summarising={false} activity={{ ...a, loading: null, writing: null, thinking: false, startKnown: true }} />);
    expect(screen.getByText("Thinking…").getAttribute("role")).toBe("status");
    expect(screen.getByText(/so far/).getAttribute("role")).toBeNull();
  });
});

describe("StreamNote (#1541)", () => {
  const a = { id: "a1", since: T0, lastAt: T0, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true };
  const note = () => screen.getByTestId("stream-note").textContent;
  const live = () => screen.getByRole("status").textContent;

  it("says nothing while words keep arriving, then that nothing new has for a few seconds", () => {
    render(<StreamNote activity={a} />);
    tick(2000);
    expect(screen.queryByTestId("stream-note")).toBeNull();
    expect(live()).toBe("");
    tick(1000);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("quiet");
    expect(note()).toContain("Waiting for the model…");
    expect(note()).toContain("Nothing new for 3 seconds");
    tick(70_000);
    expect(note()).toContain("Nothing new for 1 min 13 s");
  });

  it("keeps one live region that only changes its text, and keeps its height", () => {
    const { container, rerender } = render(<StreamNote activity={a} />);
    const region = screen.getByRole("status");
    const slot = container.querySelector(".run-note");
    tick(5000);
    expect(screen.getByRole("status")).toBe(region);
    expect(live()).toBe("Waiting for the model…");
    // Something arrives: the line goes, the region and the slot stay, the text empties.
    rerender(<StreamNote activity={{ ...a, lastAt: T0 + 5000 }} />);
    expect(screen.queryByTestId("stream-note")).toBeNull();
    expect(screen.getByRole("status")).toBe(region);
    expect(container.querySelector(".run-note")).toBe(slot);
    expect(live()).toBe("");
  });

  it("names a tool call that is being written, with its size, at once", () => {
    render(<StreamNote activity={{ ...a, writing: { name: "artifact_update", bytes: 4300 }, thinking: false, startKnown: true }} />);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("writing");
    expect(note()).toContain("Editing the artifact…");
    expect(note()).not.toContain("artifact_update");
    expect(note()).toContain("4.2 KB so far");
    expect(live()).toBe("Editing the artifact…");
  });

  it("says a call waits for the person's approval, at once, and keeps Stop", () => {
    render(<StreamNote activity={a} approval onStop={() => {}} />);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("approval");
    expect(note()).toContain("Waiting for your approval…");
    expect(note()).toContain("Allow or deny it below.");
    expect(live()).toBe("Waiting for your approval…");
    expect(screen.getByRole("button", { name: "Stop this answer" })).toBeTruthy();
  });

  it("says a tool the app doesn't know by its own name", () => {
    render(<StreamNote activity={{ ...a, writing: { name: "mcp__files__write_file", bytes: 100 }, thinking: false, startKnown: true }} />);
    expect(note()).toContain("Writing a call to write_file…");
  });

  it("says Thinking with the characters so far while reasoning arrives, at once", () => {
    const { rerender } = render(<StreamNote activity={{ ...a, reasoning: 1840, thinking: true, startKnown: true }} />);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("thinking");
    expect(note()).toContain("Thinking…");
    expect(note()).toContain("1,840 characters so far");
    expect(live()).toBe("Thinking…");
    // The live region says the step, not the running count.
    rerender(<StreamNote activity={{ ...a, reasoning: 2500, thinking: true, startKnown: true }} />);
    expect(live()).toBe("Thinking…");
  });

  it("a call being written that then goes silent says so, with the size", () => {
    render(<StreamNote activity={{ ...a, writing: { name: "artifact_update", bytes: 5120 }, thinking: false, startKnown: true }} />);
    expect(note()).toContain("5.0 KB so far");
    expect(note()).not.toContain("nothing new");
    tick(20_000);
    expect(note()).toContain("5.0 KB so far · nothing new for 20 seconds");
  });

  it("says Summarising while the earlier messages are summarised between steps", () => {
    render(<StreamNote activity={a} summarising />);
    expect(screen.getByTestId("stream-note").getAttribute("data-stage")).toBe("summarising");
    expect(note()).toContain("Summarising earlier messages…");
    expect(note()).not.toContain("Waiting for the model");
  });

  it("offers Stop once: it then says Stopping… and can't be pressed again", () => {
    const stop = vi.fn();
    render(<StreamNote activity={a} onStop={stop} />);
    tick(4000);
    const button = screen.getByRole("button", { name: "Stop this answer" }) as HTMLButtonElement;
    act(() => button.click());
    act(() => button.click());
    expect(stop).toHaveBeenCalledTimes(1);
    const after = screen.getByRole("button", { name: "Stopping this answer" }) as HTMLButtonElement;
    expect(after.disabled).toBe(true);
    expect(after.textContent).toBe("Stopping…");
    // The running seconds are not in the live region.
    expect(live()).toBe("Waiting for the model…");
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
