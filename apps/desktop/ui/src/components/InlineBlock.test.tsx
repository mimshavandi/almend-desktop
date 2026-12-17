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
      { kind: "text", text: "and more\n```ts\nlet x\n```" },
    ]);
  });
  it("leaves an unfinished fence as text while it streams", () => {
    expect(splitBlocks('x\n```a2ui\n{"a"')).toEqual([
      { kind: "text", text: 'x\n```a2ui\n{"a"' },
    ]);
  });
});

describe("splitBlocks edge cases", () => {
  it("reads CRLF line ends", () => {
    expect(splitBlocks('a\r\n```a2ui\r\n{"x":1}\r\n```\r\nb')).toEqual([
      { kind: "text", text: "a" },
      { kind: "block", raw: '{"x":1}' },
      { kind: "text", text: "b" },
    ]);
  });
  it("keeps an a2ui fence inside another code fence as text", () => {
    const t = '````markdown\n```a2ui\n{"x":1}\n```\n````';
    expect(splitBlocks(t)).toEqual([{ kind: "text", text: t }]);
    const u = "```text\n```a2ui\n```";
    expect(splitBlocks(u).every((s) => s.kind === "text")).toBe(true);
  });
});

describe("InlineBlock failure and repeat clicks", () => {
  it("shows an error block when the check itself fails, not a spinner for ever", async () => {
    configureBlocks(async () => {
      throw new Error("ipc down");
    });
    render(<InlineBlock raw="{}" />);
    expect(
      (await screen.findByTestId("inline-block-error")).textContent,
    ).toContain("ipc down");
  });
  it("sends once however often the button is clicked", async () => {
    const send = vi.fn();
    shown({
      component: {
        id: "root",
        component: "ActionButton",
        label: "Go",
        action: { event: { name: "send_message" } },
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" onSend={send} />);
    const b = await screen.findByRole("button", { name: "Go" });
    fireEvent.click(b);
    fireEvent.click(b);
    expect(send).toHaveBeenCalledTimes(1);
  });
  it("draws a chart, a KPI and a table from their data", async () => {
    shown({
      component: {
        id: "root",
        component: "Table",
        columns: ["A", "B"],
        rows: [["x", 1]],
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" />);
    expect(
      (await screen.findByTestId("inline-block-table")).textContent,
    ).toContain("x");
    cleanup();
    shown({
      component: {
        id: "root",
        component: "KPI",
        label: "Rev",
        value: 5,
        delta: "+1",
        trend: "up",
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" />);
    expect(
      (await screen.findByTestId("inline-block-kpi")).textContent,
    ).toContain("Rev");
    cleanup();
    shown({
      component: {
        id: "root",
        component: "Chart",
        kind: "bar",
        points: [{ label: "a", value: 1 }],
      },
      problems: [],
    });
    render(<InlineBlock raw="{}" />);
    expect(await screen.findByTestId("inline-block-chart")).toBeTruthy();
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
