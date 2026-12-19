// "Set as default" on a model row: named button for one task, one menu for several.
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ModelCatalog, SlotInfo } from "../ipc/types";
import { DefaultsContext, SetDefault } from "./SetDefault";

afterEach(cleanup);

const slot = (slot_id: string, label: string, capability: "chat" | "embedding"): SlotInfo =>
  ({ slot_id, label, description: "", capability }) as SlotInfo;

function catalog(
  slots: Record<string, string>,
  caps: ("chat" | "embedding")[] = ["chat"],
  source: "local" | "byok" = "local",
): ModelCatalog {
  return {
    models: [{ model_ref: "local:m", label: "M", source, capabilities: caps, available: true, note: null }],
    slots: [slot("chat", "Chat", "chat"), slot("fast", "Background", "chat"), slot("embed", "Project search", "embedding")],
    settings: { slots },
    providers: [],
  } as unknown as ModelCatalog;
}

function ui(c: ModelCatalog, chosen: string[]) {
  return render(
    <DefaultsContext.Provider value={{ catalog: c, setDefault: (s, ref) => void chosen.push(`${s.slot_id} ${ref}`) }}>
      <SetDefault modelRef="local:m" name="Qwen3 8B" />
    </DefaultsContext.Provider>,
  );
}

describe("SetDefault", () => {
  it("a row can name the menu for what it does (provider rows: Default for…); the menu and its items are the same", async () => {
    const chosen: string[] = [];
    render(
      <DefaultsContext.Provider value={{ catalog: catalog({}), setDefault: (s, ref) => void chosen.push(`${s.slot_id} ${ref}`) }}>
        <SetDefault modelRef="local:m" name="Qwen3 8B" menuLabel="Default for…" />
      </DefaultsContext.Provider>,
    );
    const trigger = screen.getByRole("button", { name: "Default for… (Qwen3 8B)" });
    expect(trigger.textContent).toBe("Default for…");
    expect(screen.queryByRole("button", { name: /Set as default/ })).toBeNull();
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual(["Chat", "Background"]);
    fireEvent.click(items[0]!);
    expect(chosen).toEqual(["chat local:m"]);
  });

  it("two tasks left: one 'Set as default' menu, not two identical buttons", async () => {
    const chosen: string[] = [];
    ui(catalog({}), chosen);
    expect(screen.getAllByRole("button")).toHaveLength(1);
    const trigger = screen.getByRole("button", { name: "Set as default (Qwen3 8B)" });
    expect(trigger.textContent).toBe("Set as default");
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    expect(items.map((i) => i.textContent)).toEqual(["Chat", "Background"]);
    fireEvent.click(items[1]!);
    expect(chosen).toEqual(["fast local:m"]);
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  });

  it("one task left: a button that names it, next to the badge for the one already set", () => {
    const chosen: string[] = [];
    ui(catalog({ chat: "local:m" }), chosen);
    expect(screen.getByText("Default for new chats")).toBeTruthy();
    const b = screen.getByRole("button", { name: "Use for Background (Qwen3 8B)" });
    expect(b.textContent).toBe("Use for Background");
    fireEvent.click(b);
    expect(chosen).toEqual(["fast local:m"]);
  });

  it("an embedding model offers Project search only", () => {
    ui(catalog({}, ["embedding"]), []);
    expect(screen.getByRole("button", { name: "Use for Project search (Qwen3 8B)" })).toBeTruthy();
  });

  it("all tasks set: badges only, no buttons", () => {
    ui(catalog({ chat: "local:m", fast: "local:m" }), []);
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(screen.getByText("Default for Background")).toBeTruthy();
  });

  it("the first-run tour can point at the control that sets Chat: the menu, the named button, and not once Chat is set", () => {
    const mark = (c: ModelCatalog) => {
      const r = ui(c, []);
      const out = document.querySelectorAll('[data-tour="choose-model"]').length;
      r.unmount();
      return out;
    };
    expect(mark(catalog({}))).toBe(1);
    expect(mark(catalog({ fast: "local:m" }))).toBe(1);
    expect(mark(catalog({ chat: "local:m" }))).toBe(0);
  });

  it("the mark says which control it is, so the coachmark can name it: Use for Chat is a button, Set as default a menu", () => {
    const form = (c: ModelCatalog) => {
      const r = ui(c, []);
      const out = document.querySelector('[data-tour="choose-model"]')?.getAttribute("data-tour-control") ?? null;
      r.unmount();
      return out;
    };
    // Chat and Background are open: the menu. Only Chat open: the named button. Chat set: no mark.
    expect(form(catalog({}))).toBe("menu");
    expect(form(catalog({ fast: "local:m" }))).toBe("button");
    expect(form(catalog({ chat: "local:m" }))).toBeNull();
  });

  it("the menu works from the keyboard: arrows move, Esc closes it, focus returns to the trigger", async () => {
    const chosen: string[] = [];
    ui(catalog({}), chosen);
    const trigger = screen.getByRole("button", { name: "Set as default (Qwen3 8B)" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    await waitFor(() => expect(document.activeElement).toBe(items[0]));
    fireEvent.keyDown(items[0]!, { key: "ArrowDown" });
    await waitFor(() => expect(document.activeElement).toBe(items[1]));
    fireEvent.keyDown(items[1]!, { key: "ArrowUp" });
    await waitFor(() => expect(document.activeElement).toBe(items[0]));
    fireEvent.keyDown(items[0]!, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(chosen).toEqual([]);
  });

  it("Enter on the highlighted item chooses it", async () => {
    const chosen: string[] = [];
    ui(catalog({}), chosen);
    const trigger = screen.getByRole("button", { name: "Set as default (Qwen3 8B)" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    fireEvent.keyDown(items[0]!, { key: "ArrowDown" });
    await waitFor(() => expect(document.activeElement).toBe(items[1]));
    fireEvent.keyDown(items[1]!, { key: "Enter" });
    expect(chosen).toEqual(["fast local:m"]);
  });

  it("a chat model is offered Chat and Background, never Project search", async () => {
    ui(catalog({}, ["chat"]), []);
    const trigger = screen.getByRole("button", { name: "Set as default (Qwen3 8B)" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    expect((await screen.findAllByRole("menuitem")).map((i) => i.textContent)).toEqual(["Chat", "Background"]);
    expect(screen.queryByRole("menuitem", { name: "Project search" })).toBeNull();
  });

  it("Project search is for models on this device: an embedding model from a provider gets no control", () => {
    ui(catalog({}, ["embedding"], "byok"), []);
    expect(screen.queryAllByRole("button")).toHaveLength(0);
  });
});

