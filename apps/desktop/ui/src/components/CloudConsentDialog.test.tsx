import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import { CloudConsentDialog } from "./CloudConsentDialog";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

function ui(setCloudConsent: (id: string, allowed: boolean) => Promise<unknown>) {
  const log: string[] = [];
  render(
    <TooltipProvider>
      <ToastProvider>
        <CloudConsentDialog
          api={{ setCloudConsent } as unknown as Api}
          serverId="gmail"
          service="Gmail"
          open
          onOpenChange={(o) => log.push(`open:${o}`)}
          onAnswered={(a) => log.push(`answered:${a}`)}
        />
      </ToastProvider>
    </TooltipProvider>,
  );
  return log;
}

describe("CloudConsentDialog (#478)", () => {
  it("asks plainly, and Allow saves for this service", async () => {
    const calls: [string, boolean][] = [];
    const log = ui(async (id, a) => void calls.push([id, a]));
    expect(await screen.findByText("Can Gmail's content go to your cloud chat model?")).toBeTruthy();
    expect(screen.getByText(/under its own terms/)).toBeTruthy();
    expect(screen.getByText(/kept 30 days/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow for cloud models" }));
    await waitFor(() => expect(calls).toEqual([["gmail", true]]));
    await waitFor(() => expect(log).toContain("answered:true"));
  });

  it("Not now saves a no, so it isn't asked again", async () => {
    const calls: [string, boolean][] = [];
    const log = ui(async (id, a) => void calls.push([id, a]));
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    await waitFor(() => expect(calls).toEqual([["gmail", false]]));
    await waitFor(() => expect(log).toContain("answered:false"));
  });

  it("a failed save says so and stays open, allowing nothing", async () => {
    const log = ui(async () => {
      throw { code: "storage", message: "disk full" };
    });
    fireEvent.click(await screen.findByRole("button", { name: "Allow for cloud models" }));
    expect(await screen.findByText(/Couldn't save your answer\. Try again\./)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Not now" })).toBeTruthy();
    expect(log.some((l) => l.startsWith("answered"))).toBe(false);
  });

  it("Escape means Not now", async () => {
    const calls: [string, boolean][] = [];
    ui(async (id, a) => void calls.push([id, a]));
    fireEvent.keyDown(await screen.findByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(calls).toEqual([["gmail", false]]));
  });
});
