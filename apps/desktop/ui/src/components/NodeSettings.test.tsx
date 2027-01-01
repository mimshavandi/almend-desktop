import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { JoinStarted, NodeOverview } from "../ipc/types";
import { LOST_COMPUTER_URL, daysLeft, isolate, lastSyncedText, NodeSettings, PLAN_URL, thisDeviceSyncText, whenText } from "./NodeSettings";
import { TooltipProvider } from "./primitives";
import { textOf } from "../messages/useT";
import { PLAN_NAME } from "../plan";
import { markNodeMade } from "../nodeMade";
import { ToastProvider } from "./toast";

const t = textOf("devices", "en");

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const NOW = Date.now();
const none: NodeOverview = {
  paired: null,
  this_computer: "MacBook Pro",
  online: false,
  status: null,
  devices: [],
  problem: null,
  sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 },
};
const paired: NodeOverview = {
  this_computer: "MacBook Pro",
  paired: { name: "Home server", address: "192.168.1.20:7443", paired_at: NOW, last_reached_at: NOW },
  online: true,
  status: {
    name: "Home server",
    version: "1.4.0",
    secret_store: "systemd_credential",
    secret_store_label: "Encrypted file, key from a systemd credential",
    protected_at_rest: true,
    devices: 3,
    reachable_from_outside: false,
  },
  devices: [
    { id: "n1", name: "Home server", kind: "node", last_synced_at: NOW, this_device: false },
    { id: "d1", name: "MacBook Pro", kind: "desktop", last_synced_at: NOW, this_device: true },
    { id: "p1", name: "Work phone", kind: "phone", last_synced_at: NOW - 5 * 60_000, this_device: false },
  ],
  problem: null,
  sync: { state: "up_to_date", last_synced_at: NOW, failures: 0, error: null, applied: 0 },
};

function fake(start: NodeOverview, over: Partial<Api> = {}) {
  let view = start;
  const calls: unknown[][] = [];
  let release: (v: NodeOverview) => void = () => {};
  const api = {
    nodeRole: async () => ({ role: "not_active" as const }),
    nodeRoleRetry: async () => ({ role: "not_active" as const }),
    nodeOverview: async () => view,
    nodeJoinBegin: async (link: string): Promise<JoinStarted> => {
      calls.push(["begin", link]);
      return { numbers: ["4821", "0937", "5512"], address: "192.168.1.20:7443" };
    },
    nodeJoinWait: () =>
      new Promise<NodeOverview>((resolve) => {
        release = (v) => {
          view = v;
          resolve(v);
        };
      }),
    nodeJoinCancel: async () => {
      calls.push(["cancel"]);
      return null;
    },
    nodeRemoveDevice: async (id: string) => {
      calls.push(["remove", id]);
      view = { ...view, devices: view.devices.filter((d) => d.id !== id) };
      return view;
    },
    nodeUnpair: async () => {
      calls.push(["unpair"]);
      view = none;
      return view;
    },
    nodeForget: async () => {
      calls.push(["forget"]);
      view = none;
      return view;
    },
    nodeSyncNow: async () => {
      calls.push(["sync"]);
      view = { ...view, sync: { ...view.sync, state: "syncing", error: null, failures: 0 } };
      return view;
    },
    ...over,
  } as unknown as Api;
  return { api, calls, confirmOnNode: (v: NodeOverview) => release(v) };
}

function show(api: Api) {
  return render(
    <TooltipProvider>
      <ToastProvider>
        <NodeSettings api={api} />
      </ToastProvider>
    </TooltipProvider>,
  );
}

describe("Settings › Devices (ADR-0014)", () => {
  it("with no Node, says what this computer could become and offers to pair with a Node elsewhere", async () => {
    show(fake(none).api);
    expect(await screen.findByRole("heading", { name: "Use Almend on your other devices" })).toBeTruthy();
    expect(screen.getByText(t("free-lead", { plan: PLAN_NAME }))).toBeTruthy();
    expect(screen.getByRole("button", { name: t("free-button", { plan: PLAN_NAME }) })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Pair with a Node on another computer" })).toBeTruthy();
  });

  it("the dialog that pairs with a Node says what a Node holds before anything is pasted", async () => {
    show(fake(none).api);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const d = await screen.findByTestId("join-node-dialog");
    expect(within(d).getByText(/unencrypted/)).toBeTruthy();
    expect(within(d).getByText(/Only pair one you control/)).toBeTruthy();
  });

  it("joins with a link: shows the check numbers, waits for the Node, then shows it paired", async () => {
    const f = fake(none);
    show(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    const connect = within(dialog).getByRole("button", { name: "Connect" }) as HTMLButtonElement;
    expect(connect.disabled).toBe(true);
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), {
      target: { value: "  almend://pair?v=1&a=nas:7443  " },
    });
    fireEvent.click(connect);
    const numbers = await within(dialog).findByTestId("check-numbers");
    expect(numbers.textContent).toBe("4821 0937 5512");
    expect(numbers.getAttribute("aria-label")).toBe("4821, 0937, 5512");
    expect(within(dialog).getByText("Waiting for you to confirm on the Node…")).toBeTruthy();
    expect(f.calls[0]).toEqual(["begin", "almend://pair?v=1&a=nas:7443"]);
    f.confirmOnNode(paired);
    expect(await screen.findByRole("heading", { name: /Home server/ })).toBeTruthy();
    expect(screen.queryByTestId("join-node-dialog")).toBeNull();
  });

  it("'They don't match' stops pairing and says nothing was shared", async () => {
    const f = fake(none);
    show(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), { target: { value: "almend://pair?x" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    fireEvent.click(await within(dialog).findByRole("button", { name: "They don't match" }));
    expect(await within(dialog).findByText(/Pairing stopped. Nothing was shared/)).toBeTruthy();
    expect(f.calls).toContainEqual(["cancel"]);
  });

  it("Cancel while connecting stops the join on this computer too", async () => {
    let finish: (v: JoinStarted) => void = () => {};
    const f = fake(none, {
      nodeJoinBegin: () =>
        new Promise<JoinStarted>((resolve) => {
          finish = resolve;
        }),
    });
    show(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), {
      target: { value: "almend://pair?v=1&a=nas:7443" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    await within(dialog).findByText("Connecting…");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(f.calls).toContainEqual(["cancel"]));
    finish({ numbers: ["1", "2", "3"], address: "nas:7443" });
  });

  it("a bad link shows the reason in the dialog, which stays open", async () => {
    const f = fake(none, {
      nodeJoinBegin: async () => {
        throw { code: "node_link", message: "This link has expired or was already used. Run dn node pair again for a new one." };
      },
    } as Partial<Api>);
    show(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), { target: { value: "almend://pair?old" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    expect(await within(dialog).findByRole("alert")).toBeTruthy();
    expect(within(dialog).getByText(/expired or was already used/)).toBeTruthy();
    expect(within(dialog).getByLabelText("Pairing link")).toBeTruthy();
  });

  it("paired and online: four cards, each about one thing", async () => {
    show(fake(paired).api);
    expect(await screen.findByText("Online")).toBeTruthy();
    const names = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent?.trim());
    expect(names).toEqual(["This computer", "Home server Online", "Paired devices", "Pair a new device"]);
    // This computer: its name, where it stands, and how sync is.
    const mine = screen.getByRole("heading", { name: "This computer" }).closest("section")!;
    expect(within(mine).getByText("MacBook Pro")).toBeTruthy();
    expect(within(mine).getByText(`This computer is paired with ${isolate("Home server")}`)).toBeTruthy();
    expect(within(mine).getByText(/Up to date · synced/)).toBeTruthy();
    // The Node: its facts.
    expect(screen.getByText("1.4.0")).toBeTruthy();
    expect(screen.getByText("192.168.1.20:7443")).toBeTruthy();
    expect(screen.getByText("Encrypted file, key from a systemd credential")).toBeTruthy();
    expect(screen.queryByText("Unprotected")).toBeNull();
    expect(screen.getByText("Devices on its network")).toBeTruthy();
    // The list holds the others only: not this computer and not the Node.
    const list = screen.getByRole("heading", { name: "Paired devices" }).closest("section")!;
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(within(list).getByText("Work phone")).toBeTruthy();
    expect(within(list).getByText("Phone")).toBeTruthy();
    expect(within(list).getByText("Last synced 5 min ago")).toBeTruthy();
    expect(screen.queryByRole("button", { name: `More for ${isolate("Home server")}` })).toBeNull();
    expect(screen.queryByRole("button", { name: `More for ${isolate("MacBook Pro")}` })).toBeNull();
    expect(screen.getByRole("button", { name: `More for ${isolate("Work phone")}` })).toBeTruthy();
  });

  it("Pair a device asks the Node for a code and shows it in a dialog", async () => {
    const f = fake(paired, {
      nodePairStart: async () => ({ link: "almend://pair?x", expires_at: SECS + 600, qr: ["10", "01"] }),
      nodePairProgress: async () => ({ state: "waiting", expires_at: SECS + 600 }),
      nodePairCancel: async () => null,
    } as Partial<Api>);
    show(f.api);
    await screen.findByText("Online");
    fireEvent.click(screen.getByRole("button", { name: "Pair a device" }));
    expect(await screen.findByRole("dialog", { name: "Pair a device" })).toBeTruthy();
    expect(await screen.findByRole("img", { name: /Pairing code for your phone/ })).toBeTruthy();
  });

  it("Pair a device waits for the Node to answer, and says why", async () => {
    show(fake({ ...paired, online: false, status: null, devices: [] }).api);
    await screen.findByText("Offline");
    const card = screen.getByRole("heading", { name: "Pair a new device" }).closest("section")!;
    expect((within(card).getByRole("button", { name: "Pair a device" }) as HTMLButtonElement).disabled).toBe(true);
    expect(within(card).getByText("Pairing needs your Node to answer.")).toBeTruthy();
  });

  it("Pair a device is off while the Node's licence can't be used, and says why", async () => {
    show(
      fake({
        ...paired,
        status: {
          ...paired.status!,
          licence: { state: "ended", kind: "pro", licensee: "Jo Rivera", ended_at: SECS - 86_400 },
        },
      }).api,
    );
    await screen.findByText("Licence ended");
    const card = screen.getByRole("heading", { name: "Pair a new device" }).closest("section")!;
    expect((within(card).getByRole("button", { name: "Pair a device" }) as HTMLButtonElement).disabled).toBe(true);
    expect(within(card).getByText("Pairing is off while the Node's licence can't be used.")).toBeTruthy();
  });

  it("Paired devices links to the help for a lost or broken computer, and only when asked", async () => {
    const opened: string[] = [];
    show(
      fake(paired, {
        openLink: async (url: string) => {
          opened.push(url);
          return true;
        },
      }).api,
    );
    const list = (await screen.findByRole("heading", { name: "Paired devices" })).closest("section")!;
    expect(opened).toEqual([]);
    fireEvent.click(within(list).getByRole("button", { name: "Lost or broken computer?" }));
    await waitFor(() => expect(opened).toEqual([LOST_COMPUTER_URL]));
    expect(LOST_COMPUTER_URL.endsWith("/docs/user/node.md#lost-or-broken-computer")).toBe(true);
  });

  it("with no Node, this computer says so and there are no cards about other devices", async () => {
    show(fake(none).api);
    await screen.findByRole("heading", { name: "Use Almend on your other devices" });
    expect(screen.getByText("MacBook Pro")).toBeTruthy();
    expect(screen.getByText("Not paired with other devices")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Paired devices" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Pair a new device" })).toBeNull();
  });

  it("with the Node not answering, this computer still has its name and the list says why it's empty", async () => {
    show(fake({ ...paired, online: false, status: null, devices: [] }).api);
    await screen.findByText("Offline");
    const mine = screen.getByRole("heading", { name: "This computer" }).closest("section")!;
    expect(within(mine).getByText("MacBook Pro")).toBeTruthy();
    expect(screen.getByText("The device list shows when your Node answers.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Unpair this device" })).toBeNull();
    // It says why Unpair is missing, and what can be done instead.
    expect(screen.getByText(/Unpair needs your Node to answer/)).toBeTruthy();
  });

  it("without an entry for this computer on the Node's list, there is no Unpair button", async () => {
    show(fake({ ...paired, devices: paired.devices.filter((d) => !d.this_device) }).api);
    await screen.findByText("Online");
    expect(screen.queryByRole("button", { name: "Unpair this device" })).toBeNull();
  });

  it("with the Node answering and no other device, the list says so", async () => {
    const alone = { ...paired, devices: paired.devices.filter((d) => d.kind !== "phone") };
    show(fake(alone).api);
    expect(await screen.findByText(/No other devices paired yet/)).toBeTruthy();
  });

  it("a record that can't be read has the Node's card and Forget, and no cards about other devices", async () => {
    const damaged: NodeOverview = {
      ...paired,
      paired: { name: "Your Node", address: "", paired_at: NOW, last_reached_at: null },
      online: false,
      status: null,
      devices: [],
      problem: "This computer's record of its Node can't be read. Choose Forget this Node to clear it.",
    };
    show(fake(damaged).api);
    expect(await screen.findByRole("heading", { name: /Your Node/ })).toBeTruthy();
    expect(screen.getByText(/can't be read/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Forget this Node" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Paired devices" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Pair a new device" })).toBeNull();
  });

  it("a plaintext store is flagged Unprotected", async () => {
    const plain: NodeOverview = {
      ...paired,
      status: { ...paired.status!, secret_store: "insecure_plaintext", secret_store_label: "Plaintext file (unprotected, for testing only)", protected_at_rest: false },
    };
    show(fake(plain).api);
    expect(await screen.findByText("Unprotected")).toBeTruthy();
  });

  it("a Node reachable from outside says so, with what that means", async () => {
    show(fake({ ...paired, status: { ...paired.status!, reachable_from_outside: true } }).api);
    expect(await screen.findByText("Reachable from outside your network")).toBeTruthy();
    expect(screen.getByText(/Anyone who can reach its port can try to connect/)).toBeTruthy();
    expect(screen.queryByText("Devices on its network")).toBeNull();
  });

  it("an older Node that doesn't report who can connect shows no row", async () => {
    const { reachable_from_outside: _, ...older } = paired.status!;
    show(fake({ ...paired, status: older }).api);
    expect(await screen.findByText("Online")).toBeTruthy();
    expect(screen.queryByText("Who can connect")).toBeNull();
  });

  const SECS = Math.floor(NOW / 1000);

  it("licence: an Almend Pro licence shows who it's for, with no reminder", async () => {
    show(
      fake({
        ...paired,
        status: { ...paired.status!, licence: { state: "valid", kind: "pro", licensee: "Jo Rivera", expires_at: null } },
      }).api,
    );
    expect(await screen.findByText("Licence")).toBeTruthy();
    expect(screen.getByText("Almend Pro licence")).toBeTruthy();
    expect(screen.getByText("Licensed to Jo Rivera")).toBeTruthy();
    expect(screen.queryByText("See licences")).toBeNull();
    expect(screen.getByText("Online")).toBeTruthy();
  });

  it("licence: a trial says how long is left, and a warning only in the last 3 days", async () => {
    const trial = (days: number): NodeOverview => ({
      ...paired,
      status: {
        ...paired.status!,
        licence: { state: "valid", kind: "trial", licensee: "Jo", expires_at: SECS + days * 86_400 - 60 },
      },
    });
    show(fake(trial(9)).api);
    expect(await screen.findByText("Trial, 9 days left")).toBeTruthy();
    expect(screen.getByText(/Get a licence to keep the Node running after that/)).toBeTruthy();
    cleanup();
    const opened: string[] = [];
    show(
      fake(trial(2), {
        openTrustedLink: async (url: string) => {
          opened.push(url);
          return true;
        },
      }).api,
    );
    expect(await screen.findByText("Trial ends in 2 days")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "See licences" }));
    await waitFor(() => expect(opened).toEqual([PLAN_URL]));
  });

  it("licence ended: says sync and jobs stopped, nothing deleted, and how to add one", async () => {
    show(
      fake({
        ...paired,
        sync: { state: "stopped", last_synced_at: NOW, failures: 5, error: "The Node's licence ended", applied: 0 },
        status: {
          ...paired.status!,
          licence: { state: "ended", kind: "pro", licensee: "Jo Rivera", ended_at: SECS - 3 * 86_400 },
        },
      }).api,
    );
    expect(await screen.findByText("Licence ended")).toBeTruthy();
    expect(screen.queryByText("Online")).toBeNull();
    expect(screen.getByText(/Sync and jobs on the Node have stopped/)).toBeTruthy();
    expect(screen.getByText(/nothing was deleted/)).toBeTruthy();
    expect(screen.getByText("dn node licence add <file>")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });

  it("licence: a file that can't be used says why", async () => {
    show(
      fake({
        ...paired,
        status: { ...paired.status!, licence: { state: "unusable", reason: "its signature doesn't match" } },
      }).api,
    );
    expect(await screen.findByText("Licence can't be used")).toBeTruthy();
    expect(screen.getByText(/can't be used: its signature doesn't match/)).toBeTruthy();
  });

  it("an older Node that checks no licence shows no licence row", async () => {
    show(fake(paired).api);
    expect(await screen.findByText("Online")).toBeTruthy();
    expect(screen.queryByText("Licence")).toBeNull();
  });

  it("days left round up to whole days", () => {
    expect(daysLeft(SECS + 86_400 * 9 - 60, NOW)).toBe(9);
    expect(daysLeft(SECS - 10, NOW)).toBe(0);
  });

  it("offline: says since when and that local changes are kept, with Retry", async () => {
    const at = new Date(NOW);
    at.setHours(3, 12);
    const offline: NodeOverview = {
      ...paired,
      online: false,
      status: null,
      devices: [],
      paired: { ...paired.paired!, last_reached_at: at.getTime() },
    };
    show(fake(offline).api);
    expect(await screen.findByText("Offline")).toBeTruthy();
    expect(screen.getByText(/Last reached .*Changes made here are kept/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(screen.getByText("The device list shows when your Node answers.")).toBeTruthy();
  });

  it("a problem (version mismatch) is shown as an error, not as offline", async () => {
    const mismatch: NodeOverview = {
      ...paired,
      online: false,
      status: null,
      devices: [],
      problem: "the other device speaks sync version 2 and this one 1. Update this app to sync",
    };
    show(fake(mismatch).api);
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByText(/Update this app to sync/)).toBeTruthy();
  });

  it("a Node that is gone or removed this computer can be forgotten here, after a confirmation", async () => {
    const gone: NodeOverview = { ...paired, online: false, status: null, devices: [] };
    const f = fake(gone);
    show(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Forget this Node" }));
    const confirm = await screen.findByRole("alertdialog");
    expect(within(confirm).getByText(/still lists this computer/)).toBeTruthy();
    expect(within(confirm).getByText("dn node remove-device")).toBeTruthy();
    const button = within(confirm).getByRole("button", { name: "Forget this Node" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByRole("heading", { name: "Use Almend on your other devices" })).toBeTruthy();
    expect(f.calls).toContainEqual(["forget"]);
  });

  it("after Forget, a note says when some keys may remain in the keychain", async () => {
    const gone: NodeOverview = { ...paired, online: false, status: null, devices: [] };
    const note = "This computer forgot the Node, but some of the keys it kept for it may remain in your system's password store.";
    const f = fake(gone, {
      nodeForget: async () => ({ ...none, problem: note }),
    });
    show(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Forget this Node" }));
    const confirm = await screen.findByRole("alertdialog");
    const button = within(confirm).getByRole("button", { name: "Forget this Node" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByRole("heading", { name: "Use Almend on your other devices" })).toBeTruthy();
    expect(screen.getByText(/may remain in your system's password store/)).toBeTruthy();
  });

  it("an online Node doesn't offer Forget (Unpair removes this computer there too)", async () => {
    show(fake(paired).api);
    await screen.findByText("Online");
    expect(screen.queryByRole("button", { name: "Forget this Node" })).toBeNull();
  });

  it("removing a device asks first, then removes it", async () => {
    const f = fake(paired);
    show(f.api);
    fireEvent.pointerDown(await screen.findByRole("button", { name: `More for ${isolate("Work phone")}` }), { button: 0 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Remove device" }));
    const confirm = await screen.findByRole("alertdialog");
    expect(within(confirm).getByText(`Remove ${isolate("Work phone")}?`)).toBeTruthy();
    expect(within(confirm).getByText(/Its copy of your data stays on it/)).toBeTruthy();
    const button = within(confirm).getByRole("button", { name: "Remove device" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    await waitFor(() => expect(f.calls).toContainEqual(["remove", "p1"]));
    await waitFor(() => expect(screen.queryByText("Work phone")).toBeNull());
    // The row that had focus is gone: focus goes to the card's heading, not to the page.
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Paired devices" })));
  });

  it("a Remove that fails says why inside the dialog, which stays open", async () => {
    const f = fake(paired, {
      nodeRemoveDevice: async () => {
        throw { code: "node_unreachable", message: "Couldn't reach 192.168.1.20:7443." };
      },
    });
    show(f.api);
    fireEvent.pointerDown(await screen.findByRole("button", { name: `More for ${isolate("Work phone")}` }), { button: 0 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Remove device" }));
    const confirm = await screen.findByRole("alertdialog");
    const button = within(confirm).getByRole("button", { name: "Remove device" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    expect(await within(confirm).findByText("Couldn't reach 192.168.1.20:7443.")).toBeTruthy();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    expect(screen.getByText("Work phone")).toBeTruthy();
  });

  it("a device name with direction marks can't reorder the words around it", async () => {
    const evil = "Evil\u202Epot";
    show(
      fake({
        ...paired,
        devices: [...paired.devices, { id: "p2", name: evil, kind: "phone", last_synced_at: NOW, this_device: false }],
      }).api,
    );
    const row = (await screen.findByText(/Evil/)).closest("li")!;
    // In the row the name is in its own isolate, so it can't leak into the badge beside it.
    expect(row.querySelector("bdi")?.textContent).toBe(evil);
    // In a label or a title it is wrapped in direction isolates.
    const more = screen.getByRole("button", { name: `More for ${isolate(evil)}` });
    expect(more.getAttribute("aria-label")).toBe(`More for \u2068${evil}\u2069`);
  });

  it("the Node's card offers to unpair this computer, after a confirmation", async () => {
    const f = fake(paired);
    show(f.api);
    const card = (await screen.findByRole("heading", { name: /Home server/ })).closest("section")!;
    fireEvent.click(within(card).getByRole("button", { name: "Unpair this device" }));
    const confirm = await screen.findByRole("alertdialog");
    expect(within(confirm).getByText("This device stops syncing. Your data stays here.")).toBeTruthy();
    const button = within(confirm).getByRole("button", { name: "Unpair this device" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    expect(await screen.findByRole("heading", { name: "Use Almend on your other devices" })).toBeTruthy();
    expect(f.calls).toContainEqual(["unpair"]);
  });
});

describe("time text", () => {
  it("is short and plain", () => {
    const now = new Date(2026, 10, 26, 12, 0).getTime();
    expect(lastSyncedText(null, now, t)).toBe("Not synced yet");
    expect(lastSyncedText(now - 10_000, now, t)).toBe("Last synced just now");
    expect(lastSyncedText(now - 2 * 60_000, now, t)).toBe("Last synced 2 min ago");
    expect(whenText(new Date(2026, 10, 26, 3, 12).getTime(), now)).toMatch(/03:12|3:12/);
    expect(whenText(new Date(2026, 10, 25, 3, 12).getTime(), now)).toMatch(/25/);
  });
});

describe("sync", () => {
  it("says where sync stands on this device's row", () => {
    const base = paired.sync;
    expect(thisDeviceSyncText({ ...base, state: "syncing" }, NOW, t)).toBe("Syncing now");
    expect(thisDeviceSyncText({ ...base, last_synced_at: NOW - 2 * 60_000 }, NOW, t)).toBe(
      "Up to date · synced 2 min ago",
    );
    expect(thisDeviceSyncText({ ...base, state: "retrying" }, NOW, t)).toBe("Trying again soon");
  });

  it("shows a failure that will be tried again, without a button", async () => {
    const { api } = fake({
      ...paired,
      sync: { ...paired.sync, state: "retrying", failures: 1, error: "Couldn't reach your Node." },
    });
    show(api);
    expect(await screen.findByText("Couldn't reach your Node. Trying again soon.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });

  it("says why sync stopped and starts it again on Sync now", async () => {
    const { api, calls } = fake({
      ...paired,
      sync: {
        ...paired.sync,
        state: "stopped",
        failures: 5,
        error: "Your Node removed this computer. Forget the Node here, then pair again.",
      },
    });
    show(api);
    expect(
      await screen.findByText(
        "Sync stopped: your Node removed this computer. Forget the Node here, then pair again.",
      ),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Sync now" }));
    await waitFor(() => expect(calls).toContainEqual(["sync"]));
    expect(await screen.findByText("Syncing now")).toBeTruthy();
    expect(screen.queryByText(/Sync stopped/)).toBeNull();
  });

  it("names the device to update when this device keeps versions, and offers to remove it", async () => {
    const { api, calls } = fake({
      ...paired,
      sync: {
        ...paired.sync,
        state: "stopped",
        error: "Update Work phone, or remove it, first.",
        held_by: [{ id: "p1", name: "Work phone", removable: true }],
      },
    });
    show(api);
    expect(await screen.findByText("Update Work phone, or remove it, first.")).toBeTruthy();
    expect(screen.getByText("This device keeps message versions, and Work phone can't show them yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove Work phone…" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(`Remove ${isolate("Work phone")}?`)).toBeTruthy();
    const button = within(dialog).getByRole("button", { name: "Remove device" }) as HTMLButtonElement;
    await waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    await waitFor(() => expect(calls).toContainEqual(["remove", "p1"]));
  });

  it("a Node that holds versions back can't be removed: Keep paired, Sync now and Forget this Node", async () => {
    const { api, calls } = fake({
      ...paired,
      sync: { ...paired.sync, state: "stopped", error: "x", held_by: [{ id: "n1", name: "Home server", removable: false }] },
    });
    show(api);
    expect(await screen.findByText("Update Home server, or remove it, first.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove Home server…" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Forget this Node…" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(`Forget ${isolate("Home server")}?`)).toBeTruthy();
    expect(within(dialog).getByText(/The Node keeps its copy of your data/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls.some((c) => c[0] === "forget")).toBe(false);
  });

  it("Keep paired closes the notice without forgetting; sync stays paused, Sync now stays", async () => {
    const { api, calls } = fake({
      ...paired,
      sync: { ...paired.sync, state: "stopped", error: "x", held_by: [{ id: "p1", name: "Work phone", removable: true }] },
    });
    show(api);
    expect(await screen.findByText("Update Work phone, or remove it, first.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep paired" }));
    expect(screen.queryByText("Update Work phone, or remove it, first.")).toBeNull();
    expect(screen.getByText("Sync is paused until Work phone is updated.")).toBeTruthy();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Sync now" })).toBeTruthy();
    expect(calls.some((c) => c[0] === "forget")).toBe(false);
  });

  it("opened from a chat's Remove, asks to remove that device", async () => {
    render(
      <TooltipProvider>
        <ToastProvider>
          <NodeSettings api={fake(paired).api} remove="p1" />
        </ToastProvider>
      </TooltipProvider>,
    );
    expect(within(await screen.findByRole("alertdialog")).getByText(`Remove ${isolate("Work phone")}?`)).toBeTruthy();
  });
});

describe("Settings › Devices: this computer's role", () => {
  it("on the Node, Pair a device opens the pairing and its code; Pair is off while the licence can't be used", async () => {
    const trial = { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: Math.floor(NOW / 1000) + 9 * 86_400 } as const;
    show(
      fake(none, {
        nodeRole: async () => ({ role: "active" as const, licence: trial, network: false }),
        nodePairStart: async () => ({ link: "almend://pair?x", expires_at: Math.floor(NOW / 1000) + 600, qr: ["10", "01"] }),
        nodePairProgress: async () => ({ state: "waiting" as const, expires_at: Math.floor(NOW / 1000) + 600 }),
        nodePairCancel: async () => null,
      } as Partial<Api>).api,
    );
    fireEvent.click(await screen.findByRole("button", { name: t("pair-card-button") }));
    expect(await screen.findByRole("dialog")).toBeTruthy();
    cleanup();
    const ended = { state: "ended", kind: "trial", licensee: "Jo Rivera", ended_at: Math.floor(NOW / 1000) - 86_400 } as const;
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: ended, network: false }) }).api);
    const button = await screen.findByRole("button", { name: t("pair-card-button") });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(t("pair-card-blocked"))).toBeTruthy();
  });
  it("the Network row says off until the Node listens, then on", async () => {
    const trial = { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: Math.floor(NOW / 1000) + 9 * 86_400 } as const;
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: trial, network: false }) }).api);
    expect(await screen.findByText(t("network-off"))).toBeTruthy();
    expect(screen.getByText(t("network-off-help"))).toBeTruthy();
    cleanup();
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: trial, network: true }) }).api);
    expect(await screen.findByText(t("network-on"))).toBeTruthy();
    expect(screen.getByText(t("network-on-help"))).toBeTruthy();
  });

  it("Discard forgets the kept licence and the page goes back to no Node", async () => {
    let kept = true;
    const discard = vi.fn(async () => {
      kept = false;
      return { role: "not_active" as const };
    });
    show(
      fake(none, {
        nodeRole: async () => (kept ? { role: "failed" as const, reason: "x", ends_at: null } : { role: "not_active" as const }),
        nodeRoleDiscard: discard,
      }).api,
    );
    fireEvent.click(await screen.findByRole("button", { name: t("role-discard") }));
    await waitFor(() => expect(screen.queryByRole("button", { name: t("role-discard") })).toBeNull());
    expect(discard).toHaveBeenCalledTimes(1);
  });

  it("a trial with one day left says \"1 day\", not \"1 days\"", async () => {
    const one = { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: Math.floor(NOW / 1000) + 3_600 } as const;
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: one, network: false }) }).api);
    expect(await screen.findByText(t("licence-trial-named", { plan: PLAN_NAME, count: 1, shown: "1" }))).toBeTruthy();
    expect(screen.getByText(/trial, 1 day left$/)).toBeTruthy();
  });

  const trial = { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: Math.floor(NOW / 1000) + 14 * 86_400 } as const;

  it("a computer that is the Node says so, with its licence", async () => {
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: trial, network: false }) }).api);
    expect(await screen.findByRole("heading", { name: /Your Node/ })).toBeTruthy();
    expect(screen.getByText(t("ready-lead"))).toBeTruthy();
    expect(screen.getByText(t("ready-computer", { name: "MacBook Pro" }))).toBeTruthy();
    expect(screen.getByText(t("licence-trial-named", { plan: PLAN_NAME, count: 14, shown: "14" }))).toBeTruthy();
    // Nothing about pairing with another Node: this computer is the Node.
    expect(screen.queryByRole("button", { name: "Pair with a Node on another computer" })).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("says once that a trial has just made this computer the Node", async () => {
    markNodeMade("trial");
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: trial, network: false }) }).api);
    const banner = await screen.findByRole("status");
    expect(banner.textContent).toContain(t("made-title"));
    fireEvent.click(within(banner).getByRole("button", { name: t("made-close") }));
    expect(screen.queryByRole("status")).toBeNull();
    cleanup();
    show(fake(none, { nodeRole: async () => ({ role: "active" as const, licence: trial, network: false }) }).api);
    await screen.findByRole("heading", { name: /Your Node/ });
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("a licence kept for a failed set-up says so, and Try again makes the Node", async () => {
    let role: Awaited<ReturnType<Api["nodeRole"]>> = { role: "failed", reason: "The keychain is locked.", ends_at: Math.floor(NOW / 1000) + 14 * 86_400 };
    let retried = 0;
    show(
      fake(none, {
        nodeRole: async () => role,
        nodeRoleRetry: async () => {
          retried += 1;
          role = { role: "active", licence: trial, network: false };
          return role;
        },
      }).api,
    );
    expect(await screen.findByText(t("failed-title"))).toBeTruthy();
    expect(screen.queryByText("The keychain is locked.")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("failed-details") }));
    expect(screen.getByText("The keychain is locked.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t("role-retry") }));
    await waitFor(() => expect(screen.getByText(t("ready-lead"))).toBeTruthy());
    expect(retried).toBe(1);
  });

  it("a Try again that fails says why and keeps the warning", async () => {
    show(
      fake(none, {
        nodeRole: async () => ({ role: "failed" as const, reason: "The keychain is locked.", ends_at: null }),
        nodeRoleRetry: async () => Promise.reject({ code: "node_licence", message: "Still locked." }),
      }).api,
    );
    fireEvent.click(await screen.findByRole("button", { name: t("role-retry") }));
    expect(await screen.findByText(t("role-retry-failed", { reason: "Still locked." }))).toBeTruthy();
    expect(screen.getByText(t("failed-title"))).toBeTruthy();
  });

  it("a role that can't be read says so and nothing else about this computer", async () => {
    let n = 0;
    show(
      fake(none, {
        nodeRole: async () => {
          n += 1;
          if (n === 1) throw { code: "node_role", message: "The keychain wouldn't open." };
          return { role: "not_active" as const };
        },
      }).api,
    );
    expect(await screen.findByText(t("role-error-title"))).toBeTruthy();
    expect(screen.getByText(/The keychain wouldn't open\./)).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "This computer" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("role-retry") }));
    expect(await screen.findByRole("heading", { name: "Use Almend on your other devices" })).toBeTruthy();
  });

  it("a build without the Node says what a paid plan would add, in neutral words, and offers no pairing", async () => {
    show(
      fake(none, {
        nodeOverview: async () => Promise.reject({ code: "not_in_this_build", message: "x" }),
      }).api,
    );
    expect(await screen.findByRole("heading", { name: "Use Almend on your other devices" })).toBeTruthy();
    expect(screen.getByText(t("free-lead-neutral"))).toBeTruthy();
    expect(screen.getByRole("button", { name: t("free-button-neutral") })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Pair with a Node on another computer" })).toBeNull();
    expect(document.body.textContent).not.toContain(PLAN_NAME);
  });

  it("See what the plan includes goes to Settings › Plan in a build that has it, else to the website", async () => {
    let went = 0;
    const f = fake(none);
    const { unmount } = render(
      <TooltipProvider>
        <ToastProvider>
          <NodeSettings api={f.api} onOpenPlan={() => (went += 1)} />
        </ToastProvider>
      </TooltipProvider>,
    );
    fireEvent.click(await screen.findByRole("button", { name: t("free-button", { plan: PLAN_NAME }) }));
    expect(went).toBe(1);
    unmount();
    const opened: string[] = [];
    show(fake(none, { openTrustedLink: async (u: string) => (opened.push(u), true) }).api);
    fireEvent.click(await screen.findByRole("button", { name: t("free-button", { plan: PLAN_NAME }) }));
    expect(opened).toEqual([PLAN_URL]);
  });
});
