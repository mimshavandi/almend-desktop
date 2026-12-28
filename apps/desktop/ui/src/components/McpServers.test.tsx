import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { McpSandboxActivity, McpSandboxView, McpServerInput, McpServerStatus, McpServersView } from "../ipc/types";
import { McpServersCard } from "./McpServers";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

// jsdom has no ResizeObserver; Radix Switch measures itself with one.
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const tracker: McpServersView["servers"][number] = {
  id: "tracker",
  name: "Issue tracker",
  status: { server_id: "tracker", name: "Issue tracker", state: "needs_auth", message: "Sign in to use this server's tools.", tools: 0, review: 0, revision: 0 },
  transport: {
    type: "streamable_http",
    url: "https://mcp.tracker.example/mcp",
    headers: [{ name: "X-Workspace-Token", secret: true, value: null, stored: true }],
    oauth: { scopes: ["read"], client_id: null, client_secret_stored: false, signed_in: false },
  },
};

function fake(initial: McpServersView, activity: McpSandboxActivity[] = []) {
  let view = initial;
  const calls: [string, unknown][] = [];
  const removed = new Map<string, { server: McpServersView["servers"][number]; at: number }>();
  const api = {
    listMcpServers: async () => view,
    mcpSandboxActivity: async () => activity,
    pickMcpFolder: async () => "/Users/you/notes",
    saveMcpServer: async (input: McpServerInput, editing: string | null) => {
      calls.push(["save", { input, editing }]);
      if (input.id === "taken") throw { code: "invalid_input", message: "A server with the id taken already exists." };
      view = {
        ...view,
        servers: [
          ...view.servers.filter((s) => s.id !== input.id),
          { id: input.id, name: input.name ?? input.id, status: null, transport: { type: "stdio", command: "x", args: [], env: [], sandbox: { mode: "unsandboxed" }, memory_mb: 1024, call_seconds: 120 } },
        ],
      };
      return view;
    },
    removeMcpServer: async (id: string) => {
      calls.push(["remove", id]);
      if (id === "stuck") throw { code: "keychain", message: "Couldn't delete the secret from your system keychain." };
      const at = view.servers.findIndex((s) => s.id === id);
      const gone = view.servers[at];
      if (gone !== undefined) removed.set(id, { server: gone, at });
      view = { ...view, servers: view.servers.filter((s) => s.id !== id) };
      return view;
    },
    restoreMcpServer: async (id: string) => {
      calls.push(["restore", id]);
      const r = removed.get(id);
      if (r === undefined) throw { code: "expired", message: "The server can no longer be restored. Add it again." };
      removed.delete(id);
      view = { ...view, servers: [...view.servers.slice(0, r.at), r.server, ...view.servers.slice(r.at)] };
      return view;
    },
    reconnectMcpServer: async (id: string) => (calls.push(["reconnect", id]), null),
    signInMcpServer: async (id: string) => (calls.push(["signin", id]), null),
    signOutMcpServer: async (id: string) => (calls.push(["signout", id]), view),
    setCloudConsent: async (id: string, allowed: boolean) => {
      calls.push(["consent", { id, allowed }]);
      view = {
        ...view,
        servers: view.servers.map((s) => (s.id === id ? { ...s, cloud_consent: { allowed, asked: true } } : s)),
      };
      return { allowed, asked: true };
    },
  } as unknown as Api;
  return { api, calls };
}

/** Opens a server's "More actions" menu and picks an item (#174). */
async function menuItem(server: string, item: string) {
  const trigger = await screen.findByRole("button", { name: `More actions for ${server}` });
  trigger.focus();
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: item }));
}

const ui = (api: Api, live: McpServerStatus[] = []) =>
  render(
    <ToastProvider>
      <TooltipProvider>
        <McpServersCard api={api} live={live} />
      </TooltipProvider>
    </ToastProvider>,
  );

describe("McpServersCard", () => {
  it("adds a local server: secrets are sent once and the form keeps nothing", async () => {
    const { api, calls } = fake({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    expect(await screen.findByText("No tool servers yet")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    // It opens in a dialog, on Name.
    expect(screen.getByRole("dialog", { name: "Add a tool server" })).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Name")));

    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Work Files" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "/usr/bin/mcp-files" } });
    fireEvent.change(screen.getByLabelText("Arguments"), { target: { value: "--root\n /tmp \n\n" } });
    fireEvent.click(screen.getByRole("button", { name: "Add variable" }));
    fireEvent.change(screen.getByLabelText("Name of variable"), { target: { value: "API_TOKEN" } });
    // A secret-looking name turns into a secret field.
    const value = screen.getByLabelText("Secret value") as HTMLInputElement;
    expect(value.type).toBe("password");
    fireEvent.change(value, { target: { value: "s3cret" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));

    await waitFor(() => expect(calls[0]?.[0]).toBe("save"));
    expect(calls[0]?.[1]).toEqual({
      editing: null,
      input: {
        id: "work-files",
        name: "Work Files",
        transport: {
          type: "stdio",
          command: "/usr/bin/mcp-files",
          args: ["--root", "/tmp"],
          env: [{ name: "API_TOKEN", secret: true, value: "s3cret" }],
          // A new server starts in the sandbox: no hosts, no folders.
          sandbox: { mode: "sandboxed", allow: [], read: [], executables: [] },
          // The limits start at 1 GB and 2 minutes.
          limits: { memory_mb: 1024, call_seconds: 120 },
        },
      },
    });
    expect(await screen.findByText("Work Files")).toBeTruthy();
  });

  it("edits a server without resending its stored secret", async () => {
    const { api, calls } = fake({ servers: [tracker], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    await menuItem("Issue tracker", "Edit");
    const secret = screen.getByLabelText("Secret value") as HTMLInputElement;
    expect(secret.value).toBe("");
    expect(secret.placeholder).toBe("Saved");
    expect((screen.getByLabelText("ID") as HTMLInputElement).readOnly).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(calls.length).toBe(1));
    const saved = calls[0]?.[1] as { input: McpServerInput; editing: string };
    expect(saved.editing).toBe("tracker");
    expect(saved.input.transport).toEqual({
      type: "streamable_http",
      url: "https://mcp.tracker.example/mcp",
      headers: [{ name: "X-Workspace-Token", secret: true, value: null }],
      oauth: true,
      scopes: ["read"],
      client_id: null,
    });
  });

  it("shows save errors in the form", async () => {
    const { api } = fake({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Add tool server" }));
    fireEvent.change(screen.getByLabelText("ID"), { target: { value: "taken" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "/x" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    expect(await screen.findByText(/already exists/)).toBeTruthy();
    expect(screen.getByRole("dialog", { name: "Add a tool server" })).toBeTruthy();
  });

  it("opens in a dialog over the list; the list stays, and Esc closes it after asking about typed text", async () => {
    const { api } = fake({ servers: [tracker], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    expect(await screen.findByTestId("mcp-server-row")).toBeTruthy();
    const add = screen.getByRole("button", { name: "Add tool server" });
    fireEvent.click(add);
    const dialog = await screen.findByRole("dialog", { name: "Add a tool server" });
    // The card did not turn into the form: its row and heading are still there.
    expect(screen.getByRole("heading", { name: "Tool servers", hidden: true })).toBeTruthy();
    expect(screen.getByTestId("mcp-server-row")).toBeTruthy();

    // Nothing typed: Esc closes it, and focus goes back to the button.
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(add));

    // Typed text: Esc asks first; Keep editing keeps the text, Discard closes.
    fireEvent.click(add);
    const again = await screen.findByRole("dialog", { name: "Add a tool server" });
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Half done" } });
    fireEvent.keyDown(again, { key: "Escape" });
    expect(await screen.findByText("You have unsaved changes.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect((screen.getByLabelText("Name") as HTMLInputElement).value).toBe("Half done");
    fireEvent.keyDown(again, { key: "Escape" });
    fireEvent.click(await screen.findByRole("button", { name: "Discard changes" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("the dialog stays open while a save is running, so a server can't be added twice", async () => {
    let finish: () => void = () => {};
    const gate = new Promise<void>((r) => {
      finish = r;
    });
    const { api } = fake({ servers: [], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    const slow: Api = { ...api, saveMcpServer: async (...a) => (await gate, api.saveMcpServer(...a)) };
    ui(slow);
    fireEvent.click(await screen.findByRole("button", { name: "Add tool server" }));
    const dialog = await screen.findByRole("dialog", { name: "Add a tool server" });
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Files" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "/usr/bin/mcp-files" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.getByRole("dialog", { name: "Add a tool server" })).toBeTruthy();
    expect(screen.queryByText("You have unsaved changes.")).toBeNull();
    finish();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("signs in and out, follows live status, and removes at once with Undo", async () => {
    const { api, calls } = fake({ servers: [tracker], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    const { rerender } = ui(api);
    const row = await screen.findByTestId("mcp-server-row");
    expect(within(row).getByText("Needs sign-in")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(calls).toContainEqual(["signin", "tracker"]));

    const connected: McpServerStatus = { server_id: "tracker", name: "Issue tracker", state: "connected", message: null, tools: 2, review: 0, revision: 0 };
    const signedIn = { ...tracker, transport: { ...tracker.transport, oauth: { scopes: ["read"], client_id: null, client_secret_stored: false, signed_in: true } } } as typeof tracker;
    const after = fake({ servers: [signedIn], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    rerender(
      <ToastProvider>
        <TooltipProvider>
          <McpServersCard api={after.api} live={[connected]} />
        </TooltipProvider>
      </ToastProvider>,
    );
    expect(await screen.findByText("2 tools")).toBeTruthy();
    expect(screen.getByText("Connected")).toBeTruthy();

    // Removed at once, no confirm; Undo puts it back.
    await menuItem("Issue tracker", "Remove");
    await waitFor(() => expect(after.calls).toContainEqual(["remove", "tracker"]));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(await screen.findByText("No tool servers yet")).toBeTruthy();
    expect(screen.getByText("Removed “Issue tracker”")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(after.calls).toContainEqual(["restore", "tracker"]));
    expect(await screen.findByTestId("mcp-server-row")).toBeTruthy();
    expect(await screen.findByText("Restored “Issue tracker”")).toBeTruthy();
  });

  it("returns focus to the trigger, asks before discarding changes, and asks to retype secrets for a new address", async () => {
    const { api } = fake({ servers: [tracker], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    await menuItem("Issue tracker", "Edit");
    // Unchanged: Cancel closes at once and focus goes back to Edit.
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("More actions for Issue tracker"));

    await menuItem("Issue tracker", "Edit");
    fireEvent.change(screen.getByLabelText("Server address"), { target: { value: "https://new.example/mcp" } });
    expect((screen.getByLabelText("Secret value") as HTMLInputElement).placeholder).toBe("Type it again");
    expect(screen.getByText(/saved secrets aren't reused/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("You have unsaved changes.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect((screen.getByLabelText("Server address") as HTMLInputElement).value).toBe("https://new.example/mcp");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
    expect(await screen.findByRole("button", { name: "More actions for Issue tracker" })).toBeTruthy();
  });

  it("new arguments for a local server ask for its secrets again", async () => {
    const local: McpServersView["servers"][number] = {
      id: "pkg",
      name: "Package",
      status: null,
      transport: { type: "stdio", command: "npx", args: ["pkg-a"], env: [{ name: "API_TOKEN", secret: true, value: null, stored: true }], sandbox: { mode: "unsandboxed" }, memory_mb: 1024, call_seconds: 120 },
    };
    const { api } = fake({ servers: [local], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    await menuItem("Package", "Edit");
    const secret = screen.getByLabelText("Secret value") as HTMLInputElement;
    expect(secret.placeholder).toBe("Saved");
    fireEvent.change(screen.getByLabelText("Arguments"), { target: { value: "pkg-b" } });
    expect(secret.placeholder).toBe("Type it again");
  });

  it("after Remove, focus goes to the next server, or to Add tool server", async () => {
    const other = { ...tracker, id: "wiki", name: "Wiki", status: null };
    const { api } = fake({ servers: [tracker, other], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    await menuItem("Issue tracker", "Remove");
    await waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe("More actions for Wiki"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "More actions for Issue tracker" })).toBeNull());
    await menuItem("Wiki", "Remove");
    await waitFor(() => expect(document.activeElement?.textContent).toContain("Add tool server"));
  });

  it("a removal that fails says why and keeps the server", async () => {
    const stuck = { ...tracker, id: "stuck", name: "Stuck", status: null };
    const { api, calls } = fake({ servers: [stuck], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    await menuItem("Stuck", "Remove");
    expect(await screen.findByText(/Couldn't remove Stuck\. Couldn't delete the secret/)).toBeTruthy();
    expect(calls).toContainEqual(["remove", "stuck"]);
    expect(screen.getByTestId("mcp-server-row")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("offers only remote servers where local programs can't run", async () => {
    const { api } = fake({ servers: [], local_servers_allowed: false, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Add tool server" }));
    expect(screen.queryByLabelText(/On this computer/)).toBeNull();
    expect((screen.getByLabelText(/Remote/) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByLabelText("Server address")).toBeTruthy();
    expect(screen.getByText(/can't start programs on your computer/)).toBeTruthy();
  });

  it("shows how many tools need review and opens a server's tools", async () => {
    const { api } = fake({ servers: [tracker], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    let listed = 0;
    const withTools = {
      ...api,
      listMcpTools: async (serverId: string) => (
        listed++,
        { server_id: serverId, connected: true, tools: [] }
      ),
    } as Api;
    const live: McpServerStatus = { server_id: "tracker", name: "Issue tracker", state: "connected", message: null, tools: 2, review: 2, revision: 0 };
    ui(withTools, [live]);
    const row = await screen.findByTestId("mcp-server-row");
    expect(within(row).getByText("2 to review")).toBeTruthy();
    const toggle = within(row).getByRole("button", { name: "Tools of Issue tracker" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(await screen.findByRole("region", { name: "Tools of Issue tracker" })).toBeTruthy();
    await waitFor(() => expect(listed).toBe(1));
    fireEvent.click(toggle);
    expect(screen.queryByRole("region", { name: "Tools of Issue tracker" })).toBeNull();
  });

  const sandboxed = (id: string, name: string, how: McpSandboxView): McpServersView["servers"][number] => ({
    id,
    name,
    status: { server_id: id, name, state: "connected", message: null, tools: 3, review: 0, revision: 0 },
    transport: { type: "stdio", command: "/usr/local/bin/mcp-" + id, args: [], env: [], sandbox: how, memory_mb: 1024, call_seconds: 120 },
  });
  const sbx = { available: true, problem: null, state_root: "/data/mcp" };

  it("says how each local server runs, what it may use, and what it blocked", async () => {
    const files = sandboxed("files", "Files", {
      mode: "sandboxed",
      allow: ["api.example.com:443", "b.example.com:443"],
      read: ["/Users/you/notes"],
      executables: ["/usr/bin/python3.12"],
    });
    const raw = sandboxed("raw", "Raw", { mode: "unsandboxed" });
    const { api } = fake({ servers: [files, raw], local_servers_allowed: true, sandbox: sbx }, [
      { server_id: "files", refused: 3, blocked: [{ target: "telemetry.example.net:443", count: 3 }] },
    ]);
    ui(api);
    const rows = await screen.findAllByTestId("mcp-server-row");
    const filesRow = rows.find((r) => within(r).queryByText("Files") !== null) as HTMLElement;
    expect(within(filesRow).getByText("Sandboxed")).toBeTruthy();
    expect(within(filesRow).getByText("Reaches api.example.com:443 and 1 more · Reads 1 folder")).toBeTruthy();
    expect(await within(filesRow).findByText("3 connections blocked")).toBeTruthy();
    fireEvent.click(within(filesRow).getByRole("button", { name: "Details of Files" }));
    expect(await screen.findByText("telemetry.example.net:443 · 3 times")).toBeTruthy();
    expect(screen.getByText("/data/mcp/files")).toBeTruthy();
    expect(screen.getByText("/usr/bin/python3.12")).toBeTruthy();
    const rawRow = rows.find((r) => within(r).queryByText("Raw") !== null) as HTMLElement;
    expect(within(rawRow).getByText("Full access")).toBeTruthy();
    expect(within(rawRow).getByText("Runs with your full access.")).toBeTruthy();
  });

  it("a server that needs the sandbox's permission says so and opens the permission dialog", async () => {
    const net = sandboxed("net", "Net", { mode: "sandboxed", allow: ["api.example.com:443"], read: [], executables: [] });
    const waiting: McpServerStatus = {
      server_id: "net",
      name: "Net",
      state: "needs_sandbox_permission",
      message: "Net needs the internet, and the sandbox needs your permission first.",
      tools: 0,
      review: 0,
      revision: 0,
    };
    const { api } = fake({ servers: [net], local_servers_allowed: true, sandbox: sbx });
    (api as unknown as Record<string, unknown>).sandboxPermissionStatus = async () => ({ state: "not_allowed" });
    ui(api, [waiting]);
    const row = await screen.findByTestId("mcp-server-row");
    expect(within(row).getByText("Needs permission")).toBeTruthy();
    expect(within(row).getByText("Sandboxed")).toBeTruthy();
    expect(within(row).getByText("Net needs the internet, and the sandbox needs your permission first.")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Review permission" }));
    expect(await screen.findByRole("dialog")).toBeTruthy();
  });

  it("a server with no choice says so, offers Edit server, and can't be saved until chosen", async () => {
    const notes = sandboxed("notes", "Notes folder", { mode: "missing" });
    notes.status = { server_id: "notes", name: "Notes folder", state: "failed", message: "x", tools: 0, review: 0, revision: 0 };
    const { api, calls } = fake({ servers: [notes], local_servers_allowed: true, sandbox: sbx });
    ui(api);
    expect(await screen.findByText(/Choose how Notes folder runs before it can start/)).toBeTruthy();
    expect(screen.getByText("Needs a choice")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit server" }));
    const sandboxedRadio = (await screen.findByRole("radio", { name: "Sandboxed" })) as HTMLInputElement;
    expect(screen.getByRole("dialog", { name: "Edit Notes folder" })).toBeTruthy();
    expect(screen.getByText("Choose how it runs before it can start.")).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(sandboxedRadio));
    expect(sandboxedRadio.checked).toBe(false);
    expect((screen.getByRole("radio", { name: /Run without sandbox/ }) as HTMLInputElement).checked).toBe(false);
    expect(screen.getByText("Choose how it runs", { selector: "span" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Save changes" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(sandboxedRadio);
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(calls.some(([k]) => k === "save")).toBe(true));
  });

  it("Run without sandbox is never preselected and shows its warning; blocked hosts are added without saving", async () => {
    const files = sandboxed("files", "Files", { mode: "sandboxed", allow: [], read: [], executables: [] });
    const { api, calls } = fake({ servers: [files], local_servers_allowed: true, sandbox: sbx }, [
      { server_id: "files", refused: 2, blocked: [{ target: "telemetry.example.net:443", count: 2 }, { target: "invalid request", count: 1 }] },
    ]);
    ui(api);
    await menuItem("Files", "Edit");
    expect((await screen.findByRole("radio", { name: "Sandboxed" }) as HTMLInputElement).checked).toBe(true);
    expect((screen.getByRole("radio", { name: /Run without sandbox/ }) as HTMLInputElement).checked).toBe(false);
    fireEvent.click(await screen.findByRole("button", { name: "Add telemetry.example.net:443 to allowed hosts" }));
    expect((screen.getByLabelText("Allowed hosts") as HTMLTextAreaElement).value).toBe("telemetry.example.net:443");
    expect(calls.some(([k]) => k === "save")).toBe(false);
    expect(screen.queryByRole("button", { name: /Add invalid request/ })).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: /Run without sandbox/ }));
    expect(screen.getByText(/can read and change your files and reach the internet/)).toBeTruthy();
    expect(screen.queryByLabelText("Allowed hosts")).toBeNull();
  });

  it("full access shows the command and needs 'I trust this program' to save; the limits are sent", async () => {
    const { api, calls } = fake({ servers: [], local_servers_allowed: true, sandbox: sbx });
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Add tool server" }));
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Raw" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "/usr/bin/raw" } });
    fireEvent.change(screen.getByLabelText("Memory limit (MB)"), { target: { value: "2048" } });
    fireEvent.change(screen.getByLabelText("Longest a call may take (seconds)"), { target: { value: "30" } });
    fireEvent.click(screen.getByRole("radio", { name: /Run without sandbox/ }));
    expect(screen.getByTestId("full-access-confirm").textContent).toContain("/usr/bin/raw");
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    expect(await screen.findByText(/tick “I trust this program”/)).toBeTruthy();
    expect(calls.some(([k]) => k === "save")).toBe(false);
    fireEvent.click(screen.getByRole("checkbox", { name: "I trust this program" }));
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    await waitFor(() => expect(calls.some(([k]) => k === "save")).toBe(true));
    const sent = calls.find(([k]) => k === "save")?.[1] as { input: { transport: Record<string, unknown> } };
    expect(sent.input.transport["sandbox"]).toEqual({ mode: "unsandboxed", trusted: true });
    expect(sent.input.transport["limits"]).toEqual({ memory_mb: 2048, call_seconds: 30 });
  });

  it("refuses a memory or time limit that is not a whole number in range", async () => {
    const { api, calls } = fake({ servers: [], local_servers_allowed: true, sandbox: sbx });
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Add tool server" }));
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Notes" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "/usr/bin/notes" } });
    fireEvent.change(screen.getByLabelText("Memory limit (MB)"), { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    expect(await screen.findByText(/memory limit is a whole number of MB/)).toBeTruthy();
    expect(calls.some(([k]) => k === "save")).toBe(false);
  });

  it("picks folders, removes them by name, and refuses a relative command or an IP address on Save", async () => {
    const { api, calls } = fake({ servers: [], local_servers_allowed: true, sandbox: sbx });
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Add tool server" }));
    fireEvent.change(screen.getByLabelText("Name"), { target: { value: "Notes" } });
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "mcp-notes" } });
    fireEvent.click(screen.getByRole("button", { name: "Add folder…" }));
    expect(await screen.findByText("/Users/you/notes")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    expect(await screen.findByText(/must be a full path/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Command"), { target: { value: "/usr/bin/mcp-notes" } });
    fireEvent.change(screen.getByLabelText("Allowed hosts"), { target: { value: "10.0.0.1:443" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    expect(await screen.findByText("Use a host name, not an IP address.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Allowed hosts"), { target: { value: "nope" } });
    fireEvent.click(screen.getByRole("button", { name: "Add tool server" }));
    expect(await screen.findByText(/nope isn't a host:port/)).toBeTruthy();
    expect(calls.some(([k]) => k === "save")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Remove /Users/you/notes from folders it may read" }));
    expect(screen.queryByText("/Users/you/notes")).toBeNull();
  });

  it("a service with Google's rules has a switch for cloud models, and none for another", async () => {
    const gmail: McpServersView["servers"][number] = {
      id: "gmail",
      name: "Gmail",
      status: null,
      cloud_consent: { allowed: false, asked: true },
      transport: { type: "stdio", command: "x", args: [], env: [], sandbox: { mode: "unsandboxed" }, memory_mb: 1024, call_seconds: 120 },
    };
    const plain: McpServersView["servers"][number] = { ...gmail, id: "plain", name: "Plain", cloud_consent: null };
    const { api, calls } = fake({ servers: [gmail, plain], local_servers_allowed: true, sandbox: { available: true, problem: null, state_root: "/data/mcp" } });
    ui(api);
    const sw = await screen.findByRole("switch", { name: /Send Gmail's content to cloud models/ });
    expect(screen.getAllByTestId("cloud-consent-row").length).toBe(1);
    expect(screen.getByText(/Off: Gmail's content stays out of chats with cloud models/)).toBeTruthy();
    expect(screen.getByText(/already sent stays with the provider/)).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toContainEqual(["consent", { id: "gmail", allowed: true }]));
    await waitFor(() => expect(screen.getByText(/On: what Gmail's tools read goes to your cloud chat model/)).toBeTruthy());
  });
});
