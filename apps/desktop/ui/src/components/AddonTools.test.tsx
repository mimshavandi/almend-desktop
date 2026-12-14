import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { AddonToolView } from "../ipc/types";
import { AddonTools } from "./AddonTools";
import { ToastProvider } from "./toast";

const tools: AddonToolView[] = [
  { name: "send", description: "Sends it.", tier: "external_write", approval_required: false, approval_required_by: null },
  { name: "reply", description: "Replies.", tier: "external_write", approval_required: true, approval_required_by: "you" },
  { name: "pay", description: "Pays.", tier: "destructive", approval_required: true, approval_required_by: "addon" },
];

afterEach(cleanup);

function setup(over: Partial<Api> = {}, off = false) {
  const addonSetToolAlwaysAsk = vi.fn(async () => null);
  const onChanged = vi.fn();
  render(
    <ToastProvider>
      <AddonTools
        api={{ addonSetToolAlwaysAsk, ...over } as unknown as Api}
        id="brief"
        name="Daily brief"
        tools={tools}
        off={off}
        onChanged={onChanged}
      />
    </ToastProvider>,
  );
  return { addonSetToolAlwaysAsk, onChanged };
}

describe("Tools it adds", () => {
  it("turns a mark on at once, without asking", async () => {
    const { addonSetToolAlwaysAsk, onChanged } = setup();
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for send" }));
    await waitFor(() => expect(addonSetToolAlwaysAsk).toHaveBeenCalledWith("brief", "send", true));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
  });

  it("asks before turning the person's own mark off, and keeps it on Keep asking", () => {
    const { addonSetToolAlwaysAsk } = setup();
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for reply" }));
    expect(screen.getByText("Stop always asking for reply?")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep asking" }));
    expect(addonSetToolAlwaysAsk).not.toHaveBeenCalled();
  });

  it("turns the person's own mark off after Stop always asking", async () => {
    const { addonSetToolAlwaysAsk } = setup();
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for reply" }));
    const stop = (await screen.findByRole("button", { name: "Stop always asking" })) as HTMLButtonElement;
    await waitFor(() => expect(stop.disabled).toBe(false), { timeout: 1500 });
    fireEvent.click(stop);
    await waitFor(() => expect(addonSetToolAlwaysAsk).toHaveBeenCalledWith("brief", "reply", false));
  });

  it("shows the add-on's own mark locked", () => {
    setup();
    const sw = screen.getByRole("switch", { name: "Always ask first for pay" }) as HTMLButtonElement;
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(sw.disabled || sw.getAttribute("aria-disabled") === "true").toBe(true);
    expect(screen.getByText("Set by Daily brief. It can't be turned off here.")).toBeTruthy();
  });

  it("says when a save fails, and when the add-on is off the marks stay usable", async () => {
    setup({ addonSetToolAlwaysAsk: vi.fn(async () => Promise.reject(new Error("no"))) }, true);
    expect(screen.getByText(/Daily brief is off, so its tools aren't offered to models. Your marks stay./)).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for send" }));
    await waitFor(() => expect(screen.getByText(/Couldn't save. Try again./)).toBeTruthy());
  });
});
