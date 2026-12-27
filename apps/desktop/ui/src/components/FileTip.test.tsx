import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FileDetails } from "../modelFiles";
import { FileTip } from "./FileTip";

afterEach(cleanup);

const details: FileDetails = {
  title: "Qwen3 30B A3B · Q4_K_M",
  lines: [
    ["Format", "GGUF · Q4_K_M (4-bit, medium)"],
    ["File size", "18.6 GB"],
  ],
  compare: "A smaller copy of the same model: a little less exact, about 2 GB lighter.",
};

describe("FileTip as a button (Settings, the download list)", () => {
  const tip = () => <FileTip kind="button" id="t1" label="About this file: Qwen3 30B A3B, Best quality" details={details} />;

  it("is a button with the file's name, described by the details as text that is always in the page", () => {
    render(tip());
    const b = screen.getByRole("button", { name: "About this file: Qwen3 30B A3B, Best quality" });
    expect(b.getAttribute("aria-describedby")).toBe("t1");
    expect(document.getElementById("t1")?.textContent).toBe(
      "Format GGUF · Q4_K_M (4-bit, medium). File size 18.6 GB. A smaller copy of the same model: a little less exact, about 2 GB lighter.",
    );
  });

  it("opens its tooltip on a click (Enter or Space) and closes it on Esc, leaving focus on the button", async () => {
    render(tip());
    const b = screen.getByRole("button", { name: /About this file/ });
    // Tab focus opens it already; Enter (a click without a pointer) must keep it open, not close it.
    b.focus();
    await screen.findByRole("tooltip");
    fireEvent.click(b);
    const t = await screen.findByRole("tooltip");
    expect(t.textContent).toContain("GGUF · Q4_K_M (4-bit, medium)");
    expect(t.querySelector("a, button")).toBeNull();
    fireEvent.keyDown(b, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
    expect(document.activeElement).toBe(b);
  });
});

describe("FileTip in a menu row", () => {
  it("is not a control: not in the Tab order, hidden from the tree, and a click opens the tooltip without picking the row", async () => {
    const onPick = vi.fn();
    render(
      <div role="menu">
        <div role="menuitemradio" aria-checked="false" tabIndex={0} aria-describedby="t2" onClick={onPick}>
          Qwen3 30B A3B
          <FileTip kind="menu" id="t2" label="" details={details} />
        </div>
      </div>,
    );
    expect(screen.queryByRole("button")).toBeNull();
    const icon = screen.getByTestId("file-info");
    expect(icon.getAttribute("aria-hidden")).toBe("true");
    expect(icon.getAttribute("tabindex")).toBeNull();
    fireEvent.click(icon);
    expect(onPick).not.toHaveBeenCalled();
    expect((await screen.findByRole("tooltip")).textContent).toContain("File size");
  });

  it("does not open a row's tooltip because the pointer moved over it, and Esc closes the tooltip before the menu", async () => {
    const onMenuKey = vi.fn();
    render(
      <div role="menu" onKeyDown={onMenuKey}>
        <div role="menuitemradio" aria-checked="false" tabIndex={0} aria-describedby="t4" data-testid="row">
          Qwen3 30B A3B
          <FileTip kind="menu" id="t4" label="" details={details} />
        </div>
      </div>,
    );
    const row = screen.getByTestId("row");
    fireEvent.pointerMove(row);
    row.focus();
    await new Promise((r) => setTimeout(r, 600));
    expect(screen.queryByRole("tooltip")).toBeNull();
    row.blur();
    // The arrow keys then open it, and Esc closes only the tooltip.
    fireEvent.keyDown(row, { key: "ArrowDown" });
    row.focus();
    await screen.findByRole("tooltip", {}, { timeout: 2000 });
    fireEvent.keyDown(document.activeElement ?? row, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  });

  it("opens the row's tooltip after the keyboard rests on the row for a moment", async () => {
    render(
      <div role="menu">
        <div role="menuitemradio" aria-checked="false" tabIndex={0} aria-describedby="t3" data-testid="row">
          Qwen3 30B A3B
          <FileTip kind="menu" id="t3" label="" details={details} />
        </div>
      </div>,
    );
    screen.getByTestId("row").focus();
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect((await screen.findByRole("tooltip", {}, { timeout: 2000 })).textContent).toContain("Qwen3 30B A3B");
    screen.getByTestId("row").blur();
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  });
});
