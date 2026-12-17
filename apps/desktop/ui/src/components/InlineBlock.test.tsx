import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BlockCheck } from "../ipc/types";
import { InlineBlock, configureBlocks, splitBlocks } from "./InlineBlock";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const shown = (r: BlockCheck) => configureBlocks(async () => r);

describe("splitBlocks", () => {
  it("cuts a message into prose and complete a2ui fences", () => {
    const t = 'Here:\n```a2ui\n{"a":1}\n```\nand more\n```ts\nlet x\n```';
    expect(splitBlocks(t)).toEqual([
      { kind: "text", text: "Here:" },
      { kind: "block", raw: '{"a":1}' },
      { kind: "text", text: "\nand more\n```ts\nlet x\n```" },
    ]);
  });
  it("leaves an unfinished fence as text while it streams", () => {
    expect(splitBlocks('x\n```a2ui\n{"a"')).toEqual([
      { kind: "text", text: 'x\n```a2ui\n{"a"' },
    ]);
  });
});

describe("InlineBlock draws only what the engine passed", () => {
  it("shows a clear error block, with the problems and not the raw text, when refused", async () => {
    shown({
      component: null,
      problems: ["/createSurface: unknown component Video"],
    });
    render(<InlineBlock raw='{"evil":"<img src=x onerror=alert(1)>"}' />);
    expect(
      (await screen.findByTestId("inline-block-error")).textContent,
    ).toContain("unknown component Video");
    expect(document.body.textContent).not.toContain("onerror");
  });

  it("draws block text as text, never as HTML", async () => {
    shown({
      component: {
        id: "root",
        component: "Status",
        level: "info",
        title: "<img src=x onerror=alert(1)>",
        text: "<b>x</b>",
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" />);
    await screen.findByTestId("inline-block-status");
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("b")).toBeNull();
    expect(screen.getByText("<b>x</b>")).toBeTruthy();
  });

  it("a button sends its own label (nothing hidden) and a form its answers, as the person's own message", async () => {
    const send = vi.fn();
    shown({
      component: {
        id: "root",
        component: "ActionButton",
        label: "Go",
        action: {
          event: { name: "send_message" },
        },
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" onSend={send} />);
    fireEvent.click(await screen.findByRole("button", { name: "Go" }));
    expect(send).toHaveBeenCalledWith("Go");
    cleanup();
    shown({
      component: {
        id: "root",
        component: "Form",
        fields: [{ name: "name", label: "Name", kind: "text", required: true }],
        submitLabel: "Send",
        action: { event: { name: "submit_form" } },
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" onSend={send} />);
    const btn = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect((btn as HTMLButtonElement).disabled).toBe(true));
    fireEvent.change(screen.getByLabelText(/Name/), {
      target: { value: "Ana" },
    });
    fireEvent.click(btn);
    expect(send).toHaveBeenLastCalledWith("Name: Ana");
  });
});
