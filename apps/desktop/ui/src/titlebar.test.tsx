import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useTitlebarDoubleClick } from "./titlebar";

function Bar({ enabled, onDouble }: { enabled: boolean; onDouble: () => void }) {
  const handlers = useTitlebarDoubleClick(enabled, onDouble);
  return (
    <header data-tauri-drag-region {...handlers}>
      <button type="button">Hide sidebar</button>
      <div data-tauri-drag-region>Title</div>
    </header>
  );
}

/** What Tauri's drag script listens for on macOS: the mouse-up on the document. */
function scriptSees() {
  const seen = vi.fn();
  document.addEventListener("mouseup", seen);
  return { seen, stop: () => document.removeEventListener("mouseup", seen) };
}

/** A double-click as the browser sends it: the second press and release have detail 2. */
function doubleClick(el: Element, { moveBy = 0 } = {}) {
  fireEvent.mouseDown(el, { button: 0, detail: 2, clientX: 40, clientY: 10 });
  fireEvent.mouseUp(el, { button: 0, detail: 2, clientX: 40 + moveBy, clientY: 10 });
}

afterEach(cleanup);

describe("double-click on the title bar", () => {
  it("runs the action on the bar and on its title", () => {
    const onDouble = vi.fn();
    render(<Bar enabled onDouble={onDouble} />);
    doubleClick(screen.getByRole("banner"));
    doubleClick(screen.getByText("Title"));
    expect(onDouble).toHaveBeenCalledTimes(2);
  });

  it("does nothing on its buttons", () => {
    const onDouble = vi.fn();
    render(<Bar enabled onDouble={onDouble} />);
    doubleClick(screen.getByRole("button", { name: "Hide sidebar" }));
    expect(onDouble).not.toHaveBeenCalled();
  });

  it("does nothing for a single click, or when the mouse moved between the presses", () => {
    const onDouble = vi.fn();
    render(<Bar enabled onDouble={onDouble} />);
    const bar = screen.getByRole("banner");
    fireEvent.mouseDown(bar, { button: 0, detail: 1, clientX: 40, clientY: 10 });
    fireEvent.mouseUp(bar, { button: 0, detail: 1, clientX: 40, clientY: 10 });
    doubleClick(bar, { moveBy: 5 });
    expect(onDouble).not.toHaveBeenCalled();
  });

  it("keeps the double-click from Tauri's own handler, which can only zoom", () => {
    const { seen, stop } = scriptSees();
    render(<Bar enabled onDouble={() => {}} />);
    doubleClick(screen.getByRole("banner"));
    expect(seen).not.toHaveBeenCalled();
    // A single click still reaches it (dragging is its job).
    fireEvent.mouseUp(screen.getByRole("banner"), { button: 0, detail: 1 });
    expect(seen).toHaveBeenCalledTimes(1);
    stop();
  });

  it("is off where the title bar is the system's (not macOS)", () => {
    const onDouble = vi.fn();
    const { seen, stop } = scriptSees();
    render(<Bar enabled={false} onDouble={onDouble} />);
    doubleClick(screen.getByRole("banner"));
    expect(onDouble).not.toHaveBeenCalled();
    expect(seen).toHaveBeenCalledTimes(1);
    stop();
  });
});
