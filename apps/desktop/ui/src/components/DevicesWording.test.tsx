import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type {
  ConnectEntryView,
  ConnectView,
  JoinStarted,
  NodeAddonRow,
  NodeAddons,
  NodeConnect,
  NodeOverview,
  PairOffer,
  PairProgress,
} from "../ipc/types";
import { ConnectCard } from "./Connect";
import { allowedFromText, NodeAddonsCard } from "./NodeAddons";
import { textOf } from "../messages/useT";
import { isolate, NodeSettings } from "./NodeSettings";
import { PairDeviceDialog } from "./PairDeviceDialog";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

const t = textOf("devices", "en");

// Every word a person reads before a device joins, leaves or signs in on Settings › Devices,
// pinned as it reads today. These are consent prompts: adding a device gives it the person's
// chats, files and memory, so the words must not change when the text moves into a catalogue.

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

/** An element's text with runs of white space as one space. */
const text = (el: Element | null | undefined) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();
/** The text of each element under `root` that matches, in order. */
const texts = (root: Element, selector: string) => [...root.querySelectorAll(selector)].map(text);
const wrap = (ui: React.ReactElement) =>
  render(
    <TooltipProvider>
      <ToastProvider>{ui}</ToastProvider>
    </TooltipProvider>,
  );
/** Long enough for the dialog to ask the Node once more (it asks every 1.5 seconds). */
const NEXT_POLL = { timeout: 4000 };

// ─── Pair a device ───────────────────────────────────────────────────────────────────────────

const LINK = "almend://pair?v=2&a=192.168.1.20:7443&s=SECRET";
const offer = (): PairOffer => ({
  link: LINK,
  expires_at: Math.floor(Date.now() / 1000) + 600,
  qr: ["1010", "0101", "1010", "0101"],
});

function pairing(over: Partial<Record<keyof Api, unknown>> = {}) {
  let progress: PairProgress = { state: "waiting", expires_at: 0 };
  const api = {
    nodePairStart: async () => offer(),
    nodePairProgress: async () => progress,
    nodePairAnswer: async (accepted: boolean) =>
      accepted ? ({ state: "paired", name: "Work phone" } as const) : ({ state: "declined" } as const),
    nodePairCancel: async () => null,
    ...over,
  } as unknown as Api;
  return {
    api,
    set: (p: PairProgress) => {
      progress = p;
    },
  };
}

const showPair = (api: Api) => wrap(<PairDeviceDialog api={api} open onOpenChange={() => {}} onPaired={() => {}} />);
const pairDialog = () => screen.getByTestId("pair-device-dialog");

describe("Pair a device: the words", () => {
  it("for a phone: the code, how to use it, how long it lasts, and the one way out", async () => {
    const { api } = pairing();
    showPair(api);
    const d = pairDialog();
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("Pair a device");
    expect(text(d.querySelector("legend"))).toBe("Choose a device");
    expect(texts(d, "fieldset label")).toEqual(["Phone", "Computer"]);
    expect(text(d.querySelector(".pd-live"))).toBe("Making a code…");

    const qr = await within(d).findByRole("img");
    expect(qr.getAttribute("aria-label")).toBe("Pairing code for your phone; the link is available under Can't scan?");
    const lines = texts(d, ".dn-dialog-body > p:not(.pd-sr):not(.pd-live)");
    expect(lines[0]).toBe("Open Almend on your phone, choose Pair a Node, and scan this code.");
    expect(lines[1]).toMatch(/^The code works once and expires in 10 minutes\. \d+:\d\d left\.$/);
    expect(lines).toHaveLength(2);
    expect(text(d.querySelector(".pd-live"))).toBe("Waiting for your device to connect…");
    expect(texts(d, ".dn-dialog-body button")).toEqual(["Can't scan? Show the link", "Cancel"]);
  });

  it("for a computer: the link, where to paste it, and the command for a Node with no app", async () => {
    const { api } = pairing();
    showPair(api);
    const d = pairDialog();
    await within(d).findByRole("img");
    fireEvent.click(within(d).getByLabelText("Computer"));
    const lines = texts(d, ".dn-dialog-body > p:not(.pd-sr):not(.pd-live)");
    expect(lines[0]).toBe(LINK);
    expect(lines[1]).toBe("On the other computer, open Settings › Devices, choose Pair a Node and paste it.");
    expect(lines[2]).toMatch(
      /^On a Node with no app, run dn node pair there instead\. The link works once and expires in 10 minutes\. \d+:\d\d left\.$/,
    );
    expect(lines).toHaveLength(3);
    expect(texts(d, ".dn-dialog-body button")).toEqual(["Copy link", "Cancel"]);
  });

  it.each([
    ["phone", "phone"],
    ["desktop", "computer"],
    ["node", "Node"],
  ])("the check numbers for a %s: who wants to join, what matching means, and the two answers", async (kind, word) => {
    const { api, set } = pairing();
    showPair(api);
    const d = pairDialog();
    await within(d).findByRole("img");
    set({ state: "joining", name: "Work phone", kind, numbers: "4821 0937 5512", attempt: "a1" });
    await within(d).findByTestId("check-numbers", {}, NEXT_POLL);
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("Check the numbers");
    expect(text(d.querySelector("h3"))).toBe("Work phone wants to join");
    expect(within(d).getByRole("group").getAttribute("aria-label")).toBe("Check numbers");
    expect(texts(d, ".dn-dialog-body > p:not(.pd-sr)")).toEqual([
      `Check that your ${word} shows the same numbers. If they match, the device is added and can reach your chats, files and memory. If not, stop: someone may be between it and your Node.`,
    ]);
    // The safe answer comes first, and there is no Cancel beside them.
    expect(texts(d, ".dn-dialog-actions button")).toEqual(["They don't match", "They match"]);
  });

  it("They don't match: says pairing stopped and nothing was shared", async () => {
    const { api, set } = pairing();
    showPair(api);
    const d = pairDialog();
    await within(d).findByRole("img");
    set({ state: "joining", name: "Work phone", kind: "phone", numbers: "4821 0937 5512", attempt: "a1" });
    await within(d).findByTestId("check-numbers", {}, NEXT_POLL);
    fireEvent.click(within(d).getByRole("button", { name: "They don't match" }));
    await within(d).findByRole("button", { name: "Show a new code" });
    expect(text(d.querySelector(".dn-inline-body"))).toBe("Pairing stopped. Nothing was shared. Start again with a new code.");
    expect(texts(d, ".dn-dialog-body button")).toEqual(["Show a new code", "Cancel"]);
  });

  it.each<[PairProgress, string]>([
    [{ state: "declined" }, "Pairing stopped. Nothing was shared. Start again with a new code."],
    [{ state: "expired" }, "This code expired."],
    [{ state: "locked" }, "Too many wrong attempts. This code stopped working."],
    [{ state: "none" }, "This code stopped working."],
    [{ state: "failed", message: "The Node said why." }, "The Node said why."],
  ])("a code that ended (%o) says so in these words and offers a new one", async (progress, sentence) => {
    const { api, set } = pairing();
    showPair(api);
    const d = pairDialog();
    await within(d).findByRole("img");
    set(progress);
    await within(d).findByRole("button", { name: "Show a new code" }, NEXT_POLL);
    expect(text(d.querySelector(".dn-inline-body"))).toBe(sentence);
  });

  it("a Node that stops answering is named as the reason", async () => {
    const { api } = pairing({
      nodePairProgress: async () => {
        throw { code: "node_unreachable", message: "It didn't answer." };
      },
    });
    showPair(api);
    const d = pairDialog();
    await within(d).findByRole("button", { name: "Show a new code" }, NEXT_POLL);
    expect(text(d.querySelector(".dn-inline-body"))).toBe("Couldn't reach your Node. It didn't answer.");
  });

  it("no code: the app's own words lead, with Try again", async () => {
    const { api } = pairing({
      nodePairStart: async () => {
        throw { code: "node_pair_unavailable", message: "The Node couldn't open a pairing." };
      },
    });
    showPair(api);
    const d = pairDialog();
    await within(d).findByRole("button", { name: "Try again" });
    expect(text(d.querySelector(".dn-inline-body"))).toBe("Couldn't make a code. The Node couldn't open a pairing.");
    expect(texts(d, ".dn-dialog-body button")).toEqual(["Try again", "Cancel"]);
  });

  it.each([
    ["node_pair_busy", ["Try again", "Cancel"]],
    ["node_pair_licence", ["Cancel"]],
    ["node_pair_full", ["Cancel"]],
    ["node_pair_kind", ["Cancel"]],
    ["node_version", ["Cancel"]],
  ])("a refusal (%s) shows the Node's sentence alone, with nothing put before it", async (code, buttons) => {
    const { api } = pairing({
      nodePairStart: async () => {
        throw { code, message: "The Node's own sentence." };
      },
    });
    showPair(api);
    const d = pairDialog();
    await within(d).findByText("The Node's own sentence.");
    expect(text(d.querySelector(".dn-inline-body"))).toBe("The Node's own sentence.");
    expect(texts(d, ".dn-dialog-body button")).toEqual(buttons);
  });
});

// ─── Settings › Devices: pair a Node, remove a device, unpair, forget ────────────────────────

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

function devices(view: NodeOverview) {
  const api = {
    nodeRole: async () => ({ role: "not_active" as const }),
    nodeOverview: async () => view,
    nodeJoinBegin: async (): Promise<JoinStarted> => ({ numbers: ["4821", "0937", "5512"], address: "192.168.1.20:7443" }),
    nodeJoinWait: () => new Promise<NodeOverview>(() => {}),
    nodeJoinCancel: async () => null,
  } as unknown as Api;
  return wrap(<NodeSettings api={api} />);
}

describe("Settings › Devices: the words of pairing with a Node", () => {
  it("asks for the link and says where it comes from and how long it works", async () => {
    devices(none);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const d = await screen.findByTestId("join-node-dialog");
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("Pair a Node");
    expect(text(d.querySelector("label"))).toBe("Pairing link");
    expect(within(d).getByLabelText("Pairing link").getAttribute("placeholder")).toBe("almend://pair?…");
    expect(text(d)).toContain("On the Node, run dn node pair. It shows a link that works for 10 minutes.");
    expect(texts(d, ".dn-dialog-actions button")).toEqual(["Cancel", "Connect"]);
  });

  it("the check numbers: what matching means, where to confirm, and the two ways to stop", async () => {
    devices(none);
    fireEvent.click(await screen.findByRole("button", { name: "Pair with a Node on another computer" }));
    const d = await screen.findByTestId("join-node-dialog");
    fireEvent.change(within(d).getByLabelText("Pairing link"), { target: { value: "almend://pair?x" } });
    fireEvent.click(within(d).getByRole("button", { name: "Connect" }));
    await within(d).findByTestId("check-numbers");
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("Check the numbers");
    expect(texts(d, ".dn-dialog-body > p:not(.pd-numbers)")).toEqual([
      "Your Node shows the same numbers. If they match, confirm on the Node. If not, stop: someone may be between this device and your Node.",
      "Waiting for you to confirm on the Node…",
    ]);
    // This computer never says "They match": that answer is given on the Node.
    expect(texts(d, ".dn-dialog-actions button")).toEqual(["Cancel", "They don't match"]);

    fireEvent.click(within(d).getByRole("button", { name: "They don't match" }));
    await within(d).findByLabelText("Pairing link");
    expect(text(d.querySelector(".dn-inline-body"))).toBe("Pairing stopped. Nothing was shared. Start again with a new link.");
  });
});

describe("Settings › Devices: the words before a device leaves", () => {
  const confirmText = (dialog: HTMLElement) => ({
    title: within(dialog).getByRole("heading").textContent,
    body: texts(dialog, "p"),
    buttons: texts(dialog, "button"),
  });

  it("Remove device: it can't come back, and its copy of the data stays on it", async () => {
    devices(paired);
    fireEvent.pointerDown(await screen.findByRole("button", { name: `More for ${isolate("Work phone")}` }), { button: 0 });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Remove device" }));
    expect(confirmText(await screen.findByRole("alertdialog"))).toEqual({
      title: `Remove ${isolate("Work phone")}?`,
      body: [
        "It won't be able to connect or sync again. Its copy of your data stays on it, because it may be offline or lost. If you have it, use Delete all on it first.",
      ],
      buttons: ["Cancel", "Remove device"],
    });
  });

  it("Unpair this device: syncing stops and the data stays", async () => {
    devices(paired);
    const card = (await screen.findByRole("heading", { name: /Home server/ })).closest("section")!;
    fireEvent.click(within(card).getByRole("button", { name: "Unpair this device" }));
    expect(confirmText(await screen.findByRole("alertdialog"))).toEqual({
      title: "Unpair this device?",
      body: ["This device stops syncing. Your data stays here."],
      buttons: ["Cancel", "Unpair this device"],
    });
  });

  it("Forget this Node: what stops here, what the Node keeps, and how to finish on the Node", async () => {
    devices({ ...paired, online: false, status: null, devices: [] });
    const forget = await screen.findByRole("button", { name: "Forget this Node" });
    expect(text(forget.closest("section"))).toContain(
      "Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps listing this computer until you remove it there.",
    );
    fireEvent.click(forget);
    expect(confirmText(await screen.findByRole("alertdialog"))).toEqual({
      title: `Forget ${isolate("Home server")}?`,
      body: [
        "This computer stops syncing with it, and your data stays here. The Node keeps its copy of your data, and still lists this computer until you run dn node remove-device on the Node, or remove it from another paired device.",
      ],
      buttons: ["Cancel", "Forget this Node"],
    });
  });
});

// ─── A service's sign-in on the Node ─────────────────────────────────────────────────────────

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

function connect(opts: { servers?: [string, boolean][]; signin?: () => Promise<null>; entry?: Partial<ConnectEntryView>; node?: { code: string; message: string } } = {}) {
  const servers = new Map<string, boolean>(opts.servers ?? []);
  const view: ConnectView = { entries: [{ ...entry, ...opts.entry }] };
  const api = {
    connectCatalogue: async () => view,
    nodeConnectServers: async (): Promise<NodeConnect> => {
      if (opts.node) throw opts.node;
      return { node: "Home server", servers: [...servers].map(([server, signed_in]) => ({ server, signed_in })) };
    },
    nodeConnectAdd: async (id: string) => {
      servers.set(id, false);
      return { warning: null };
    },
    nodeConnectSignin: opts.signin ?? (async () => null),
    nodeConnectCancelSignin: async () => null,
    nodeConnectRemove: async () => ({ warning: null }),
  } as unknown as Api;
  return render(
    <TooltipProvider>
      <ConnectCard api={api} live={[]} version={0} onChanged={() => {}} />
    </TooltipProvider>,
  );
}

describe("A service on the Node: the words", () => {
  it("not on the Node yet: says so and offers to add it there", async () => {
    connect();
    const line = await screen.findByTestId("connect-node");
    expect(text(line.querySelector(".row-title"))).toBe("On Home server");
    expect(text(line.querySelector(".dn-help"))).toBe("Not on Home server.");
    const add = within(line).getByRole("button");
    expect(add.textContent).toBe("Add to Home server");
    expect(add.getAttribute("aria-label")).toBe("Add Northwind Issues to Home server");
  });

  it("signing the Node in: says whose sign-in it is, and that it is separate from this computer's", async () => {
    connect({ servers: [["northwind", false]], signin: () => new Promise<null>(() => {}) });
    const line = await screen.findByTestId("connect-node");
    const signIn = await within(line).findByRole("button", { name: "Sign in to Northwind Issues on Home server" });
    expect(text(line.querySelector(".dn-badge"))).toBe("Needs sign-in on Home server");
    expect(texts(line, ".row-actions button")).toEqual(["Sign in on Home server", "Remove from Home server"]);
    fireEvent.click(signIn);
    await within(line).findByRole("button", { name: "Signing in to Northwind Issues on Home server" });
    expect(text(line.querySelector(".connect-status"))).toBe(
      "Finish signing in to Northwind in your browser. This sign-in is for Home server, separate from this computer's.",
    );
    expect(texts(line, ".row-actions button")).toEqual(["Cancel", "Signing in…"]);
    expect(within(line).getByRole("button", { name: "Cancel signing in to Northwind Issues on Home server" })).toBeTruthy();
  });

  it("removing it from the Node: what the Node deletes, what stops, and what isn't touched", async () => {
    connect({ servers: [["northwind", true]] });
    const line = await screen.findByTestId("connect-node");
    fireEvent.click(await within(line).findByRole("button", { name: "Remove Northwind Issues from Home server" }));
    expect(text(line.querySelector(".dn-badge"))).toBe("On Home server");
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByRole("heading").textContent).toBe("Remove Northwind Issues from Home server?");
    expect(texts(dialog, "p")).toEqual([
      "Home server deletes its sign-in to Northwind and asks Northwind to cancel it. Jobs on it that use Northwind stop working. This computer's own connection isn't affected.",
    ]);
    expect(texts(dialog, "button")).toEqual(["Cancel", "Remove from Home server"]);
  });

  it("an offline Node says its actions need it online", async () => {
    connect({ node: { code: "node_unreachable", message: "Couldn't reach it." } });
    const line = await screen.findByTestId("connect-node");
    expect(text(line.querySelector(".dn-help"))).toBe("your Node is offline. Changes here need it online.");
    expect(within(line).getByRole("button").getAttribute("aria-label")).toBe("Add Northwind Issues to your Node");
  });

  it("a service whose content can't be kept off the Node's disk isn't offered there, and says why", async () => {
    connect({ entry: { node_ok: false } });
    const line = await screen.findByTestId("connect-node");
    expect(text(line)).toBe("Not on a Node yet: its content can't be kept off the Node's disk.");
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
    consent: {},
    shown: {},
    kept: [],
    ...over,
  }) as unknown as NodeAddonRow;

function addons(value: NodeAddons | { code: string; message: string }) {
  const api = {
    nodeAddons: async () => {
      if ("code" in value) throw value;
      return value;
    },
  } as unknown as Api;
  return wrap(<NodeAddonsCard api={api} />);
}

describe("Add-ons on the Node: the words", () => {
  it("says where they run, and that what is allowed is signed here and checked there", async () => {
    addons({
      node: "Home server",
      jobs_paused: false,
      addons: [
        row(),
        row({ id: "mail", name: "Mail", needs_consent: true }),
        row({ id: "old", name: "Old", state: "off" }),
        row({ id: "bad", name: "Bad", state: "not_running", reason: "Its files are damaged." }),
      ],
    });
    const card = await screen.findByTestId("node-addons");
    await within(card).findByTestId("node-addon-row-notes");
    expect(text(card.querySelector("h3"))).toBe("On Home server");
    expect(text(card.querySelector("h3 + p"))).toBe(
      "Add-ons that run on Home server, also while this computer is off. What you allow here is signed by this computer and checked on Home server.",
    );
    expect(within(card).getByRole("switch").getAttribute("aria-label")).toBe("Pause all background jobs on Home server");
    expect(within(card).getByText("Pause all background jobs")).toBeTruthy();
    expect(within(card).getByText("Stops every job on Home server until you turn it back on.")).toBeTruthy();
    expect(texts(card, ".addon-list .row-title")).toEqual(["Notes", "Mail Needs your OK", "Old Off", "Bad Not running"]);
    expect(texts(card, ".addon-list .dn-help")).toEqual(["Version 1.2.0", "Version 1.2.0", "Version 1.2.0", "Its files are damaged."]);
    expect([...card.querySelectorAll(".addon-list button")].map((b) => [b.textContent, b.getAttribute("aria-label")])).toEqual([
      ["Open", "Open Notes on Home server"],
      ["Review", "Review Mail on Home server"],
      ["Open", "Open Old on Home server"],
      ["Open", "Open Bad on Home server"],
    ]);
  });

  it("says which device allowed an add-on, and when that no longer counts", () => {
    const at = Date.UTC(2026, 11, 2, 12) / 1000;
    const day = new Date(at * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short" });
    expect(allowedFromText(row({ allowed_from: { device: "MacBook Pro", at, removed: false } as never }), t)).toBe(
      `Allowed from MacBook Pro on ${day}`,
    );
    expect(allowedFromText(row({ allowed_from: { device: "MacBook Pro", at, removed: true } as never }), t)).toBe(
      "Allowed from MacBook Pro, which was removed. This no longer counts.",
    );
  });

  it("a Node that can't be reached: its add-ons can't be shown or changed, with the reason and Retry", async () => {
    addons({ code: "node_unreachable", message: "It didn't answer." });
    const card = await screen.findByTestId("node-addons");
    await within(card).findByRole("button", { name: "Retry" });
    expect(text(card.querySelector(".dn-inline-body"))).toBe(
      "Your Node isn't reachable right now, so its add-ons can't be shown or changed. It didn't answer.",
    );
  });
});
