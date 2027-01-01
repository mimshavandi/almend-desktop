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

  describe("Choices", () => {
    const train: InlineBlockComponent = {
      id: "root",
      component: "Choices",
      title: "Which train do you want?",
      options: ["08:40, direct", "09:15, one change", "Show me later trains"],
    };
    const optionButtons = () => screen.getAllByRole("button") as HTMLButtonElement[];

    it("is a group named by its title with one button per option, in order, and takes no focus on arrival", async () => {
      passes(train);
      render(<InlineBlock args={{}} onAction={async () => true} />);
      const group = await screen.findByRole("group", { name: "Which train do you want?" });
      expect(Array.from(group.querySelectorAll("button")).map((b) => b.textContent)).toEqual(train.options);
      expect(optionButtons().every((b) => !b.disabled)).toBe(true);
      expect(group.contains(document.activeElement)).toBe(false);
      expect(screen.queryByRole("status")).toBeNull();
      // Each label and the title read in their own direction (a Persian chat with a Latin option, and the reverse).
      expect(group.parentElement?.querySelector(".ib-title")?.getAttribute("dir")).toBe("auto");
      expect(group.querySelectorAll('[dir="auto"]')).toHaveLength(3);
    });

    it("a tap sends the option's position, not its words, then locks and marks the pick", async () => {
      passes(train);
      const onAction = vi.fn(async (_a: BlockAction) => true);
      render(<InlineBlock args={{}} onAction={onAction} />);
      fireEvent.click(await screen.findByRole("button", { name: "09:15, one change" }));
      const status = await screen.findByRole("status");
      expect(onAction).toHaveBeenCalledWith({ kind: "pick", index: 1 });
      expect(onAction).toHaveBeenCalledTimes(1);
      expect(status.textContent).toContain("You chose: 09:15, one change.");
      expect(status.textContent).toContain("Sent as your message");
      // Every option is disabled, and only the picked one says so to a screen reader.
      expect(optionButtons().every((b) => b.disabled)).toBe(true);
      const picked = screen.getByRole("button", { name: "09:15, one change (your choice)" });
      expect(picked.classList.contains("is-picked")).toBe(true);
      expect(picked.querySelector("svg")).not.toBeNull();
      expect(screen.getByRole("button", { name: "08:40, direct" }).classList.contains("is-picked")).toBe(false);
      // Focus moves to the line that says it was sent: the button that was tapped is disabled now.
      await waitFor(() => expect(document.activeElement).toBe(status));
      fireEvent.click(screen.getByRole("button", { name: "08:40, direct" }));
      expect(onAction).toHaveBeenCalledTimes(1);
    });

    it("arrives locked, with the pick marked, when the engine has recorded it; focus stays where it was", async () => {
      passes(train);
      const onAction = vi.fn(async (_a: BlockAction) => true);
      render(<InlineBlock args={{}} onAction={onAction} used={{}} picked="Show me later trains" />);
      const status = await screen.findByRole("status");
      expect(status.textContent).toContain("You chose: Show me later trains.");
      expect(optionButtons().every((b) => b.disabled)).toBe(true);
      expect(screen.getByRole("button", { name: "Show me later trains (your choice)" }).classList.contains("is-picked")).toBe(true);
      expect(document.activeElement).not.toBe(status);
      fireEvent.click(screen.getByRole("button", { name: "08:40, direct" }));
      expect(onAction).not.toHaveBeenCalled();
    });

    it("arrives locked with nothing marked when which option was sent is no longer known", async () => {
      passes(train);
      render(<InlineBlock args={{}} onAction={async () => true} used={{}} picked={null} />);
      expect((await screen.findByRole("status")).textContent).toBe("Already answered.");
      expect(optionButtons().every((b) => b.disabled)).toBe(true);
      expect(document.querySelector(".is-picked")).toBeNull();
      expect(screen.queryByText(/your choice/)).toBeNull();
    });

    it("a send that did not start enables the options again, says so, and puts focus back on the tapped option", async () => {
      passes(train);
      const onAction = vi.fn(async (_a: BlockAction) => false);
      render(<InlineBlock args={{}} onAction={onAction} />);
      fireEvent.click(await screen.findByRole("button", { name: "09:15, one change" }));
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain("Couldn’t send your choice. Try again.");
      expect(screen.queryByRole("status")).toBeNull();
      await waitFor(() => expect(optionButtons().every((b) => !b.disabled)).toBe(true));
      await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "09:15, one change" })));
      // The block was not used: another try goes out, and the message goes away while it does.
      fireEvent.click(screen.getByRole("button", { name: "08:40, direct" }));
      expect(onAction).toHaveBeenLastCalledWith({ kind: "pick", index: 0 });
      await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    });

    it("without a handler nothing can be picked", async () => {
      passes(train);
      render(<InlineBlock args={{}} />);
      await screen.findByRole("group");
      expect(optionButtons().every((b) => b.disabled)).toBe(true);
    });

    it("draws the model's words as text", async () => {
      passes({ id: "root", component: "Choices", title: "<b>Pick</b>", options: ["<img src=x onerror=alert(1)>", "[a](https://evil.example)"] });
      const { container } = render(<InlineBlock args={{}} onAction={async () => true} />);
      await screen.findByRole("group");
      expect(container.querySelector("img, a, b")).toBeNull();
      expect(container.textContent).toContain("<img src=x");
    });

    it("two Choices blocks name their own groups", async () => {
      passes(train);
      render(
        <>
          <InlineBlock args={{ n: 1 }} />
          <InlineBlock args={{ n: 2 }} />
        </>,
      );
      await waitFor(() => expect(screen.getAllByRole("group")).toHaveLength(2));
      const [a, b] = screen.getAllByRole("group");
      expect(a?.getAttribute("aria-labelledby")).not.toBe(b?.getAttribute("aria-labelledby"));
    });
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
