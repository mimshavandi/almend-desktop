import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { ChatModelPicker } from "./ChatModelPicker";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

/** Types into the picker's search; the matches come up as one flat list. */
const searchFor = (_menu: HTMLElement, text: string) =>
  fireEvent.change(screen.getByRole("combobox", { name: "Search models" }), { target: { value: text } });

/** What a real file row carries besides its name: its size and the fit estimate (#1726). */
const FILE = { size: 4e9, params_b: 7, fit: { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 5e9, n_ctx: 4096, split: false } };

const LONG = "NVIDIA-Nemotron-3-Nano-Omni-30B-A3B-Reasoning-GGUF";

function catalog(): ModelCatalog {
  const m = (ref: string, label: string) => ({
    model_ref: ref,
    label,
    source: "hf",
    capabilities: ["chat"],
    available: true,
    note: null,
  });
  return {
    models: [m("local:long", `${LONG} · IQ4_NL`), m("local:short", "Phi-4-mini · Q4_K_M")],
    compute: null,
    providers: [],
    remote_servers: [],
    local_models: [],
  } as unknown as ModelCatalog;
}

describe("ChatModelPicker long names (#1049)", () => {
  it("puts a file name with no spaces in a label that can shrink and wrap", async () => {
    render(
      <TooltipProvider>
        <ChatModelPicker
          catalog={catalog()}
          presets={null}
          model="local:short"
          defaultModel={null}
          streaming={false}
          limited={{}}
          open
          onOpenChange={() => {}}
          onPick={() => {}}
          onSetDefault={() => {}}
          backgroundModel={null}
          onSetBackground={() => {}}
          onSetUp={() => {}}
        />
      </TooltipProvider>,
    );
    const menu = await screen.findByRole("menu");
    searchFor(menu, "NVIDIA");
    const item = within(menu).getByRole("menuitemradio", { name: new RegExp(LONG) });
    expect(item.querySelector(".model-picker-label")?.textContent).toContain(LONG);
    fireEvent.keyDown(menu, { key: "Escape" });
  });

  it("gives every row the same fixed check column, selected or not, so the labels line up (#1641)", async () => {
    render(
      <TooltipProvider>
        <ChatModelPicker
          catalog={catalog()}
          presets={null}
          model="local:short"
          defaultModel={null}
          streaming={false}
          limited={{}}
          open
          onOpenChange={() => {}}
          onPick={() => {}}
          onSetDefault={() => {}}
          backgroundModel={null}
          onSetBackground={() => {}}
          onSetUp={() => {}}
        />
      </TooltipProvider>,
    );
    const menu = await screen.findByRole("menu");
    // The models are in makers' submenus; a search that matches both lists them in one flat list.
    searchFor(menu, "i");
    const items = within(menu).getAllByRole("menuitemradio");
    expect(items.length).toBe(2);
    for (const item of items) {
      const first = item.firstElementChild as HTMLElement;
      expect(first.className).toBe("dn-menu-check-slot");
      expect(item.querySelector(".model-picker-label")?.previousElementSibling).toBe(first);
    }
    // Only the selected row has the check inside its slot.
    expect(items.map((i) => i.querySelector(".dn-menu-check") !== null)).toEqual([false, true]);
    const css = readFileSync(join(__dirname, "../styles.css"), "utf8");
    expect(/\.dn-menu-check-slot\s*\{([^}]*)\}/.exec(css)?.[1]).toMatch(/width:\s*var\(--dn-space-4\)/);
    fireEvent.keyDown(menu, { key: "Escape" });
  });

  it("styles that label with min-width 0 and a wrap anywhere, so the row grows instead of overlapping", () => {
    const css = readFileSync(join(__dirname, "../styles.css"), "utf8");
    const rule = /\.model-picker-label\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule).toMatch(/min-width:\s*0/);
    expect(rule).toMatch(/overflow-wrap:\s*anywhere/);
  });
});

describe("ChatModelPicker: Use for new chats", () => {
  const picker = (model: string, defaultModel: string | null, onSetDefault = vi.fn()) => {
    render(
      <TooltipProvider>
        <ChatModelPicker
          catalog={catalog()}
          presets={null}
          model={model}
          defaultModel={defaultModel}
          streaming={false}
          limited={{}}
          open
          onOpenChange={() => {}}
          onPick={() => {}}
          onSetDefault={onSetDefault}
          backgroundModel={null}
          onSetBackground={() => {}}
          onSetUp={() => {}}
        />
      </TooltipProvider>,
    );
    return onSetDefault;
  };

  it("sets this chat's model as the default for new chats, by keyboard", async () => {
    const onSetDefault = picker("local:short", "local:long");
    const menu = await screen.findByRole("menu");
    const item = within(menu).getByRole("menuitem", { name: "Use Phi-4-mini · Q4_K_M for new chats" });
    expect(item.textContent).toBe("Use for new chats");
    item.focus();
    fireEvent.keyDown(item, { key: "Enter" });
    expect(onSetDefault).toHaveBeenCalledWith("local:short", "Phi-4-mini · Q4_K_M");
  });

  it("marks the default and shows a used row, not an action, when this chat already uses it", async () => {
    const onSetDefault = picker("local:short", "local:short");
    const menu = await screen.findByRole("menu");
    expect(within(menu).queryByRole("menuitem", { name: /^Use .* for new chats/ })).toBeNull();
    const used = within(menu).getByRole("menuitem", { name: "This chat's model is already used for new chats." });
    expect(used.textContent).toBe("Used for new chats");
    expect(used.getAttribute("aria-disabled")).toBe("true");
    fireEvent.keyDown(used, { key: "Enter" });
    expect(onSetDefault).not.toHaveBeenCalled();
    searchFor(menu, "Phi");
    const item = within(menu).getByRole("menuitemradio", { name: /Phi-4-mini/ });
    expect(item.textContent).toContain("Default for new chats");
  });
});

describe("ChatModelPicker: models not in Almend's list (#1248)", () => {
  it("labels the one that isn't in the catalogue, with the full text as its name, and not the other", async () => {
    const c = catalog() as unknown as { local_models: unknown[] };
    c.local_models = [
      { id: "short", origin: "catalog", on_list: true, model_ref: "local:short", repo: "", quant: "Q4_K_M", ...FILE },
      { id: "long", origin: "hub", on_list: false, model_ref: "local:long", repo: "org/long-GGUF", quant: "IQ4_NL", ...FILE },
    ];
    render(
      <TooltipProvider>
        <ChatModelPicker
          catalog={c as unknown as ModelCatalog}
          presets={null}
          model="local:short"
          defaultModel={null}
          streaming={false}
          limited={{}}
          open
          onOpenChange={() => {}}
          onPick={() => {}}
          onSetDefault={() => {}}
          backgroundModel={null}
          onSetBackground={() => {}}
          onSetUp={() => {}}
        />
      </TooltipProvider>,
    );
    const menu = await screen.findByRole("menu");
    searchFor(menu, "-");
    const long = within(menu).getByRole("menuitemradio", { name: new RegExp(LONG) });
    expect(long.textContent).toContain("Not on list");
    expect(long.textContent).toContain("(not on almend's list)");
    const short = within(menu).getByRole("menuitemradio", { name: /Phi-4-mini/ });
    expect(short.textContent).not.toContain("Not on list");
    fireEvent.keyDown(menu, { key: "Escape" });
  });
});
