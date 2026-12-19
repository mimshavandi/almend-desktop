import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ConnectEntryView, ConnectView, NodeConnect } from "../ipc/types";
import { ConnectCard } from "./Connect";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

const entry = (over: Partial<ConnectEntryView> = {}): ConnectEntryView => ({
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
  ...over,
});

/** A Node that keeps `servers` (id → signed in), or answers `node` with an error. */
function fake(opts: { node?: { code: string; message: string }; servers?: [string, boolean][]; warning?: string; fail?: string; entries?: ConnectEntryView[] } = {}) {
  const servers = new Map<string, boolean>(opts.servers ?? []);
  const calls: [string, ...string[]][] = [];
  const view: ConnectView = { entries: opts.entries ?? [entry()] };
  const api = {
    connectCatalogue: async () => view,
    nodeConnectServers: async (): Promise<NodeConnect> => {
      if (opts.node) throw opts.node;
      return { node: "Home server", servers: [...servers].map(([server, signed_in]) => ({ server, signed_in })) };
    },
    nodeConnectAdd: async (id: string) => {
      calls.push(["add", id]);
      if (opts.fail) throw { code: "node_refused", message: opts.fail };
      servers.set(id, false);
      return { warning: null };
    },
    nodeConnectSignin: async (id: string) => {
      calls.push(["signin", id]);
      servers.set(id, true);
      return null;
    },
    nodeConnectCancelSignin: async (id: string) => (calls.push(["cancel", id]), null),
    nodeConnectRemove: async (id: string) => {
      calls.push(["remove", id]);
      if (opts.fail) throw { code: "node_refused", message: opts.fail };
      servers.delete(id);
      return { warning: opts.warning ?? null };
    },
  } as unknown as Api;
  return { api, calls };
}

const ui = (api: Api) =>
  render(
    <TooltipProvider>
      <ConnectCard api={api} live={[]} version={0} onChanged={() => {}} />
    </TooltipProvider>,
  );

describe("ConnectOnNode", () => {
  it("shows nothing about Nodes when none is paired", async () => {
    const { api } = fake({ node: { code: "node_not_paired", message: "No Node." } });
    ui(api);
    await screen.findByTestId("connect-row");
    expect(screen.queryByTestId("connect-node")).toBeNull();
  });

  it("adds a service to the Node, then signs the Node in, and shows it only once the Node says so", async () => {
    const { api, calls } = fake();
    ui(api);
    const line = await screen.findByTestId("connect-node");
    expect(within(line).getByText("Not on Home server.")).toBeTruthy();
    fireEvent.click(within(line).getByRole("button", { name: "Add Northwind Issues to Home server" }));
    await within(line).findByText("Needs sign-in on Home server");
    expect(calls).toEqual([["add", "northwind"]]);
    fireEvent.click(within(line).getByRole("button", { name: "Sign in to Northwind Issues on Home server" }));
    await within(line).findByRole("button", { name: "Remove Northwind Issues from Home server" });
    expect(within(line).queryByRole("button", { name: /^Sign in to/ })).toBeNull();
    expect(calls[1]).toEqual(["signin", "northwind"]);
  });

  it("says the Node's reason when it refuses, and changes nothing", async () => {
    const { api } = fake({ fail: "this computer isn't allowed to change it any more." });
    ui(api);
    const line = await screen.findByTestId("connect-node");
    fireEvent.click(within(line).getByRole("button", { name: "Add Northwind Issues to Home server" }));
    await within(line).findByText(/Home server didn't change Northwind Issues: this computer isn't allowed/);
    expect(within(line).getByText("Not on Home server.")).toBeTruthy();
  });

  it("removes only after a confirmation that names what goes, and keeps the service's warning", async () => {
    const { api, calls } = fake({ servers: [["northwind", true]], warning: "Almend couldn't cancel this sign-in at Northwind; remove Almend's access in your Northwind account settings." });
    ui(api);
    const line = await screen.findByTestId("connect-node");
    await within(line).findByRole("button", { name: "Remove Northwind Issues from Home server" });
    fireEvent.click(within(line).getByRole("button", { name: "Remove Northwind Issues from Home server" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Remove Northwind Issues from Home server?")).toBeTruthy();
    expect(within(dialog).getByText(/deletes its sign-in to Northwind and asks Northwind to cancel it/)).toBeTruthy();
    expect(calls).toEqual([]);
    const confirm = within(dialog).getByRole("button", { name: "Remove from Home server" });
    await waitFor(() => expect((confirm as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(confirm);
    await waitFor(() => expect(calls).toEqual([["remove", "northwind"]]));
    await screen.findByText(/Almend couldn't cancel this sign-in at Northwind/);
    expect(await within(line).findByText("Not on Home server.")).toBeTruthy();
  });

  it("an offline Node says so, and its actions wait", async () => {
    const { api } = fake({ node: { code: "node_unreachable", message: "Couldn't reach it." } });
    ui(api);
    const line = await screen.findByTestId("connect-node");
    expect(within(line).getByText("your Node is offline. Changes here need it online.")).toBeTruthy();
    expect((within(line).getByRole("button", { name: "Add Northwind Issues to your Node" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("a service with data rules isn't offered to a Node", async () => {
    const { api } = fake({ entries: [entry({ id: "gmail", service: "Gmail", node_ok: false })] });
    ui(api);
    const line = await screen.findByTestId("connect-node");
    expect(within(line).getByText("Not on a Node yet: its content can't be kept off the Node's disk.")).toBeTruthy();
    expect(within(line).queryByRole("button")).toBeNull();
  });

  it("a service the Node has can always be removed, even if its entry changed or is gone", async () => {
    const { api, calls } = fake({
      servers: [
        ["northwind", true],
        ["oldsvc", false],
      ],
      entries: [entry({ reviewed: false, node_ok: false })],
    });
    ui(api);
    const rows = await screen.findAllByTestId("connect-node");
    expect(rows).toHaveLength(2);
    // Changed entry: Remove stays, adding and signing in don't.
    expect(within(rows[0]!).getByRole("button", { name: "Remove Northwind Issues from Home server" })).toBeTruthy();
    expect(within(rows[0]!).queryByRole("button", { name: /^Add / })).toBeNull();
    // Gone from the list: still listed, Remove only, no Sign in.
    expect(within(rows[1]!).getByRole("button", { name: "Remove oldsvc from Home server" })).toBeTruthy();
    expect(within(rows[1]!).queryByRole("button", { name: /^Sign in/ })).toBeNull();
    fireEvent.click(within(rows[1]!).getByRole("button", { name: "Remove oldsvc from Home server" }));
    const dialog = await screen.findByRole("alertdialog");
    const confirm = within(dialog).getByRole("button", { name: "Remove from Home server" });
    await waitFor(() => expect((confirm as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(confirm);
    await waitFor(() => expect(calls).toEqual([["remove", "oldsvc"]]));
  });

  it("removing while the Node is unreachable says to try again when it is back, and changes nothing", async () => {
    const { api } = fake({ servers: [["northwind", true]] });
    (api as unknown as { nodeConnectRemove: () => Promise<never> }).nodeConnectRemove = async () => {
      throw { code: "node_offline", message: "Home server is offline. Try again when Home server is back." };
    };
    ui(api);
    const line = await screen.findByTestId("connect-node");
    await within(line).findByRole("button", { name: "Remove Northwind Issues from Home server" });
    fireEvent.click(within(line).getByRole("button", { name: "Remove Northwind Issues from Home server" }));
    const dialog = await screen.findByRole("alertdialog");
    const confirm = within(dialog).getByRole("button", { name: "Remove from Home server" });
    await waitFor(() => expect((confirm as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(confirm);
    expect(await within(dialog).findByText("Home server is offline. Try again when Home server is back.")).toBeTruthy();
  });
});
