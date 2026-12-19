import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BlockAction, BlockCheck, InlineBlockComponent } from "../ipc/types";
import { InlineBlock, configureBlocks } from "./InlineBlock";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const passes = (component: InlineBlockComponent) => configureBlocks(async (): Promise<BlockCheck> => ({ component, problems: [] }));

describe("InlineBlock", () => {
  it("draws only what the engine passed, and says why when it did not", async () => {
    configureBlocks(async () => ({ component: null, problems: ["/createSurface: `Video` is not in the catalog"] }));
    render(<InlineBlock args={{}} />);
    expect((await screen.findByTestId("inline-block-error")).textContent).toContain("Video");
  });

  it("shows an error block when the check itself fails, not a spinner for ever", async () => {
    configureBlocks(async () => {
      throw new Error("ipc down");
    });
    render(<InlineBlock args={{}} />);
    expect((await screen.findByTestId("inline-block-error")).textContent).toContain("ipc down");
  });

  it("draws text as text: markup and links in a block stay inert", async () => {
    passes({ id: "root", component: "Status", level: "info", title: "<img src=x onerror=alert(1)>", text: "[a](https://evil.example)" });
    const { container } = render(<InlineBlock args={{}} />);
    await screen.findByTestId("inline-block-status");
    expect(container.querySelector("img, a")).toBeNull();
    expect(container.textContent).toContain("<img src=x");
  });

  it("draws a list as a numbered or bulleted list", async () => {
    passes({ id: "root", component: "List", title: "Steps", kind: "numbered", items: ["Mix", "Bake"] });
    const { container } = render(<InlineBlock args={{}} />);
    await screen.findByTestId("inline-block-list");
    expect(container.querySelector("ol")?.querySelectorAll("li")).toHaveLength(2);
    cleanup();
    passes({ id: "root", component: "List", items: ["a"] });
    const b = render(<InlineBlock args={{}} />);
    await screen.findByTestId("inline-block-list");
    expect(b.container.querySelector("ul")).not.toBeNull();
  });

  it("draws a progress bar with its value, range and a text value for screen readers", async () => {
    passes({ id: "root", component: "ProgressBar", label: "Reading", value: 7, max: 10, unit: "chapters" });
    render(<InlineBlock args={{}} />);
    const bar = await screen.findByRole("progressbar", { name: "Reading" });
    expect(bar.getAttribute("aria-valuenow")).toBe("7");
    expect(bar.getAttribute("aria-valuemin")).toBe("0");
    expect(bar.getAttribute("aria-valuemax")).toBe("10");
    expect(bar.getAttribute("aria-valuetext")).toBe("7 of 10 chapters");
    expect((bar.firstElementChild as HTMLElement).style.width).toBe("70%");
  });

  it("a button asks to send once, and says Sent afterwards", async () => {
    passes({ id: "root", component: "ActionButton", label: "Summarise", action: { event: { name: "send_message" } } });
    const onAction = vi.fn(async (_a: BlockAction) => true);
    render(<InlineBlock args={{}} onAction={onAction} />);
    const b = await screen.findByRole("button", { name: "Summarise" });
    fireEvent.click(b);
    await screen.findByText("Sent");
    expect(onAction).toHaveBeenCalledWith({ kind: "click" });
    expect((screen.getByRole("button", { name: "Summarise" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Summarise" }));
    expect(onAction).toHaveBeenCalledTimes(1);
  });

  it("a block the engine already recorded as used is locked on arrival, a button and a form", async () => {
    passes({ id: "root", component: "ActionButton", label: "Summarise", action: { event: { name: "send_message" } } });
    const onAction = vi.fn(async (_a: BlockAction) => true);
    render(<InlineBlock args={{}} onAction={onAction} used={{}} />);
    await screen.findByText("Sent");
    expect((screen.getByRole("button", { name: "Summarise" }) as HTMLButtonElement).disabled).toBe(true);
    cleanup();
    passes({ id: "root", component: "Form", fields: [{ name: "city", label: "City", kind: "text", required: true }], submitLabel: "Send", action: { event: { name: "submit_form" } } });
    render(<InlineBlock args={{}} onAction={onAction} used={{ city: "Oslo" }} />);
    await screen.findByText("Sent");
    expect(screen.getByText("Oslo").tagName).toBe("OUTPUT");
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);
    expect(onAction).not.toHaveBeenCalled();
  });

  it("focus moves to Sent after a send here, and not on a block that arrives already sent", async () => {
    passes({ id: "root", component: "ActionButton", label: "Go", action: { event: { name: "send_message" } } });
    render(<InlineBlock args={{}} onAction={async () => true} />);
    fireEvent.click(await screen.findByRole("button", { name: "Go" }));
    const sent = await screen.findByText("Sent");
    await waitFor(() => expect(document.activeElement).toBe(sent));
    cleanup();
    render(<InlineBlock args={{}} used={{}} />);
    const again = await screen.findByText("Sent");
    expect(document.activeElement).not.toBe(again);
  });

  it("two forms with the same field name do not share ids, and required fields say so", async () => {
    const form: InlineBlockComponent = {
      id: "root",
      component: "Form",
      fields: [
        { name: "city", label: "City", kind: "text", required: true },
        { name: "plan", label: "Plan", kind: "choice", options: ["Free", "Team"], required: true },
      ],
      submitLabel: "Send",
      action: { event: { name: "submit_form" } },
    };
    passes(form);
    const { container } = render(
      <>
        <InlineBlock args={{ n: 1 }} />
        <InlineBlock args={{ n: 2 }} />
      </>,
    );
    await waitFor(() => expect(container.querySelectorAll("input").length).toBe(2));
    const [a, b] = Array.from(container.querySelectorAll("input"));
    expect(a?.id).not.toBe(b?.id);
    expect(a?.required).toBe(true);
    const selects = screen.getAllByRole("combobox", { name: /Plan/ });
    expect(selects[0]?.getAttribute("aria-required")).toBe("true");
  });

  it("a pie with six slices draws six slices", async () => {
    passes({
      id: "root",
      component: "Chart",
      kind: "pie",
      points: ["a", "b", "c", "d", "e", "f"].map((label, i) => ({ label, value: i + 1 })),
    });
    const { container } = render(<InlineBlock args={{}} />);
    await screen.findByTestId("inline-block-chart");
    expect(container.querySelectorAll(".ib-slice")).toHaveLength(6);
  });

  it("a send that did not start leaves the button usable", async () => {
    passes({ id: "root", component: "ActionButton", label: "Go", action: { event: { name: "send_message" } } });
    const onAction = vi.fn(async (_a: BlockAction) => false);
    render(<InlineBlock args={{}} onAction={onAction} />);
    fireEvent.click(await screen.findByRole("button", { name: "Go" }));
    await waitFor(() => expect((screen.getByRole("button", { name: "Go" }) as HTMLButtonElement).disabled).toBe(false));
    expect(screen.queryByText("Sent")).toBeNull();
  });

  it("without a handler nothing is clickable", async () => {
    passes({ id: "root", component: "ActionButton", label: "Go", action: { event: { name: "send_message" } } });
    render(<InlineBlock args={{}} />);
    expect((await screen.findByRole("button", { name: "Go" }) as HTMLButtonElement).disabled).toBe(true);
  });

  const form: InlineBlockComponent = {
    id: "root",
    component: "Form",
    title: "Trip",
    fields: [
      { name: "city", label: "City", kind: "text", required: true },
      { name: "nights", label: "Nights", kind: "number" },
    ],
    submitLabel: "Send",
    action: { event: { name: "submit_form" } },
  };

  it("a form needs its required fields, sends only the typed values, then shows them read-only", async () => {
    passes(form);
    const onAction = vi.fn(async (_a: BlockAction) => true);
    render(<InlineBlock args={{}} onAction={onAction} />);
    const send = await screen.findByRole("button", { name: "Send" });
    expect((send as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("This goes to the chat’s model.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText(/City/), { target: { value: "Porto" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await screen.findByText("Sent");
    expect(onAction).toHaveBeenCalledWith({ kind: "submit", values: { city: "Porto" } });
    const out = screen.getByText("Porto");
    expect(out.tagName).toBe("OUTPUT");
    expect(out.className).toContain("ib-readonly");
    expect(screen.queryByLabelText(/Nights/)?.tagName).toBe("OUTPUT");
  });

  it("a choice is picked from a list of the options", async () => {
    passes({
      id: "root",
      component: "Form",
      fields: [{ name: "plan", label: "Plan", kind: "choice", options: ["Free", "Team"] }],
      submitLabel: "Send",
      action: { event: { name: "submit_form" } },
    });
    render(<InlineBlock args={{}} onAction={async () => true} />);
    const trigger = await screen.findByRole("combobox", { name: /Plan/ });
    expect(trigger).toBeTruthy();
    expect(document.querySelector("select")).toBeNull();
  });
});
