import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { createMockApi } from "../ipc/mock";
import type { ModelCatalog, ModelOption } from "../ipc/types";
import { pickerGroups } from "./ChatModelPicker";
import { ProviderModels } from "./ProviderModels";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const model = (id: string, extra: Partial<ModelOption> = {}): ModelOption => ({
  model_ref: `byok:openai:${id}`,
  label: `OpenAI · ${id}`,
  source: "byok",
  capabilities: ["chat"],
  available: true,
  note: null,
  thinking_levels: [],
  thinking_always_on: false,
  off: false,
  dated_of: null,
  ...extra,
});
const off = (id: string, extra: Partial<ModelOption> = {}) => model(id, { available: false, off: true, note: "Turned off", ...extra });

async function setup(models: ModelOption[], opts: { slots?: Record<string, string>; uses?: Record<string, number> } = {}) {
  const api = createMockApi();
  await api.setProviderKey("openai", "sk-test");
  const base = await api.listModels();
  let current: ModelCatalog = {
    ...base,
    models,
    settings: { ...base.settings, slots: opts.slots ?? {} },
  };
  vi.spyOn(api, "modelUses").mockResolvedValue(opts.uses ?? {});
  const set = vi.spyOn(api, "setModelsOn").mockImplementation(async (refs, on) => {
    current = {
      ...current,
      models: current.models.map((m) =>
        refs.includes(m.model_ref) ? { ...m, available: on, off: !on, note: on ? null : "Turned off" } : m,
      ),
    };
    return null;
  });
  vi.spyOn(api, "listModels").mockImplementation(async () => current);
  const provider = base.providers.find((p) => p.id === "openai")!;
  function Harness() {
    const [c, setC] = useState(current);
    return <ProviderModels api={api as Api} catalog={c} provider={provider} onCatalog={setC} searchNote="Note." />;
  }
  render(
    <ToastProvider>
      <Harness />
    </ToastProvider>,
  );
  return { api, set };
}

describe("ProviderModels (#1964)", () => {
  it("each model has its own switch, on by default; off hides Search the web and says it isn't offered", async () => {
    const { set } = await setup([model("gpt-4.1"), model("gpt-4o")]);
    const sw = await screen.findByRole("switch", { name: "Use gpt-4.1" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("switch", { name: "Search the web with gpt-4.1" })).toBeTruthy();
    expect(screen.getByText("2 models · 2 on")).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(set).toHaveBeenCalledWith(["byok:openai:gpt-4.1"], false));
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use gpt-4.1" }).getAttribute("aria-checked")).toBe("false"));
    expect(screen.queryByRole("switch", { name: "Search the web with gpt-4.1" })).toBeNull();
    expect(screen.getByText("Off: not offered in chats.")).toBeTruthy();
    expect(screen.getByText("2 models · 1 on")).toBeTruthy();
  });

  it("turning off a model in use asks first, says what happens, and Keep on changes nothing", async () => {
    const { set } = await setup([model("gpt-4.1")], {
      slots: { chat: "byok:openai:gpt-4.1", fast: "byok:openai:gpt-4.1" },
      uses: { "byok:openai:gpt-4.1": 3 },
    });
    expect(await screen.findByText("Used in 3 chats")).toBeTruthy();
    expect(screen.getByText("New chats")).toBeTruthy();
    expect(screen.getByText("Background jobs")).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: "Use gpt-4.1" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Turn off gpt-4.1?" });
    expect(within(dialog).getByText(/New chats will ask you to choose a model/)).toBeTruthy();
    expect(within(dialog).getByText(/They wait, with a message/)).toBeTruthy();
    expect(within(dialog).getByText(/when you next send in one, it asks you to choose another model/)).toBeTruthy();
    expect(within(dialog).getByText("Almend never puts another model in its place.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Keep on" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(set).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("switch", { name: "Use gpt-4.1" }));
    const again = await screen.findByRole("alertdialog");
    const confirm = within(again).getByRole("button", { name: "Turn off" }) as HTMLButtonElement;
    // The confirm button arms after a moment, so a held key can't press it.
    await waitFor(() => expect(confirm.disabled).toBe(false));
    await act(async () => fireEvent.click(confirm));
    await waitFor(() => expect(set).toHaveBeenCalledWith(["byok:openai:gpt-4.1"], false));
  });

  it("dated versions sit in their model's group with their own switches; a search for one opens the group", async () => {
    const dated = { dated_of: "byok:openai:gpt-4.1" };
    await setup([model("gpt-4.1"), model("gpt-4.1-2025-04-14", dated), off("gpt-4.1-2025-09-01", dated), model("o3")]);
    const toggle = await screen.findByRole("button", { name: "2 dated versions · 1 on" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("switch", { name: "Use gpt-4.1-2025-04-14" })).toBeNull();
    fireEvent.click(toggle);
    expect(screen.getByRole("switch", { name: "Use gpt-4.1-2025-04-14" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("switch", { name: "Use gpt-4.1-2025-09-01" }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    fireEvent.change(screen.getByLabelText("Find a model"), { target: { value: "09-01" } });
    expect(screen.getByRole("switch", { name: "Use gpt-4.1-2025-09-01" })).toBeTruthy();
    expect(screen.queryByRole("switch", { name: "Use gpt-4.1-2025-04-14" })).toBeNull();
    expect(screen.queryByRole("switch", { name: "Use o3" })).toBeNull();
    expect(screen.getByText("1 model shown · 0 on")).toBeTruthy();
  });

  it("Turn all acts on the models a search shows; a search that finds nothing says so and can be cleared", async () => {
    const { set } = await setup([off("gpt-4.1-mini"), off("o4-mini"), off("gpt-4o")]);
    fireEvent.change(await screen.findByLabelText("Find a model"), { target: { value: "mini" } });
    fireEvent.click(screen.getByRole("button", { name: "Turn on 2 shown" }));
    await waitFor(() => expect(set).toHaveBeenCalledWith(["byok:openai:gpt-4.1-mini", "byok:openai:o4-mini"], true));
    fireEvent.change(screen.getByLabelText("Find a model"), { target: { value: "mini-x" } });
    expect(screen.getByText("No model matches ‘mini-x’.")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Turn all on" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(screen.getByText("3 models · 2 on")).toBeTruthy();
  });

  it("Turn all off with models in use offers to turn off only those not in use", async () => {
    const { set } = await setup([model("gpt-4.1"), model("gpt-4o"), model("o3")], { slots: { chat: "byok:openai:gpt-4.1" } });
    fireEvent.click(await screen.findByRole("button", { name: "Turn all off" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Turn off 3 models?" });
    await act(async () => fireEvent.click(within(dialog).getByRole("button", { name: "Turn off the 2 not in use" })));
    await waitFor(() => expect(set).toHaveBeenCalledWith(["byok:openai:gpt-4o", "byok:openai:o3"], false));
  });
});

describe("ProviderModels: counts, groups and focus (#1964)", () => {
  it("Turn on N shown counts only the models it will turn on", async () => {
    const { set } = await setup([model("gpt-4.1-mini"), off("o4-mini"), off("o3-mini")]);
    fireEvent.change(await screen.findByLabelText("Find a model"), { target: { value: "mini" } });
    const on = screen.getByRole("button", { name: "Turn on 2 shown" });
    expect(screen.getByRole("button", { name: "Turn off 1 shown" })).toBeTruthy();
    fireEvent.click(on);
    await waitFor(() => expect(set).toHaveBeenCalledWith(["byok:openai:o4-mini", "byok:openai:o3-mini"], true));
  });

  it("the dated versions' button controls their list", async () => {
    await setup([model("gpt-4.1"), model("gpt-4.1-2025-04-14", { dated_of: "byok:openai:gpt-4.1" })]);
    const toggle = await screen.findByRole("button", { name: "1 dated version · 1 on" });
    const list = document.getElementById(toggle.getAttribute("aria-controls")!);
    expect(list?.getAttribute("aria-label")).toBe("Dated versions of gpt-4.1");
    expect(list?.hidden).toBe(true);
    fireEvent.click(toggle);
    expect(list?.hidden).toBe(false);
  });

  it("closing the turn-off dialog puts focus back on the model's switch", async () => {
    await setup([model("gpt-4.1")], { slots: { chat: "byok:openai:gpt-4.1" } });
    const sw = await screen.findByRole("switch", { name: "Use gpt-4.1" });
    fireEvent.click(sw);
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Keep on" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("switch", { name: "Use gpt-4.1" })));
  });
});

describe("pickers leave out a model turned off (#1964)", () => {
  it("is not in the chat's menu, except as the chat's own model, marked", async () => {
    const api = createMockApi();
    const base = await api.listModels();
    const c: ModelCatalog = { ...base, models: [model("gpt-4.1"), off("gpt-4o")] };
    const refs = (g: ReturnType<typeof pickerGroups>) => g.flatMap((x) => x.options.map((o) => o.ref));
    expect(refs(pickerGroups(c, null))).toEqual(["byok:openai:gpt-4.1"]);
    const own = pickerGroups(c, null, "byok:openai:gpt-4o").flatMap((g) => g.options);
    const row = own.find((o) => o.ref === "byok:openai:gpt-4o")!;
    expect(row.available).toBe(false);
    expect(row.offNote).toBe("Turned off");
  });
});
