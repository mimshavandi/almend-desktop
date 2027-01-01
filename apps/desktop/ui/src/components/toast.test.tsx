import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ToastProvider, useToast, type ToastSpec } from "./toast";

// The toast stack the attach notices use (#2053): they close after 30 s, held while hovered or focused.

let push: (t: ToastSpec) => void = () => {};
function Pusher() {
  push = useToast();
  return null;
}

const notice = (title: string): ToastSpec => ({ tone: "warning", title, duration: 30_000 });
const shown = () => Array.from(document.querySelectorAll(".dn-toast-title")).map((t) => t.textContent);
// Radix follows the pointer on the region around the list (pointerleave doesn't bubble).
const region = () => (document.querySelector(".dn-toast-viewport") as HTMLElement).parentElement as HTMLElement;

beforeEach(() => {
  vi.useFakeTimers();
  render(
    <ToastProvider>
      <Pusher />
    </ToastProvider>,
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));

describe("toast stack", () => {
  it("a notice closes after 30 seconds", () => {
    act(() => push(notice("notes.pages wasn't attached")));
    wait(29_000);
    expect(shown()).toEqual(["notes.pages wasn't attached"]);
    wait(2_000);
    expect(shown()).toEqual([]);
  });

  it("is held while the pointer is over the stack, and runs out its time after it leaves", () => {
    act(() => push(notice("held")));
    wait(10_000);
    fireEvent.pointerMove(region());
    wait(120_000);
    expect(shown()).toEqual(["held"]);
    fireEvent.pointerLeave(region());
    // 20 of its 30 seconds were left.
    wait(19_000);
    expect(shown()).toEqual(["held"]);
    wait(2_000);
    expect(shown()).toEqual([]);
  });

  it("is held while something in the stack has keyboard focus", () => {
    act(() => push(notice("focused")));
    act(() => screen.getByRole("button", { name: "Dismiss" }).focus());
    wait(120_000);
    expect(shown()).toEqual(["focused"]);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    wait(1_000);
    expect(shown()).toEqual([]);
  });

  it("holds at most three, the newest at the bottom, and lists each line even when two read the same", () => {
    act(() => {
      push(notice("1"));
      push(notice("2"));
      push(notice("3"));
      push({ ...notice("4"), lines: ["a.csv: it's larger than 50 MB.", "a.csv: it's larger than 50 MB."] });
    });
    expect(shown()).toEqual(["2", "3", "4"]);
    expect(document.querySelectorAll(".dn-toast-lines li")).toHaveLength(2);
  });
});
