import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ModelCatalog, RemoteServerStatus, RemoteServerView } from "../ipc/types";
import { RemoteServersCard } from "./RemoteServers";
import { DefaultsContext } from "./SetDefault";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const ollama: RemoteServerView = {
  id: "ollama",
  name: "Ollama",
  base_url: "http://localhost:11434/v1",
  key: "none",
  address: { place: "this_computer", named: false },
  forwards: null,
  models: [
    { id: "qwen3:8b", model_ref: "remote:ollama:qwen3:8b", embedding: false, tool_support: "supported", tool_support_reported: true, ollama_cloud: false, ollama_unchecked: false },
    { id: "tiny", model_ref: "remote:ollama:tiny", embedding: false, tool_support: "unsupported", tool_support_reported: true, ollama_cloud: false, ollama_unchecked: false },
    { id: "mystery", model_ref: "remote:ollama:mystery", embedding: false, tool_support: "unknown", tool_support_reported: false, ollama_cloud: false, ollama_unchecked: false },
    { id: "nomic-embed-text", model_ref: "remote:ollama:nomic-embed-text", embedding: true, tool_support: "unsupported", tool_support_reported: true, ollama_cloud: false, ollama_unchecked: false },
  ],
};

function fake(statuses: RemoteServerStatus[] = [{ state: "connected", models: 4 }]) {
  let servers: RemoteServerView[] = [];
  let removed: RemoteServerView | null = null;
  const calls: unknown[][] = [];
  const queue = [...statuses];
  const fail = { forwards: false, update: false };
  const catalog = (): ModelCatalog => ({
    slots: [],
    models: [],
    providers: [],
    remote_servers: servers,
    local_models: [],
    key_store: "memory",
    keychain: { state: "ok" },
    settings: { slots: {}, telemetry_enabled: false },
    chat_model: null,
    models_without_tools: [],
    compute: null,
  });
  const api = {
    freePlanPresets: async () => [],
    serverAddress: async (url: string) => {
      const host = new URL(url).hostname;
      if (host === "localhost") return { place: "this_computer", named: false };
      if (host.endsWith(".local")) return { place: "network", named: true };
      return { place: "cloud", named: false };
    },
    setRemoteServerForwards: async (id: string, forwards: boolean) => {
      calls.push(["forwards", id, forwards]);
      if (fail.forwards) throw { code: "io", message: "disk full" };
      servers = servers.map((s) => (s.id === id ? { ...s, forwards } : s));
      return catalog();
    },
    updateRemoteServer: async (id: string, name: string, key: string | null, removeKey: boolean) => {
      calls.push(["update", id, name, key, removeKey]);
      if (fail.update) throw { code: "server_unreachable", message: "Couldn't list the server's models. The key was refused." };
      servers = servers.map((s) =>
        s.id === id ? { ...s, name: name.trim() || s.name, key: key !== null ? "saved" : removeKey ? "none" : s.key } : s,
      );
      return catalog();
    },
    addRemoteServer: async (name: string, url: string, key: string | null, forwards: boolean | null) => {
      calls.push(["add", name, url, key, forwards]);
      if (url.startsWith("http://api.")) {
        throw { code: "invalid", message: "api.example.com isn't on this computer or your local network, so it needs https://." };
      }
      servers = [ollama];
      return catalog();
    },
    refreshRemoteServer: async (id: string) => {
      calls.push(["refresh", id]);
      return catalog();
    },
    removeRemoteServer: async (id: string) => {
      calls.push(["remove", id]);
      removed = servers.find((s) => s.id === id) ?? null;
      servers = [];
      return catalog();
    },
    restoreRemoteServer: async (id: string) => {
      calls.push(["restore", id]);
      if (removed !== null) servers = [removed];
      return catalog();
    },
    modelContext: async () => ({ tokens: 32768, source: "provider" }) as const,
    checkRemoteServer: async (id: string) => {
      calls.push(["check", id]);
      return queue.length > 1 ? queue.shift()! : queue[0]!;
    },
    setRemoteModelTools: async (id: string, model: string, on: boolean) => {
      calls.push(["tools", id, model, on]);
      servers = [
        {
          ...ollama,
          models: ollama.models.map((m) => (m.id === model ? { ...m, tool_support: on ? "supported" : "unsupported" } : m)),
        },
      ];
      return catalog();
    },
  } as unknown as Api;
  return { api, calls, catalog, fail, add: (s: RemoteServerView = ollama) => (servers = [s]) };
}

function Harness({ api, initial }: { api: Api; initial: ModelCatalog }) {
  const [c, setC] = useState(initial);
  return (
    <TooltipProvider>
      <ToastProvider>
        <RemoteServersCard api={api} catalog={c} onCatalog={setC} />
      </ToastProvider>
    </TooltipProvider>
  );
}

/** Opens a server's models dialog from its row icon and returns the dialog. */
function openModels(name: string): HTMLElement {
  fireEvent.click(screen.getByRole("button", { name: `Models of ${name}` }));
  return screen.getByRole("dialog", { name: `Models of ${name}` });
}

describe("RemoteServersCard", () => {
  it("starts empty, opens the form from Add model server, and shows tool support per model", async () => {
    const f = fake();
    render(<Harness api={f.api} initial={f.catalog()} />);
    expect(screen.getByText("No model servers yet")).toBeTruthy();
    expect(screen.queryByLabelText("Address")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Add model server" }));
    // The form opens in a dialog.
    expect(within(screen.getByRole("dialog", { name: "Add model server" })).getByLabelText("Address")).toBeTruthy();

    // A remote http address is refused, with the reason under the field.
    fireEvent.change(screen.getByLabelText("Address"), { target: { value: "http://api.example.com" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByText(/needs https:\/\//)).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Address"), { target: { value: "http://localhost:11434" } });
    fireEvent.change(screen.getByLabelText("Name (optional)"), { target: { value: "Ollama" } });
    fireEvent.change(screen.getByLabelText("API key (optional)"), { target: { value: "  " } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    const server = await screen.findByTestId("remote-server");
    expect(f.calls[1]).toEqual(["add", "Ollama", "http://localhost:11434", null, null]);
    // The form closes after adding; the server is checked once.
    await waitFor(() => expect(screen.queryByLabelText("Address")).toBeNull());
    expect(await within(server).findByText("Connected")).toBeTruthy();
    expect(f.calls.filter((c) => c[0] === "check")).toEqual([["check", "ollama"]]);
    expect(within(server).getByText(/http:\/\/localhost:11434\/v1 · 4 models/)).toBeTruthy();

    // The models open in a dialog from the row's Models icon.
    const models = openModels("Ollama");
    const row = (id: string) => models.querySelector(`[data-model="${id}"]`) as HTMLElement;
    expect(within(row("qwen3:8b")).getByText("Tool calls")).toBeTruthy();
    expect(within(row("tiny")).getByText("No tool calls")).toBeTruthy();
    expect(within(row("nomic-embed-text")).getByText("Embeddings")).toBeTruthy();
    // Only the model whose server doesn't say gets a switch, and it starts off.
    const sw = within(row("mystery")).getByRole("switch", { name: "mystery: tool calls" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(models.querySelectorAll('[role="switch"]').length).toBe(1);
    fireEvent.click(sw);
    await waitFor(() => expect(f.calls.at(-1)).toEqual(["tools", "ollama", "mystery", true]));
    await waitFor(() =>
      expect(within(row("mystery")).getByRole("switch").getAttribute("aria-checked")).toBe("true"),
    );
    // The data-flow sentence is said once for the card, not per server or field.
    expect(screen.getAllByText(/are sent\s+to that server/).length).toBe(1);
  });

  it("closes the add dialog on Cancel without adding, and clears what was typed", async () => {
    const f = fake();
    render(<Harness api={f.api} initial={f.catalog()} />);
    fireEvent.click(screen.getByRole("button", { name: "Add model server" }));
    const dialog = screen.getByRole("dialog", { name: "Add model server" });
    fireEvent.change(within(dialog).getByLabelText("API key (optional)"), { target: { value: "sk-secret" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(f.calls.some((c) => c[0] === "add")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Add model server" }));
    expect((screen.getByLabelText("API key (optional)") as HTMLInputElement).value).toBe("");
  });

  it("shows Unreachable with Retry, and Needs key", async () => {
    const f = fake([
      { state: "unreachable", message: "Couldn't connect." },
      { state: "needs_key", message: "The server needs a key." },
    ]);
    f.add();
    render(<Harness api={f.api} initial={f.catalog()} />);
    expect(await screen.findByText("Unreachable")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Needs key")).toBeTruthy();
    expect(f.calls.filter((c) => c[0] === "check").length).toBe(2);
  });

  it("removes at once with Undo, and refreshes", async () => {
    const f = fake();
    f.add();
    render(<Harness api={f.api} initial={f.catalog()} />);
    fireEvent.click(screen.getByRole("button", { name: "Refresh Ollama" }));
    await waitFor(() => expect(f.calls).toContainEqual(["refresh", "ollama"]));
    fireEvent.click(screen.getByRole("button", { name: "Remove Ollama" }));
    // No confirm dialog: it's gone, with Undo on the toast.
    await waitFor(() => expect(screen.queryByTestId("remote-server")).toBeNull());
    expect(screen.queryByRole("alertdialog")).toBeNull();
    const undo = await screen.findByRole("button", { name: "Undo" });
    await act(async () => {
      fireEvent.click(undo);
    });
    await waitFor(() => expect(f.calls).toContainEqual(["restore", "ollama"]));
    expect(await screen.findByTestId("remote-server")).toBeTruthy();
  });

  it("asks whether a local server passes requests on, only for a local address", async () => {
    const f = fake();
    render(<Harness api={f.api} initial={f.catalog()} />);
    fireEvent.click(screen.getByRole("button", { name: "Add model server" }));
    fireEvent.change(screen.getByLabelText("Address"), { target: { value: "https://api.example.com" } });
    await waitFor(() => expect(screen.queryByTestId("forwarding-question")).toBeNull());
    fireEvent.change(screen.getByLabelText("Address"), { target: { value: "http://studio.local:11434" } });
    const q = await screen.findByTestId("forwarding-question");
    const no = within(q).getByRole("radio", { name: /No, it answers by itself/ }) as HTMLInputElement;
    const yes = within(q).getByRole("radio", { name: /Yes, it passes them on/ }) as HTMLInputElement;
    expect(no.checked || yes.checked).toBe(false);
    expect(within(q).getByText(/Not sure\? Leave it/)).toBeTruthy();
    expect(screen.queryByTestId("named-host-help")).toBeNull();
    fireEvent.click(no);
    expect((await screen.findByTestId("named-host-help")).textContent).toContain("studio.local");
    // Another address asks again.
    fireEvent.change(screen.getByLabelText("Address"), { target: { value: "http://localhost:11434" } });
    await waitFor(() =>
      expect((screen.getByRole("radio", { name: /No, it answers by itself/ }) as HTMLInputElement).checked).toBe(false),
    );
    fireEvent.change(screen.getByLabelText("Address"), { target: { value: "http://studio.local:11434" } });
    await waitFor(() =>
      expect((screen.getByRole("radio", { name: /No, it answers by itself/ }) as HTMLInputElement).checked).toBe(false),
    );
    fireEvent.click(screen.getByRole("radio", { name: /No, it answers by itself/ }));
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(f.calls[0]).toEqual(["add", "", "http://studio.local:11434", null, false]));
  });

  it("shows where a server answers, and Answer, Change and a failed save", async () => {
    const f = fake();
    f.add();
    render(<Harness api={f.api} initial={f.catalog()} />);
    const server = await screen.findByTestId("remote-server");
    expect(within(server).getByText("Not answered")).toBeTruthy();
    expect(within(server).getByText(/treats it as a cloud service\. Answer to change that/)).toBeTruthy();

    fireEvent.click(within(server).getByRole("button", { name: "Answer for Ollama" }));
    let dialog = await screen.findByTestId("forwarding-dialog");
    const save = within(dialog).getByRole("button", { name: "Save" });
    expect((save as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(within(dialog).getByRole("radio", { name: /No, it answers by itself/ }));
    expect(within(dialog).getByText(/goes to a local server without asking/)).toBeTruthy();
    fireEvent.click(save);
    await waitFor(() => expect(screen.queryByTestId("forwarding-dialog")).toBeNull());
    expect(f.calls).toContainEqual(["forwards", "ollama", false]);
    expect(await within(server).findByText("On this computer")).toBeTruthy();
    const change = within(server).getByRole("button", { name: "Settings of Ollama" });
    await waitFor(() => expect(document.activeElement).toBe(change));
    expect(screen.getByTestId("forwarding-announce").textContent).toBe("Ollama: On this computer");

    // A failed save keeps the dialog and the previous answer. The settings dialog asks it again.
    f.fail.forwards = true;
    fireEvent.click(change);
    dialog = await screen.findByTestId("server-settings-dialog");
    expect((within(dialog).getByRole("radio", { name: /No, it answers by itself/ }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(dialog).getByRole("radio", { name: /Yes, it passes them on/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("disk full")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(within(server).getByText("On this computer")).toBeTruthy();
  });

  it("renames a server and replaces or removes its key in its settings", async () => {
    const f = fake();
    f.add({ ...ollama, key: "saved", forwards: false });
    render(<Harness api={f.api} initial={f.catalog()} />);
    const server = await screen.findByTestId("remote-server");
    fireEvent.click(within(server).getByRole("button", { name: "Settings of Ollama" }));
    let dialog = await screen.findByTestId("server-settings-dialog");
    const key = within(dialog).getByLabelText("New API key") as HTMLInputElement;
    expect(key.type).toBe("password");
    expect(key.value).toBe("");
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Studio" } });
    fireEvent.change(key, { target: { value: "sk-new" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("server-settings-dialog")).toBeNull());
    expect(f.calls).toContainEqual(["update", "ollama", "Studio", "sk-new", false]);
    // The forwarding answer didn't change, so it isn't saved again.
    expect(f.calls.some((c) => c[0] === "forwards")).toBe(false);
    expect(await within(server).findByText(/Studio/)).toBeTruthy();

    // Remove the key: the key field is emptied and disabled.
    fireEvent.click(within(server).getByRole("button", { name: "Settings of Studio" }));
    dialog = await screen.findByTestId("server-settings-dialog");
    fireEvent.click(within(dialog).getByRole("switch", { name: /Remove the key/ }));
    expect((within(dialog).getByLabelText("New API key") as HTMLInputElement).disabled).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(f.calls).toContainEqual(["update", "ollama", "Studio", null, true]));
  });

  it("keeps the settings dialog and says why when a new key is refused; no Remove for a free plan", async () => {
    const f = fake();
    f.add({ ...ollama, key: "saved", forwards: false, preset: "openrouter-free" });
    f.fail.update = true;
    render(<Harness api={f.api} initial={f.catalog()} />);
    const server = await screen.findByTestId("remote-server");
    fireEvent.click(within(server).getByRole("button", { name: "Settings of Ollama" }));
    const dialog = await screen.findByTestId("server-settings-dialog");
    expect(within(dialog).queryByRole("switch", { name: /Remove the key/ })).toBeNull();
    fireEvent.change(within(dialog).getByLabelText("New API key"), { target: { value: "bad" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/The key was refused/)).toBeTruthy();
    expect(screen.getByTestId("server-settings-dialog")).toBeTruthy();
  });

  it("after a save that half failed, Save again sends only what's left", async () => {
    const f = fake();
    f.add({ ...ollama, key: "saved", forwards: false });
    f.fail.forwards = true;
    render(<Harness api={f.api} initial={f.catalog()} />);
    const server = await screen.findByTestId("remote-server");
    fireEvent.click(within(server).getByRole("button", { name: "Settings of Ollama" }));
    const dialog = await screen.findByTestId("server-settings-dialog");
    fireEvent.change(within(dialog).getByLabelText("Name"), { target: { value: "Studio" } });
    fireEvent.change(within(dialog).getByLabelText("New API key"), { target: { value: "sk-new" } });
    fireEvent.click(within(dialog).getByRole("radio", { name: /Yes, it passes them on/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/The name and key are saved, but not the answer\. disk full/)).toBeTruthy();
    expect((within(dialog).getByLabelText("New API key") as HTMLInputElement).value).toBe("");
    f.fail.forwards = false;
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByTestId("server-settings-dialog")).toBeNull());
    expect(f.calls.filter((c) => c[0] === "update")).toHaveLength(1);
    expect(f.calls.filter((c) => c[0] === "forwards")).toHaveLength(2);
  });

  it("marks Ollama's cloud models and a cloud server", async () => {
    const f = fake();
    f.add({
      ...ollama,
      address: { place: "cloud", named: false },
      models: [{ ...ollama.models[0]!, id: "gpt-oss:120b-cloud", ollama_cloud: true }],
    });
    render(<Harness api={f.api} initial={f.catalog()} />);
    const server = await screen.findByTestId("remote-server");
    expect(within(server).getByText("Cloud")).toBeTruthy();
    expect(within(server).queryByRole("button", { name: /Answer for/ })).toBeNull();
    const models = openModels("Ollama");
    expect(within(models).getByText("Ollama cloud")).toBeTruthy();
    expect(within(models).getByText("Ollama runs this model on its cloud.")).toBeTruthy();
  });

  it("closes the models dialog on Escape", async () => {
    const f = fake();
    f.add(ollama);
    render(<Harness api={f.api} initial={f.catalog()} />);
    await screen.findByTestId("remote-server");
    const models = openModels("Ollama");
    // One Esc is enough: focus doesn't start on Close, whose tooltip would take the first.
    fireEvent.keyDown(models, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Models of Ollama" })).toBeNull());
  });

  it("counts an Ollama model it couldn't check as cloud", async () => {
    const f = fake();
    f.add({ ...ollama, models: [{ ...ollama.models[0]!, ollama_unchecked: true }] });
    render(<Harness api={f.api} initial={f.catalog()} />);
    const server = await screen.findByTestId("remote-server");
    expect(server).toBeTruthy();
    const models = openModels("Ollama");
    expect(within(models).getByText("Not checked")).toBeTruthy();
    expect(within(models).getByText(/so it treats it as cloud/)).toBeTruthy();
  });

  it("a model server's chat model has one Set as default menu (Chat, Background); an embedding model gets none", async () => {
    const f = fake();
    f.add();
    const chosen: string[] = [];
    const base = f.catalog();
    const slot = (slot_id: string, label: string, capability: "chat" | "embedding") => ({ slot_id, label, description: "", capability });
    const model = (m: (typeof ollama.models)[number]) => ({
      model_ref: m.model_ref,
      label: m.id,
      source: "remote",
      capabilities: [m.embedding ? "embedding" : "chat"],
      available: true,
      note: null,
    });
    const catalog = {
      ...base,
      slots: [slot("chat", "Chat", "chat"), slot("fast", "Background", "chat"), slot("embed", "Project search", "embedding")],
      models: ollama.models.map(model),
    } as unknown as ModelCatalog;
    render(
      <DefaultsContext.Provider value={{ catalog, setDefault: (s, ref) => void chosen.push(`${s.slot_id} ${ref}`) }}>
        <Harness api={f.api} initial={catalog} />
      </DefaultsContext.Provider>,
    );
    const server = await screen.findByTestId("remote-server");
    expect(await within(server).findByText("Connected")).toBeTruthy();
    const models = openModels("Ollama");
    const row = (id: string) => models.querySelector(`[data-model="${id}"]`) as HTMLElement;
    const chat = row("qwen3:8b");
    const embed = row("nomic-embed-text");
    expect(within(embed).queryAllByRole("button", { name: /default|Use for/ })).toHaveLength(0);
    const trigger = within(chat).getByRole("button", { name: "Set as default (qwen3:8b)" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual(["Chat", "Background"]);
    fireEvent.click(items[0]!);
    expect(chosen).toEqual(["chat remote:ollama:qwen3:8b"]);
  });
});

