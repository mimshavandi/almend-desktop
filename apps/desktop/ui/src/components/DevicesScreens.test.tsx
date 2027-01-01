import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type {
  BehindDevice,
  ConnectEntryView,
  JoinStarted,
  NodeAddonRow,
  NodeAddons,
  NodeLicence,
  NodeOverview,
  PairOffer,
  PairProgress,
} from "../ipc/types";
import { NodeAddonsCard } from "./NodeAddons";
import { ConnectOnNode, type NodeState } from "./ConnectOnNode";
import { NodeSettings } from "./NodeSettings";
import { PairDeviceDialog } from "./PairDeviceDialog";
import { TooltipProvider } from "./primitives";
import { PLAN_NAME, PLAN_SHORT } from "../plan";
import { markNodeMade, type HowNodeMade } from "../nodeMade";
import { ToastProvider } from "./toast";

// What the Devices screens say in each state, pinned as it reads today: the words a person
// reads, the names a screen reader speaks (aria-label, title, placeholder), and the notices.
// Written before the text moved into a catalogue, so the move is checked by tests that were
// run on the old code. A time of day is written as <time>: it follows the computer's clock.

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

// Dates are read as the machine's own at 12:00 on 2026-12-31, so "today" is the same everywhere.
const NOW = new Date(2026, 11, 31, 12, 0, 0).getTime();
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
});

/** What each state of a group said, kept to be pinned together once the group has run. */
const seen: Record<"licence" | "sync" | "node", Record<string, string>> = { licence: {}, sync: {}, node: {} };

/**
 * Everything a person reads or hears on the page: for each element, the text it holds directly
 * (adjacent pieces read as one run), then what its children hold, and the names given to
 * controls. How a sentence is cut into pieces in the code doesn't change what is pinned.
 */
function shown(root: Element = document.body): string {
  const lines: string[] = [];
  const walk = (el: Element) => {
    for (const a of ["aria-label", "title", "placeholder"]) {
      const v = el.getAttribute(a);
      if (v !== null && v !== "") lines.push(`[${a}] ${v}`);
    }
    const own = [...el.childNodes]
      .filter((n) => n.nodeType === 3)
      .map((n) => n.textContent ?? "")
      .join("")
      .replace(/\s+/g, " ")
      .trim();
    if (own !== "") lines.push(own);
    for (const n of el.children) walk(n);
  };
  walk(root);
  return lines
    .join("\n")
    .replaceAll(PLAN_NAME, "<plan>")
    // The short name, but not in the fixture computer's own name.
    .replace(new RegExp(`(?<!MacBook )\\b${PLAN_SHORT}\\b`, "g"), "<plan-short>")
    .replace(/\b\d{1,2}:\d{2}(?:\s?[AP]M)?/gi, "<time>");
}

const wrap = (ui: React.ReactElement) =>
  render(
    <TooltipProvider>
      <ToastProvider>{ui}</ToastProvider>
    </TooltipProvider>,
  );

// ─── The page ────────────────────────────────────────────────────────────────────────────────

const none: NodeOverview = {
  paired: null,
  this_computer: "MacBook Pro",
  online: false,
  status: null,
  devices: [],
  problem: null,
  sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 },
};
const valid: NodeLicence = { state: "valid", kind: "pro", licensee: "Jo Rivera", expires_at: new Date(2027, 11, 31, 12).getTime() / 1000 };
const paired: NodeOverview = {
  this_computer: "MacBook Pro",
  paired: { name: "Home server", address: "home-server.local:7443", paired_at: NOW, last_reached_at: NOW },
  online: true,
  status: {
    name: "Home server",
    version: "1.4.0",
    secret_store: "systemd_credential",
    secret_store_label: "Encrypted file, key from a systemd credential",
    protected_at_rest: true,
    devices: 3,
    reachable_from_outside: false,
    licence: valid,
  },
  devices: [
    { id: "n1", name: "Home server", kind: "node", last_synced_at: NOW, this_device: false },
    { id: "d1", name: "MacBook Pro", kind: "desktop", last_synced_at: NOW, this_device: true },
    { id: "p1", name: "Work phone", kind: "phone", last_synced_at: NOW - 5 * 60_000, this_device: false },
    { id: "d2", name: "Studio Mac", kind: "desktop", last_synced_at: null, this_device: false },
  ],
  problem: null,
  sync: { state: "up_to_date", last_synced_at: NOW - 2 * 60_000, failures: 0, error: null, applied: 0 },
};
const withLicence = (licence: NodeLicence | undefined): NodeOverview => ({
  ...paired,
  status: { ...paired.status!, ...(licence === undefined ? {} : { licence }) },
});
const days = (n: number) => Math.floor((NOW + n * 86_400_000 - 3_600_000) / 1000);
const held: BehindDevice = { id: "d2", name: "Studio Mac", removable: true } as unknown as BehindDevice;

function devices(view: NodeOverview | Error, over: Partial<Record<keyof Api, unknown>> = {}) {
  const api = {
    nodeRole: async () => ({ role: "not_active" as const }),
    nodeOverview: async () => {
      if (view instanceof Error) throw { code: "x", message: view.message };
      return view;
    },
    nodeJoinBegin: async (): Promise<JoinStarted> => ({ numbers: ["4821", "0937", "5512"], address: "home-server.local:7443" }),
    nodeJoinWait: () => new Promise<NodeOverview>(() => {}),
    nodeJoinCancel: async () => null,
    nodeRemoveDevice: async () => paired,
    nodeUnpair: async () => none,
    nodeForget: async () => none,
    nodeSyncNow: async () => paired,
    nodePairStart: async () => ({ link: "almend://pair?x", expires_at: Math.floor(NOW / 1000) + 600, qr: ["10", "01"] }),
    nodePairProgress: async () => ({ state: "waiting", expires_at: 0 }) as PairProgress,
    nodePairCancel: async () => null,
    openLink: async () => true,
    ...over,
  } as unknown as Api;
  return wrap(<NodeSettings api={api} />);
}

/** Renders the page and waits for it to settle (the overview has been read). */
async function page(view: NodeOverview | Error, over: Partial<Record<keyof Api, unknown>> = {}) {
  devices(view, over);
  await waitFor(() => expect(screen.queryByLabelText("Devices")).toBeNull());
}

describe("Settings › Devices: the page in each state", () => {
  it("while loading", () => {
    devices(none);
    expect(shown()).toMatchInlineSnapshot(`
      "[aria-label] Devices
      [aria-label] Notifications (F8)"
    `);
  });

  it("when the overview can't be read", async () => {
    await page(new Error("The Node's folder is locked."));
    expect(shown()).toMatchInlineSnapshot(`
      "The Node's folder is locked.
      Retry
      [aria-label] Notifications (F8)"
    `);
  });

  it("no Node paired", async () => {
    await page(none);
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      Not paired with other devices
      Use Almend on your other devices
      With <plan>, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.
      Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.
      See what <plan> includes
      Have a Node on another computer?
      Pair this computer with it instead. You need that Node's pairing code.
      Pair with a Node on another computer
      [aria-label] Notifications (F8)"
    `);
  });

  it("no Node paired, with a warning from the last attempt", async () => {
    await page({ ...none, problem: "The last Node was forgotten, but some keys may remain." });
    expect(shown()).toMatchInlineSnapshot(`
      "The last Node was forgotten, but some keys may remain.
      This computer
      MacBook Pro
      Not paired with other devices
      Use Almend on your other devices
      With <plan>, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.
      Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.
      See what <plan> includes
      Have a Node on another computer?
      Pair this computer with it instead. You need that Node's pairing code.
      Pair with a Node on another computer
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node online, with every device", async () => {
    await page(paired);
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node online that nobody else is paired with", async () => {
    await page({ ...paired, devices: paired.devices.filter((d) => d.kind === "node" || d.this_device) });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      No other devices paired yet. Choose Pair a device to add a phone or another computer.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node reachable from outside, with an unprotected secret store", async () => {
    await page({ ...paired, status: { ...paired.status!, reachable_from_outside: true, protected_at_rest: false } });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Reachable from outside your network
      Anyone who can reach its port can try to connect. Only paired devices get in.
      Secrets kept in
      Encrypted file, key from a systemd credential
      Unprotected
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("an older Node that reports no licence, version or reachability", async () => {
    const { licence: _l, reachable_from_outside: _r, ...old } = paired.status!;
    await page({ ...paired, status: old });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Reached through
      home-server.local:7443
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it.each<[string, NodeLicence]>([
    ["a licence with no end", { state: "valid", kind: "pro", licensee: "Jo Rivera", expires_at: null }],
    ["a founding licence", { state: "valid", kind: "founding", licensee: "Jo Rivera", expires_at: days(400) }],
    ["an alpha licence", { state: "valid", kind: "alpha", licensee: "Jo Rivera", expires_at: null }],
    ["a trial with 9 days left", { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: days(9) }],
    ["a trial with 3 days left", { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: days(3) }],
    ["a trial with 2 days left", { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: days(2) }],
    ["a trial ending today", { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: days(0) }],
    ["a trial with no end", { state: "valid", kind: "trial", licensee: "Jo Rivera", expires_at: null }],
    ["an ended licence", { state: "ended", kind: "pro", licensee: "Jo Rivera", ended_at: days(-5) }],
    ["an ended trial", { state: "ended", kind: "trial", licensee: "Jo Rivera", ended_at: days(-5) }],
    ["no licence", { state: "missing" }],
    ["a licence that can't be used", { state: "unusable", reason: "its signature doesn't match" }],
  ])("licence: %s", async (name, licence) => {
    await page(withLicence(licence));
    seen.licence![name] = shown();
    expect(seen.licence![name]).not.toBe("");
  });

  it("licence: every state, as written", () => {
    expect(seen.licence).toMatchInlineSnapshot(`
      {
        "a founding licence": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Founding licence until 4 Feb 2028
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a licence that can't be used": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Licence can't be used
      Your Node's licence can't be used: its signature doesn't match. Sync and jobs on the Node have stopped. Nothing was deleted.
      To add a new licence, run on the Node.
      dn node licence add <file>
      See licences
      Version
      1.4.0
      Licence
      Can't be used
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Pairing is off while the Node's licence can't be used.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a licence with no end": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a trial ending today": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Trial ends today
      Ends 31 Dec. Get a licence to keep the Node running after that.
      See licences
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a trial with 2 days left": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Trial ends in 2 days
      Ends 2 Jan. Get a licence to keep the Node running after that.
      See licences
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a trial with 3 days left": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Trial ends in 3 days
      Ends 3 Jan. Get a licence to keep the Node running after that.
      See licences
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a trial with 9 days left": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Trial, 9 days left
      Ends 9 Jan. Get a licence to keep the Node running after that.
      See licences
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "a trial with no end": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Trial licence
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "an alpha licence": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      Alpha licence
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "an ended licence": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Licence ended
      Your Node's licence ended on 26 Dec 2026. Sync and jobs on the Node have stopped. Everything stays on the Node and on your devices, and nothing was deleted.
      To add a new licence, run on the Node.
      dn node licence add <file>
      See licences
      Version
      1.4.0
      Licence
      <plan> licence, ended 26 Dec 2026
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Pairing is off while the Node's licence can't be used.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "an ended trial": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Licence ended
      Your Node's licence ended on 26 Dec 2026. Sync and jobs on the Node have stopped. Everything stays on the Node and on your devices, and nothing was deleted.
      To add a new licence, run on the Node.
      dn node licence add <file>
      See licences
      Version
      1.4.0
      Licence
      Trial licence, ended 26 Dec 2026
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Pairing is off while the Node's licence can't be used.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "no licence": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Licence can't be used
      Your Node has no licence. Sync and jobs on the Node have stopped. Nothing was deleted.
      To add a new licence, run on the Node.
      dn node licence add <file>
      See licences
      Version
      1.4.0
      Licence
      None
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Pairing is off while the Node's licence can't be used.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
      }
    `);
  });

  it("a Node offline that was reached before", async () => {
    await page({ ...paired, online: false, status: null, devices: [] });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Offline
      Your Node isn't answering. Last reached <time>. Changes made here are kept and sync when it's back.
      Retry
      Reached through
      home-server.local:7443
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Forget this Node
      Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps listing this computer until you remove it there.
      Paired devices
      The device list shows when your Node answers.
      Pair a new device
      Pairing needs your Node to answer.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node offline that was never reached", async () => {
    await page({ ...paired, online: false, status: null, devices: [], paired: { ...paired.paired!, last_reached_at: null } });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Offline
      Your Node isn't answering. Changes made here are kept and sync when it's back.
      Retry
      Reached through
      home-server.local:7443
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Forget this Node
      Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps listing this computer until you remove it there.
      Paired devices
      The device list shows when your Node answers.
      Pair a new device
      Pairing needs your Node to answer.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node offline, and this computer not in its list", async () => {
    await page({ ...paired, online: true, devices: paired.devices.filter((d) => !d.this_device) });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node with a problem", async () => {
    await page({ ...paired, online: false, status: null, devices: [], problem: "Your Node is too new for this app. Update the app." });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced 2 min ago
      Home server
      Offline
      Your Node is too new for this app. Update the app.
      Retry
      Reached through
      home-server.local:7443
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Forget this Node
      Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps listing this computer until you remove it there.
      Paired devices
      The device list shows when your Node answers.
      Pair a new device
      Pairing needs your Node to answer.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("a record that can't be read", async () => {
    await page({ ...paired, online: false, status: null, devices: [], paired: { ...paired.paired!, address: "" } });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with a Node
      Home server
      Offline
      Your Node isn't answering. Last reached <time>. Changes made here are kept and sync when it's back.
      Retry
      Reached through
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Forget this Node
      Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps listing this computer until you remove it there.
      [aria-label] Notifications (F8)"
    `);
  });

  it.each<[string, NodeOverview["sync"]]>([
    ["syncing", { ...paired.sync, state: "syncing" }],
    ["off, never synced", { ...paired.sync, state: "off", last_synced_at: null }],
    ["off, synced a while ago", { ...paired.sync, state: "off", last_synced_at: NOW - 3 * 3_600_000 }],
    ["up to date, just now", { ...paired.sync, last_synced_at: NOW - 5_000 }],
    ["retrying", { ...paired.sync, state: "retrying", failures: 1, error: "Couldn't reach your Node." }],
    ["retrying with no reason", { ...paired.sync, state: "retrying", failures: 1, error: null }],
    ["stopped with a reason", { ...paired.sync, state: "stopped", failures: 5, error: "Your Node removed this computer." }],
    ["stopped with no reason", { ...paired.sync, state: "stopped", failures: 5, error: null }],
    ["stopped, held by a device that can be removed", { ...paired.sync, state: "stopped", failures: 5, error: null, held_by: [held] }],
    ["stopped, held by a device that can't be removed", { ...paired.sync, state: "stopped", failures: 5, error: null, held_by: [{ ...held, removable: false } as BehindDevice] }],
  ])("sync: %s", async (name, sync) => {
    await page({ ...paired, sync });
    seen.sync![name] = shown();
    expect(seen.sync![name]).not.toBe("");
  });

  it("sync: every state, as written", () => {
    expect(seen.sync).toMatchInlineSnapshot(`
      {
        "off, never synced": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Not synced yet
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "off, synced a while ago": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Last synced <time>
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "retrying": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Trying again soon
      Home server
      Online
      Couldn't reach your Node. Trying again soon.
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "retrying with no reason": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Trying again soon
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "stopped with a reason": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Sync stopped
      Home server
      Online
      Sync stopped: your Node removed this computer.
      Sync now
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "stopped with no reason": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Sync stopped
      Home server
      Online
      Sync stopped.
      Sync now
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "stopped, held by a device that can be removed": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Sync stopped
      Home server
      Online
      Update Studio Mac, or remove it, first.
      This device keeps message versions, and Studio Mac can't show them yet.
      Keep paired
      Remove Studio Mac…
      Sync now
      Forget this Node…
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "stopped, held by a device that can't be removed": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Sync stopped
      Home server
      Online
      Update Studio Mac, or remove it, first.
      This device keeps message versions, and Studio Mac can't show them yet.
      Keep paired
      Sync now
      Forget this Node…
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "syncing": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Syncing now
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
        "up to date, just now": "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Up to date · synced just now
      Home server
      Online
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)",
      }
    `);
  });

  it("sync held back, after Keep paired", async () => {
    await page({ ...paired, sync: { ...paired.sync, state: "stopped", failures: 5, error: null, held_by: [held] } });
    fireEvent.click(screen.getByRole("button", { name: "Keep paired" }));
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      MacBook Pro
      This computer is paired with ⁨Home server⁩
      Sync stopped
      Home server
      Online
      Sync is paused until Studio Mac is updated.
      Sync now
      Version
      1.4.0
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Reached through
      home-server.local:7443
      Who can connect
      Devices on its network
      Secrets kept in
      Encrypted file, key from a systemd credential
      Relay
      None. Devices sync only when they reach the Node directly.
      Phone wake-ups
      Off
      Unpair this device
      Paired devices
      Work phone
      Phone
      Last synced 5 min ago
      [aria-label] More for ⁨Work phone⁩
      Studio Mac
      Desktop
      Not synced yet
      [aria-label] More for ⁨Studio Mac⁩
      Lost or broken computer?
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      Or run on the Node and open its link on the device.
      dn node pair
      [aria-label] Notifications (F8)"
    `);
  });

  it("pairing is off while the licence can't be used", async () => {
    await page(withLicence({ state: "missing" }));
    expect(screen.getByText("Pairing is off while the Node's licence can't be used.")).toBeTruthy();
  });
});

describe("Settings › Devices: notices and what a failed answer says", () => {
  it("the notice after a device is removed, and when removing fails", async () => {
    await page(paired, { nodeRemoveDevice: async () => Promise.reject({ code: "x", message: "The Node is busy." }) });
    const open = async () => {
      fireEvent.pointerDown(screen.getAllByRole("button", { name: /^More for / })[0]!, { button: 0 });
      fireEvent.click(await screen.findByRole("menuitem", { name: "Remove device" }));
      const dialog = await screen.findByRole("alertdialog");
      const go = within(dialog).getByRole("button", { name: "Remove device" }) as HTMLButtonElement;
      await waitFor(() => expect(go.disabled).toBe(false));
      fireEvent.click(go);
    };
    await open();
    await screen.findByText("The Node is busy.");
    expect(shown(screen.getByRole("alertdialog"))).toMatchInlineSnapshot(`
      "Remove ⁨Work phone⁩?
      It won't be able to connect or sync again. Its copy of your data stays on it, because it may be offline or lost. If you have it, use Delete all on it first.
      The Node is busy.
      Cancel
      Remove device"
    `);
  });

  it("the notice after a device is removed", async () => {
    await page(paired);
    fireEvent.pointerDown(screen.getAllByRole("button", { name: /^More for / })[0]!, { button: 0 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Remove device" }));
    const dialog = await screen.findByRole("alertdialog");
    const go = within(dialog).getByRole("button", { name: "Remove device" }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    fireEvent.click(go);
    expect(await screen.findByText(/removed\. It can't connect or sync again\./)).toBeTruthy();
    expect(shown(screen.getByRole("status", { name: "" }).closest("ol") ?? document.body)).toContain("It can't connect or sync again.");
  });

  it("the notice after this computer is unpaired", async () => {
    await page(paired);
    const card = screen.getByRole("heading", { name: /Home server/ }).closest("section")!;
    fireEvent.click(within(card).getByRole("button", { name: "Unpair this device" }));
    const dialog = await screen.findByRole("alertdialog");
    const go = within(dialog).getByRole("button", { name: "Unpair this device" }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    fireEvent.click(go);
    expect(await screen.findByText("This computer is unpaired. Your data stays here.")).toBeTruthy();
  });

  it("the notice after the Node is forgotten", async () => {
    await page({ ...paired, online: false, status: null, devices: [] });
    fireEvent.click(screen.getByRole("button", { name: "Forget this Node" }));
    const dialog = await screen.findByRole("alertdialog");
    const go = within(dialog).getByRole("button", { name: "Forget this Node" }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    fireEvent.click(go);
    expect(await screen.findByText("This computer forgot the Node. Your data stays here.")).toBeTruthy();
  });

  it("a page that can't be opened says so", async () => {
    await page(withLicence({ state: "missing" }), { openTrustedLink: async () => Promise.reject({ code: "x", message: "No browser." }) });
    fireEvent.click(screen.getByRole("button", { name: "See licences" }));
    expect(await screen.findByText("Couldn't open the page. No browser.")).toBeTruthy();
    cleanup();
    await page(paired, { openLink: async () => Promise.reject({ code: "x", message: "No browser." }) });
    fireEvent.click(screen.getByRole("button", { name: "Lost or broken computer?" }));
    expect(await screen.findByText("Couldn't open the page. No browser.")).toBeTruthy();
  });

  it("pairing with a Node that works says who it paired with", async () => {
    let release: (v: NodeOverview) => void = () => {};
    devices(none, {
      nodeJoinWait: () =>
        new Promise<NodeOverview>((resolve) => {
          release = resolve;
        }),
    });
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), { target: { value: "almend://pair?x" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    await within(dialog).findByTestId("check-numbers");
    expect(shown(dialog)).toMatchInlineSnapshot(`
      "Check the numbers
      [aria-label] Close
      [aria-label] 4821, 0937, 5512
      4821 0937 5512
      Your Node shows the same numbers. If they match, confirm on the Node. If not, stop: someone may be between this device and your Node.
      Waiting for you to confirm on the Node…
      Cancel
      They don't match"
    `);
    await act(async () => release(paired));
    expect(await screen.findByText("Paired with Home server.")).toBeTruthy();
  });

  it("a pairing dialog that is connecting says so", async () => {
    devices(none, { nodeJoinBegin: () => new Promise<JoinStarted>(() => {}) });
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), { target: { value: "almend://pair?x" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    await within(dialog).findByText("Connecting…");
    expect(shown(dialog)).toMatchInlineSnapshot(`
      "Pair a Node
      [aria-label] Close
      A Node is Almend running on a machine you own, such as a home PC, a Mac mini or a server. It runs your jobs while this app is closed. It keeps your chats, keys and memory on that machine, unencrypted, so it can work while this app is closed. Only pair one you control.
      Pairing link
      [placeholder] almend://pair?…
      On the Node, run . It shows a link that works for 10 minutes.
      dn node pair
      Connecting…
      Cancel
      Connect"
    `);
  });

  it("a link that can't be used shows the reason in the dialog", async () => {
    devices(none, { nodeJoinBegin: async () => Promise.reject({ code: "x", message: "That link has expired." }) });
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const dialog = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(dialog).getByLabelText("Pairing link"), { target: { value: "almend://pair?x" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    await within(dialog).findByText("That link has expired.");
    expect(shown(dialog)).toMatchInlineSnapshot(`
      "Pair a Node
      [aria-label] Close
      A Node is Almend running on a machine you own, such as a home PC, a Mac mini or a server. It runs your jobs while this app is closed. It keeps your chats, keys and memory on that machine, unencrypted, so it can work while this app is closed. Only pair one you control.
      Pairing link
      [placeholder] almend://pair?…
      On the Node, run . It shows a link that works for 10 minutes.
      dn node pair
      That link has expired.
      Cancel
      Connect"
    `);
  });
});

describe("Settings › Devices › Pair a device: what changes while a code is open", () => {
  const offer = (): PairOffer => ({ link: "almend://pair?v=2&s=SECRET", expires_at: Math.floor(NOW / 1000) + 600, qr: ["1010", "0101"] });
  function pair(over: Partial<Record<keyof Api, unknown>> = {}) {
    const api = {
      nodePairStart: async () => offer(),
      nodePairProgress: async () => ({ state: "waiting", expires_at: 0 }) as PairProgress,
      nodePairAnswer: async () => ({ state: "paired", name: "Work phone" }),
      nodePairCancel: async () => null,
      ...over,
    } as unknown as Api;
    wrap(<PairDeviceDialog api={api} open onOpenChange={() => {}} onPaired={() => {}} />);
  }

  it("Can't scan? Show the link: the link is shown, with no copy button", async () => {
    pair();
    await screen.findByRole("img");
    fireEvent.click(screen.getByRole("button", { name: "Can't scan? Show the link" }));
    expect(shown(screen.getByTestId("pair-device-dialog"))).toMatchInlineSnapshot(`
      "Pair a device
      [aria-label] Close
      Choose a device
      Phone
      Computer
      [aria-label] Pairing code for your phone; the link is available under Can't scan?
      Open Almend on your phone, choose Pair a Node, and scan this code.
      The code works once and expires in 10 minutes. <time> left.
      almend://pair?v=2&s=SECRET
      Waiting for your device to connect…
      Cancel"
    `);
  });

  it("Copy link says the link was copied, or that it couldn't be", async () => {
    pair();
    await screen.findByRole("img");
    fireEvent.click(screen.getByLabelText("Computer"));
    Object.assign(navigator, { clipboard: { writeText: async () => undefined } });
    fireEvent.click(screen.getByRole("button", { name: "Copy link" }));
    expect(await screen.findByText("Link copied.")).toBeTruthy();
    Object.assign(navigator, { clipboard: { writeText: async () => Promise.reject(new Error("Not allowed.")) } });
    fireEvent.click(screen.getByRole("button", { name: "Copy link" }));
    expect(await screen.findByText("Couldn't copy the link. Not allowed.")).toBeTruthy();
  });

  it("a code that was added by a device that finished first says so", async () => {
    pair({ nodePairProgress: async () => ({ state: "paired", name: "Work phone" }) });
    // The dialog closes itself on "paired"; the answer that arrives first is announced instead.
    await screen.findByRole("img");
  });

  it("a code announces one minute left, and its end", async () => {
    vi.useRealTimers();
    const nearEnd = (secs: number) => ({ ...offer(), expires_at: Math.floor(Date.now() / 1000) + secs });
    pair({ nodePairStart: async () => nearEnd(60.5) });
    await screen.findByRole("img");
    expect(await screen.findByText("One minute left on this code.", {}, { timeout: 3000 })).toBeTruthy();
    cleanup();
    pair({ nodePairStart: async () => nearEnd(1.5) });
    await screen.findByRole("img");
    expect((await screen.findAllByText("This code expired.", {}, { timeout: 4000 })).length).toBe(2);
  });
});

// ─── Add-ons on the Node ─────────────────────────────────────────────────────────────────────

const row = (over: Partial<NodeAddonRow> = {}): NodeAddonRow =>
  ({
    id: "notes",
    name: "Notes",
    version: "1.2.0",
    state: "running",
    reason: null,
    needs_consent: false,
    has_jobs: true,
    allowed_from: null,
    consent: { id: "notes", name: "Notes", version: "1.2.0", first: true, permissions: [] },
    shown: { manifest_sha256: "m", version: "1.2.0", requests: [] },
    kept: [],
    ...over,
  }) as unknown as NodeAddonRow;

function addons(value: NodeAddons | { code: string; message: string }, over: Partial<Record<keyof Api, unknown>> = {}) {
  const api = {
    nodeAddons: async () => {
      if ("code" in value) throw value;
      return value;
    },
    nodeAddonsSetPaused: async (v: boolean) => v,
    nodeAddonConsent: async () => null,
    listProjects: async () => [],
    ...over,
  } as unknown as Api;
  wrap(<NodeAddonsCard api={api} />);
}

describe("Add-ons on the Node: each state", () => {
  it("loading", () => {
    addons({ node: "Home server", jobs_paused: false, addons: [row()] });
    expect(shown()).toMatchInlineSnapshot(`
      "On Your Node
      Add-ons that run on Your Node, also while this computer is off. What you allow here is signed by this computer and checked on Your Node.
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node that reports its add-ons, with a note about its services", async () => {
    addons({
      node: "Home server",
      jobs_paused: true,
      services_unavailable: "Home server's services couldn't be read.",
      addons: [
        row({ allowed_from: { device: "MacBook Pro", at: new Date(2026, 11, 2, 12).getTime() / 1000, removed: true } as never }),
        row({ id: "mail", name: "Mail", needs_consent: true, has_jobs: false }),
      ],
    });
    await screen.findByTestId("node-addons");
    await screen.findByTestId("node-addon-row-notes");
    expect(shown()).toMatchInlineSnapshot(`
      "On Home server
      Add-ons that run on Home server, also while this computer is off. What you allow here is signed by this computer and checked on Home server.
      Home server's services couldn't be read.
      Pause all background jobs
      Stops every job on Home server until you turn it back on.
      [aria-label] Pause all background jobs on Home server
      Notes
      Allowed from MacBook Pro, which was removed. This no longer counts.
      [aria-label] Open Notes on Home server
      Open
      Mail
      Needs your OK
      Version 1.2.0
      [aria-label] Review Mail on Home server
      Review
      [aria-label] Notifications (F8)"
    `);
  });

  it("a Node that can't be reached through the relay shows the relay's own sentence", async () => {
    addons({ code: "node_relay", message: "The relay didn't answer." });
    await screen.findByText("The relay didn't answer.");
    expect(shown()).toMatchInlineSnapshot(`
      "On Your Node
      Add-ons that run on Your Node, also while this computer is off. What you allow here is signed by this computer and checked on Your Node.
      The relay didn't answer.
      Retry
      [aria-label] Notifications (F8)"
    `);
  });

  it("an older Node that can't report add-ons shows nothing at all", async () => {
    addons({ code: "node_addons_unavailable", message: "x" });
    await waitFor(() => expect(screen.queryByTestId("node-addons")).toBeNull());
    expect(shown()).toMatchInlineSnapshot(`"[aria-label] Notifications (F8)"`);
  });

  it("Pause all background jobs: the switch says what it did, and when it couldn't", async () => {
    addons({ node: "Home server", jobs_paused: false, addons: [row()] });
    const toggle = await screen.findByRole("switch", { name: "Pause all background jobs on Home server" });
    fireEvent.click(toggle);
    await waitFor(() => expect(screen.getByText("Background jobs on Home server paused")).toBeTruthy());
    fireEvent.click(toggle);
    await waitFor(() => expect(screen.getByText("Background jobs on Home server resumed")).toBeTruthy());
    cleanup();
    addons(
      { node: "Home server", jobs_paused: false, addons: [row()] },
      { nodeAddonsSetPaused: async () => Promise.reject({ code: "x", message: "The Node didn't answer." }) },
    );
    fireEvent.click(await screen.findByRole("switch", { name: "Pause all background jobs on Home server" }));
    expect(await screen.findByText("The Node didn't answer.")).toBeTruthy();
  });

  it("reviewing an add-on and answering says it was saved", async () => {
    addons({ node: "Home server", jobs_paused: false, addons: [row({ needs_consent: true })] });
    fireEvent.click(await screen.findByRole("button", { name: "Review Notes on Home server" }));
    fireEvent.click(await screen.findByRole("button", { name: "Allow on Home server" }));
    expect(await screen.findByText("Notes on Home server saved")).toBeTruthy();
  });
});

// ─── A service on the Node ───────────────────────────────────────────────────────────────────

const entry: ConnectEntryView = {
  id: "northwind",
  service: "Northwind Issues",
  vendor: "Northwind",
  summary: "Read and create issues and comments",
  url: "https://mcp.northwind.example/mcp",
  scopes: [],
  terms_url: "https://northwind.example/terms",
  data: "Goes between Northwind and this app.",
  review_date: "2026-11-26",
  review_source: "https://northwind.example/docs/mcp",
  reviewed: true,
  offered: true,
  sign_in: "oauth",
  own_app_ready: false,
  server_id: null,
  node_ok: true,
};

function onNode(node: NodeState, over: Partial<ConnectEntryView> = {}, api: Partial<Record<keyof Api, unknown>> = {}) {
  const a = {
    nodeConnectAdd: async () => ({ warning: null }),
    nodeConnectSignin: async () => null,
    nodeConnectCancelSignin: async () => null,
    nodeConnectRemove: async () => ({ warning: null }),
    ...api,
  } as unknown as Api;
  render(<ConnectOnNode api={a} entry={{ ...entry, ...over }} node={node as never} reload={async () => {}} />);
  return screen.getByTestId("connect-node");
}

describe("A service on the Node: each state", () => {
  it.each<[string, NodeState, Partial<ConnectEntryView>]>([
    ["not on the Node", { kind: "ok", node: "Home server", servers: [] }, {}],
    ["on the Node, needing sign-in", { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: false }] }, {}],
    ["on the Node, signed in", { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: true }] }, {}],
    ["the Node offline", { kind: "offline", node: "your Node" }, {}],
    ["the Node offline, with the service on it", { kind: "offline", node: "your Node" }, { server_id: "x" }],
    ["a service that can't be sent to a Node", { kind: "ok", node: "Home server", servers: [] }, { node_ok: false }],
    ["a service that needs sign-in but isn't offered any more", { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: false }] }, { node_ok: false, reviewed: true }],
    ["a service no longer reviewed, still on the Node", { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: true }] }, { reviewed: false }],
  ])("%s", (name, node, over) => {
    onNode(node, over);
    seen.node![name] = shown();
    expect(seen.node![name]).not.toBe("");
  });

  it("every state, as written", () => {
    expect(seen.node).toMatchInlineSnapshot(`
      {
        "a service no longer reviewed, still on the Node": "On Home server
      On Home server
      [aria-label] Remove Northwind Issues from Home server
      Remove from Home server",
        "a service that can't be sent to a Node": "Not on a Node yet: its content can't be kept off the Node's disk.",
        "a service that needs sign-in but isn't offered any more": "On Home server
      Needs sign-in on Home server
      [aria-label] Remove Northwind Issues from Home server
      Remove from Home server",
        "not on the Node": "On Home server
      Not on Home server.
      [aria-label] Add Northwind Issues to Home server
      Add to Home server",
        "on the Node, needing sign-in": "On Home server
      Needs sign-in on Home server
      [aria-label] Sign in to Northwind Issues on Home server
      Sign in on Home server
      [aria-label] Remove Northwind Issues from Home server
      Remove from Home server",
        "on the Node, signed in": "On Home server
      On Home server
      [aria-label] Remove Northwind Issues from Home server
      Remove from Home server",
        "the Node offline": "On your Node
      your Node is offline. Changes here need it online.
      [aria-label] Add Northwind Issues to your Node
      [title] your Node is offline. Changes here need it online.
      Add to your Node",
        "the Node offline, with the service on it": "On your Node
      your Node is offline. Changes here need it online.
      [aria-label] Add Northwind Issues to your Node
      [title] your Node is offline. Changes here need it online.
      Add to your Node",
      }
    `);
  });

  it("adding, and what it announces", async () => {
    const line = onNode({ kind: "ok", node: "Home server", servers: [] }, {}, { nodeConnectAdd: () => new Promise(() => {}) });
    fireEvent.click(within(line).getByRole("button", { name: "Add Northwind Issues to Home server" }));
    await within(line).findByText("Adding…");
    expect(shown()).toMatchInlineSnapshot(`
      "On Home server
      Not on Home server.
      [aria-label] Add Northwind Issues to Home server
      Adding…"
    `);
  });

  it("each step announces what it did", async () => {
    const node: NodeState = { kind: "ok", node: "Home server", servers: [] };
    const line = onNode(node);
    fireEvent.click(within(line).getByRole("button", { name: "Add Northwind Issues to Home server" }));
    expect(await screen.findByText("Northwind Issues added to Home server. It needs sign-in.")).toBeTruthy();
    cleanup();
    const signed = onNode({ kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: false }] });
    fireEvent.click(within(signed).getByRole("button", { name: "Sign in to Northwind Issues on Home server" }));
    expect(await screen.findByText("Northwind Issues is signed in on Home server.")).toBeTruthy();
    cleanup();
    const on = onNode({ kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: true }] });
    fireEvent.click(within(on).getByRole("button", { name: "Remove Northwind Issues from Home server" }));
    const dialog = await screen.findByRole("alertdialog");
    const go = within(dialog).getByRole("button", { name: "Remove from Home server" }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    fireEvent.click(go);
    expect(await screen.findByText("Northwind Issues removed from Home server.")).toBeTruthy();
  });

  it("signing in: where to finish, and how to stop", async () => {
    const line = onNode(
      { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: false }] },
      {},
      { nodeConnectSignin: () => new Promise(() => {}) },
    );
    fireEvent.click(within(line).getByRole("button", { name: "Sign in to Northwind Issues on Home server" }));
    await within(line).findByRole("button", { name: "Signing in to Northwind Issues on Home server" });
    expect(shown()).toMatchInlineSnapshot(`
      "On Home server
      Finish signing in to Northwind in your browser. This sign-in is for Home server, separate from this computer's.
      [aria-label] Cancel signing in to Northwind Issues on Home server
      Cancel
      [aria-label] Signing in to Northwind Issues on Home server
      Signing in…"
    `);
    fireEvent.click(within(line).getByRole("button", { name: "Cancel signing in to Northwind Issues on Home server" }));
  });

  it("what the Node's refusal and its warning say", async () => {
    const line = onNode(
      { kind: "ok", node: "Home server", servers: [] },
      {},
      { nodeConnectAdd: async () => Promise.reject({ code: "node_refused", message: "it is full." }) },
    );
    fireEvent.click(within(line).getByRole("button", { name: "Add Northwind Issues to Home server" }));
    await within(line).findByText("Home server didn't change Northwind Issues: it is full.");
    expect(shown()).toMatchInlineSnapshot(`
      "On Home server
      Not on Home server.
      Home server didn't change Northwind Issues: it is full.
      [aria-label] Add Northwind Issues to Home server
      Add to Home server"
    `);
    cleanup();
    const on = onNode(
      { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: true }] },
      {},
      { nodeConnectRemove: async () => ({ warning: "Almend couldn't cancel this sign-in at Northwind." }) },
    );
    fireEvent.click(within(on).getByRole("button", { name: "Remove Northwind Issues from Home server" }));
    const dialog = await screen.findByRole("alertdialog");
    const go = within(dialog).getByRole("button", { name: "Remove from Home server" }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    fireEvent.click(go);
    await screen.findByText("Almend couldn't cancel this sign-in at Northwind.");
  });

  it.each(["node_unreachable", "node_relay", "node_offline"])("removing when the Node is %s says to try again when it is back", async (code) => {
    const on = onNode(
      { kind: "ok", node: "Home server", servers: [{ server: "northwind", signed_in: true }] },
      {},
      { nodeConnectRemove: async () => Promise.reject({ code, message: "x" }) },
    );
    fireEvent.click(within(on).getByRole("button", { name: "Remove Northwind Issues from Home server" }));
    const dialog = await screen.findByRole("alertdialog");
    const go = within(dialog).getByRole("button", { name: "Remove from Home server" }) as HTMLButtonElement;
    await waitFor(() => expect(go.disabled).toBe(false));
    fireEvent.click(go);
    await within(dialog).findByText("Home server is offline. Try again when Home server is back.");
  });
});

// ─── This computer's own role ────────────────────────────────────────────────────────────────

describe("Settings › Devices: this computer's role", () => {
  const licence = (kind: "trial" | "pro", days: number | null) =>
    ({
      state: "valid",
      kind,
      licensee: "Jo Rivera",
      expires_at: days === null ? null : Math.floor((NOW + days * 86_400_000 - 3_600_000) / 1000),
    }) as const;
  const active = (l: ReturnType<typeof licence>) => ({ role: "active" as const, licence: l, network: false });
  const seen2: Record<string, string> = {};

  it.each<[string, HowNodeMade | null, ReturnType<typeof licence>]>([
    ["a trial just started here", "trial", licence("trial", 14)],
    ["a licence just added here", "licence", licence("pro", null)],
    ["a purchase just restored here", "restore", licence("pro", 365)],
    ["a trial, later", null, licence("trial", 9)],
    ["a paid licence, later", null, licence("pro", 365)],
  ])("the Node: %s", async (name, how, l) => {
    if (how !== null) markNodeMade(how);
    await page(none, { nodeRole: async () => active(l) });
    seen2[name] = shown();
    expect(seen2[name]).not.toBe("");
  });

  it("the Node: every state, as written", () => {
    expect(seen2).toMatchInlineSnapshot(`
      {
        "a licence just added here": "Your licence was added here, so this computer became your Node and your licence is linked to it.
      This computer is now your Node.
      Close
      Your Node
      Ready
      This computer is your Node.
      Computer
      MacBook Pro (this computer)
      Licence
      <plan> licence
      Licensed to Jo Rivera
      Network
      Off. Nothing is listening yet.
      It listens only while Almend is open, and only once devices are paired with it or while you pair one.
      Your data
      Chats kept for your other devices are sealed on this computer
      Their key is in the system keychain.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      [aria-label] Notifications (F8)",
        "a paid licence, later": "Your Node
      Ready
      This computer is your Node.
      Computer
      MacBook Pro (this computer)
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Network
      Off. Nothing is listening yet.
      It listens only while Almend is open, and only once devices are paired with it or while you pair one.
      Your data
      Chats kept for your other devices are sealed on this computer
      Their key is in the system keychain.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      [aria-label] Notifications (F8)",
        "a purchase just restored here": "Your purchase was restored here, so this computer became your Node and your licence is linked to it.
      This computer is now your Node.
      Close
      Your Node
      Ready
      This computer is your Node.
      Computer
      MacBook Pro (this computer)
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Network
      Off. Nothing is listening yet.
      It listens only while Almend is open, and only once devices are paired with it or while you pair one.
      Your data
      Chats kept for your other devices are sealed on this computer
      Their key is in the system keychain.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      [aria-label] Notifications (F8)",
        "a trial just started here": "Your <plan-short> trial started here, so this computer became your Node and your licence is linked to it.
      This computer is now your Node.
      Close
      Your Node
      Ready
      This computer is your Node.
      Computer
      MacBook Pro (this computer)
      Licence
      <plan> trial, 14 days left
      Network
      Off. Nothing is listening yet.
      It listens only while Almend is open, and only once devices are paired with it or while you pair one.
      Your data
      Chats kept for your other devices are sealed on this computer
      Their key is in the system keychain.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      [aria-label] Notifications (F8)",
        "a trial, later": "Your Node
      Ready
      This computer is your Node.
      Computer
      MacBook Pro (this computer)
      Licence
      <plan> trial, 9 days left
      Network
      Off. Nothing is listening yet.
      It listens only while Almend is open, and only once devices are paired with it or while you pair one.
      Your data
      Chats kept for your other devices are sealed on this computer
      Their key is in the system keychain.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      [aria-label] Notifications (F8)",
      }
    `);
  });

  it("a licence kept for a failed set-up, with and without an end, and its details", async () => {
    const out: Record<string, string> = {};
    await page(none, { nodeRole: async () => ({ role: "failed", reason: "The keychain is locked.", ends_at: Math.floor((NOW + 14 * 86_400_000) / 1000) }) });
    out.ends = shown();
    fireEvent.click(screen.getByRole("button", { name: "See the details" }));
    out.details = shown();
    cleanup();
    await page(none, { nodeRole: async () => ({ role: "failed", reason: "The keychain is locked.", ends_at: null }) });
    out.open = shown();
    expect(out).toMatchInlineSnapshot(`
      {
        "details": "Almend couldn't set up the Node, so it set up nothing. Your licence is kept and runs until 14 Jan 2027. Nothing else on this computer changed.
      Your licence is kept, but this computer isn't your Node yet.
      The keychain is locked.
      Try again
      Discard
      See the details
      This computer
      MacBook Pro
      Not paired with other devices
      Use Almend on your other devices
      With <plan>, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.
      Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.
      See what <plan> includes
      Have a Node on another computer?
      Pair this computer with it instead. You need that Node's pairing code.
      Pair with a Node on another computer
      [aria-label] Notifications (F8)",
        "ends": "Almend couldn't set up the Node, so it set up nothing. Your licence is kept and runs until 14 Jan 2027. Nothing else on this computer changed.
      Your licence is kept, but this computer isn't your Node yet.
      Try again
      Discard
      See the details
      This computer
      MacBook Pro
      Not paired with other devices
      Use Almend on your other devices
      With <plan>, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.
      Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.
      See what <plan> includes
      Have a Node on another computer?
      Pair this computer with it instead. You need that Node's pairing code.
      Pair with a Node on another computer
      [aria-label] Notifications (F8)",
        "open": "Almend couldn't set up the Node, so it set up nothing. Nothing else on this computer changed.
      Your licence is kept, but this computer isn't your Node yet.
      Try again
      Discard
      See the details
      This computer
      MacBook Pro
      Not paired with other devices
      Use Almend on your other devices
      With <plan>, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.
      Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.
      See what <plan> includes
      Have a Node on another computer?
      Pair this computer with it instead. You need that Node's pairing code.
      Pair with a Node on another computer
      [aria-label] Notifications (F8)",
      }
    `);
  });

  it("the Node while it listens", async () => {
    await page(none, { nodeRole: async () => ({ ...active(licence("pro", 365)), network: true }) });
    expect(shown()).toMatchInlineSnapshot(`
      "Your Node
      Ready
      This computer is your Node.
      Computer
      MacBook Pro (this computer)
      Licence
      <plan> licence until 31 Dec 2027
      Licensed to Jo Rivera
      Network
      On. This computer is listening for your devices.
      It runs only while Almend is open. The first time, macOS may ask whether Almend may accept incoming connections.
      Your data
      Chats kept for your other devices are sealed on this computer
      Their key is in the system keychain.
      Pair a new device
      Add a phone or another computer. You confirm the numbers on both devices.
      Pair a device
      [aria-label] Notifications (F8)"
    `);
  });

  it("a role that can't be read", async () => {
    devices(none, { nodeRole: async () => Promise.reject({ code: "node_role", message: "The keychain wouldn't open." }) });
    await screen.findByText("Couldn't read this computer's Node.");
    expect(shown()).toMatchInlineSnapshot(`
      "Your Node
      The keychain wouldn't open. Nothing was changed.
      Couldn't read this computer's Node.
      Try again
      Your chats and files on this computer are not affected. Pairing and sync wait until this is fixed.
      [aria-label] Notifications (F8)"
    `);
  });

  it("a build without the Node", async () => {
    await page(none, { nodeOverview: async () => Promise.reject({ code: "not_in_this_build", message: "x" }) });
    expect(shown()).toMatchInlineSnapshot(`
      "This computer
      This computer
      Not paired with other devices
      Use Almend on your other devices
      With a paid plan, this computer becomes your Node: it keeps your chats and memory in step with your other devices and runs your scheduled jobs while Almend is open here.
      Almend works as it does now without it. Nothing on this computer changes until you start a trial or add a licence.
      See what a paid plan includes
      [aria-label] Notifications (F8)"
    `);
  });
});
