import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { PairOffer, PairProgress } from "../ipc/types";
import { PairDeviceDialog, timeLeftText } from "./PairDeviceDialog";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const LINK = "almend://pair?v=2&a=192.168.1.20:7443&s=SECRET";
const offer = (): PairOffer => ({
  link: LINK,
  expires_at: Math.floor(Date.now() / 1000) + 600,
  qr: ["1010", "0101", "1010", "0101"],
});

function fake(over: Partial<Record<keyof Api, unknown>> = {}) {
  const calls: unknown[][] = [];
  let progress: PairProgress = { state: "waiting", expires_at: 0 };
  const api = {
    nodePairStart: async () => {
      calls.push(["start"]);
      return offer();
    },
    nodePairProgress: async () => progress,
    nodePairAnswer: async (accepted: boolean, attempt: string, numbers: string) => {
      calls.push(["answer", accepted, attempt, numbers]);
      return accepted ? ({ state: "paired", name: "Work phone" } as const) : ({ state: "declined" } as const);
    },
    nodePairCancel: async () => {
      calls.push(["cancel"]);
      return null;
    },
    ...over,
  } as unknown as Api;
  return {
    api,
    calls,
    set: (p: PairProgress) => {
      progress = p;
    },
  };
}

function show(api: Api, extra: { onOpenChange?: (o: boolean) => void; onPaired?: (n: string) => void } = {}) {
  return render(
    <TooltipProvider>
      <ToastProvider>
        <PairDeviceDialog
          api={api}
          open
          onOpenChange={extra.onOpenChange ?? (() => {})}
          onPaired={extra.onPaired ?? (() => {})}
        />
      </ToastProvider>
    </TooltipProvider>,
  );
}

describe("Pair a device", () => {
  it("makes a code, shows a QR code for a phone with the link hidden and not copyable", async () => {
    const { api } = fake();
    show(api);
    expect(screen.getByText("Making a code…")).toBeTruthy();
    const qr = await screen.findByRole("img", {
      name: "Pairing code for your phone; the link is available under Can't scan?",
    });
    expect(qr.getAttribute("width")).toBe("200");
    expect(screen.getByText(/expires in 10 minutes/)).toBeTruthy();
    expect(screen.getByText("Waiting for your device to connect…")).toBeTruthy();
    expect(screen.queryByText(LINK)).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy link" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Can't scan? Show the link" }));
    expect(screen.getByText(LINK)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Copy link" })).toBeNull();
  });

  it("for a computer, shows the link with Copy link and the command", async () => {
    const { api } = fake();
    show(api);
    await screen.findByRole("img");
    fireEvent.click(screen.getByRole("radio", { name: "Computer" }));
    expect(screen.getByText(LINK)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copy link" })).toBeTruthy();
    expect(screen.getByText("dn node pair")).toBeTruthy();
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("says why no code could be made and tries again", async () => {
    let n = 0;
    const { api } = fake({
      nodePairStart: async () => {
        if (n++ === 0) throw { code: "node_pair_unavailable", message: "The Node couldn't open a pairing." };
        return offer();
      },
    });
    show(api);
    expect(await screen.findByText(/Couldn't make a code\. The Node couldn't open a pairing\./)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("img")).toBeTruthy();
  });

  it("says when the Node is busy with another pairing", async () => {
    const { api } = fake({
      nodePairStart: async () => {
        throw { code: "node_pair_busy", message: "Your Node is busy with another pairing. Wait a moment, then try again." };
      },
    });
    show(api);
    expect(await screen.findByText(/Your Node is busy with another pairing/)).toBeTruthy();
    expect(screen.queryByText(/Couldn't make a code/)).toBeNull();
  });

  it("shows the check numbers when a device joins, and adds it on They match", async () => {
    const { api, set, calls } = fake();
    const paired: string[] = [];
    show(api, { onPaired: (n) => paired.push(n) });
    await screen.findByRole("img");
    set({ state: "joining", name: "Work phone", kind: "phone", numbers: "4821 0937 5512", attempt: "a1" });
    const numbers = await screen.findByTestId("check-numbers", {}, { timeout: 4000 });
    expect(numbers.textContent).toBe("4821 0937 5512");
    expect(screen.getByRole("heading", { name: "Work phone wants to join" })).toBeTruthy();
    // Focus lands on the step's heading, never on the button that answers.
    await waitFor(() => expect(document.activeElement?.tagName).toBe("H3"));
    fireEvent.click(screen.getByRole("button", { name: "They match" }));
    await waitFor(() => expect(paired).toEqual(["Work phone"]));
    expect(calls).toContainEqual(["answer", true, "a1", "4821 0937 5512"]);
  });

  it("They don't match stops it, adds nothing and offers a new code", async () => {
    const { api, set, calls } = fake();
    const paired: string[] = [];
    show(api, { onPaired: (n) => paired.push(n) });
    await screen.findByRole("img");
    set({ state: "joining", name: "Work phone", kind: "phone", numbers: "4821 0937 5512", attempt: "a1" });
    await screen.findByTestId("check-numbers", {}, { timeout: 4000 });
    fireEvent.click(screen.getByRole("button", { name: "They don't match" }));
    expect(await screen.findByText("Pairing stopped. Nothing was shared. Start again with a new code.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Show a new code" })).toBeTruthy();
    expect(paired).toEqual([]);
    expect(calls).toContainEqual(["answer", false, "a1", "4821 0937 5512"]);
  });

  it("a pairing that finished while the answer was on its way still adds the device", async () => {
    const { api, set } = fake({
      nodePairAnswer: async () => {
        throw { code: "node", message: "Couldn't reach your Node." };
      },
    });
    const paired: string[] = [];
    show(api, { onPaired: (n) => paired.push(n) });
    await screen.findByRole("img");
    set({ state: "joining", name: "Work phone", kind: "phone", numbers: "4821 0937 5512", attempt: "a1" });
    await screen.findByTestId("check-numbers", {}, { timeout: 4000 });
    set({ state: "paired", name: "Work phone" });
    await waitFor(() => expect(paired).toEqual(["Work phone"]), { timeout: 4000 });
  });

  it("the check numbers are a labelled group, read digit by digit in the groups shown", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "joining", name: "Work phone", kind: "phone", numbers: "4821 0937 5512", attempt: "a1" });
    const group = await screen.findByRole("group", { name: "Check numbers" }, { timeout: 4000 });
    expect(group.textContent).toContain("4 8 2 1, 0 9 3 7, 5 5 1 2");
    // The shown digits are not read a second time as numbers.
    expect(screen.getByTestId("check-numbers").getAttribute("aria-hidden")).toBe("true");
  });

  it("a Node that joins is called a Node, a phone a phone", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "joining", name: "Office Node", kind: "node", numbers: "1111 2222 3333", attempt: "a2" });
    expect(await screen.findByText(/Check that your Node shows the same numbers/, {}, { timeout: 4000 })).toBeTruthy();
    expect(screen.queryByText(/your computer shows/)).toBeNull();
  });

  it("a licence refusal shows the Node's sentence and no Try again", async () => {
    const { api } = fake({
      nodePairStart: async () => {
        throw { code: "node_pair_licence", message: "Pairing is off while the Node's licence can't be used." };
      },
    });
    show(api);
    expect(await screen.findByText("Pairing is off while the Node's licence can't be used.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });

  it("a device the licence has no room for ends the pairing and says which kind is full", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "full", kind: "computer", computers: 2, max_computers: 2, phones: 0, max_phones: 1 });
    expect(await screen.findByText(/no room for another computer/, {}, { timeout: 4000 })).toBeTruthy();
    expect(screen.queryByText(/another phone/)).toBeNull();
  });

  it("a licence with no phones says so instead of asking to remove a device", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "full", kind: "phone", computers: 1, max_computers: 2, phones: 0, max_phones: 0 });
    expect(await screen.findByText(/doesn't include phones/, {}, { timeout: 4000 })).toBeTruthy();
    expect(screen.queryByText(/Remove a device/)).toBeNull();
  });

  it("a state from a newer Node says this device needs an update", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "unknown" });
    expect(await screen.findByText(/needs an update to finish pairing/, {}, { timeout: 4000 })).toBeTruthy();
  });

  it("a full Node refuses a code with its own sentence and no Try again", async () => {
    const { api } = fake({
      nodePairStart: async () => {
        throw { code: "node_pair_full", message: "There is no room for another device." };
      },
    });
    show(api);
    expect(await screen.findByText("There is no room for another device.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });

  it("an old Node can't pair from here, says so and offers no Try again", async () => {
    const { api } = fake({
      nodePairStart: async () => {
        throw { code: "node_version", message: "Your Node is too old to pair a device from here." };
      },
    });
    show(api);
    expect(await screen.findByText("Your Node is too old to pair a device from here.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(screen.queryByText(/Couldn't make a code/)).toBeNull();
  });

  it("after Try again, focus goes to the status line, not to the page", async () => {
    let n = 0;
    const { api } = fake({
      nodePairStart: async () => {
        if (n++ === 0) throw { code: "node_pair_unavailable", message: "The Node couldn't open a pairing." };
        return offer();
      },
    });
    show(api);
    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    fireEvent.click(retry);
    const status = await screen.findByText("Waiting for your device to connect…");
    expect(document.activeElement).toBe(status);
  });

  it("when Try again fails again, focus goes to the new Try again button", async () => {
    const { api } = fake({
      nodePairStart: async () => {
        throw { code: "node_pair_unavailable", message: "The Node couldn't open a pairing." };
      },
    });
    show(api);
    const retry = await screen.findByRole("button", { name: "Try again" });
    // Focus is checked the moment the new button is on the page, not some time later: moving it
    // once the page is idle left it on the dialog on a slow machine (#1573).
    let whenDrawn: boolean | undefined;
    const watch = new MutationObserver(() => {
      const again = screen.queryByRole("button", { name: "Try again" });
      if (again !== null && whenDrawn === undefined) whenDrawn = document.activeElement === again;
    });
    watch.observe(document.body, { childList: true, subtree: true });
    try {
      fireEvent.click(retry);
      await waitFor(() => expect(whenDrawn).toBeDefined());
    } finally {
      watch.disconnect();
    }
    expect(whenDrawn).toBe(true);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Try again" }));
  });

  it("after Show a new code, focus goes to the status line", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "locked" });
    const again = await screen.findByRole("button", { name: "Show a new code" }, { timeout: 4000 });
    again.focus();
    set({ state: "waiting", expires_at: 0 });
    fireEvent.click(again);
    const status = await screen.findByText("Waiting for your device to connect…");
    await waitFor(() => expect(document.activeElement).toBe(status));
  });

  it("focus that moved away while the new code was being made comes back on Waiting (#1327)", async () => {
    let release: (() => void) | null = null;
    let starts = 0;
    const { api, set } = fake({
      nodePairStart: async () => {
        starts += 1;
        // The second code waits until the test lets it through.
        if (starts > 1) await new Promise<void>((r) => (release = r));
        return offer();
      },
    });
    show(api);
    await screen.findByRole("img");
    set({ state: "locked" });
    const again = await screen.findByRole("button", { name: "Show a new code" }, { timeout: 4000 });
    again.focus();
    set({ state: "waiting", expires_at: 0 });
    fireEvent.click(again);
    const making = await screen.findByText("Making a code…");
    expect(document.activeElement).toBe(making);
    // Something else takes focus while the code is being made.
    screen.getByRole("button", { name: "Cancel" }).focus();
    await act(async () => release?.());
    const status = await screen.findByText("Waiting for your device to connect…");
    await waitFor(() => expect(document.activeElement).toBe(status));
  });

  it("a code that was tried wrongly too often says so and offers a new one", async () => {
    const { api, set, calls } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "locked" });
    expect(await screen.findByText(/Too many wrong attempts/, {}, { timeout: 4000 })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show a new code" }));
    await waitFor(() => expect(calls.filter((c) => c[0] === "start")).toHaveLength(2));
  });

  it("a code that ran out says so", async () => {
    const { api, set } = fake();
    show(api);
    await screen.findByRole("img");
    set({ state: "expired" });
    expect(await screen.findByText("This code expired.", {}, { timeout: 4000 })).toBeTruthy();
  });

  it("closing the dialog closes the code on the Node", async () => {
    const { api, calls } = fake();
    const view = show(api);
    await screen.findByRole("img");
    view.unmount();
    await waitFor(() => expect(calls).toContainEqual(["cancel"]));
  });

  it("counts the time left as minutes and seconds", () => {
    expect(timeLeftText(545)).toBe("9:05");
    expect(timeLeftText(42)).toBe("0:42");
    expect(timeLeftText(-3)).toBe("0:00");
  });
});
