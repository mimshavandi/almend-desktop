import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { ChatModelPicker } from "./ChatModelPicker";

afterEach(cleanup);

const many = (n: number): ModelCatalog => {
  const ids = Array.from({ length: n }, (_, i) => `hfcache/o${i}/Model${i}-GGUF/Model${i}-Q4_K_M`);
  return {
    models: ids.map((id) => ({ model_ref: `local:${id}`, label: id, source: "local", capabilities: ["chat"], available: true, note: null })),
    local_models: ids.map((id, i) => ({ id, origin: "hf_cache", model_ref: `local:${id}`, repo: `o${i}/Model${i}-GGUF`, quant: "Q4_K_M", size: 4e9, params_b: 7, fit: { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 5e9, n_ctx: 4096, split: false } })),
    compute: null,
    providers: [],
    remote_servers: [],
  } as unknown as ModelCatalog;
};

const css = readFileSync(join(dirname(new URL(import.meta.url).pathname), "..", "styles.css"), "utf8");
const rule = (sel: string) => css.split("\n").filter((l) => l.startsWith(`${sel} `) || l.startsWith(`${sel},`)).join("\n");

describe("the model picker with many models (owner report: the list ran off the window)", () => {
  it("lists every model in one menu that is a .dn-menu", async () => {
    render(
      <ChatModelPicker
        catalog={many(15)}
        presets={null}
        model={null}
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
      />,
    );
    const menu = await screen.findByRole("menu");
    expect(menu.closest(".dn-menu")).not.toBeNull();
    expect(screen.getAllByRole("menuitemradio")).toHaveLength(15);
    // Keyboard: End reaches the last entry (the browser scrolls a focused item into view).
    const first = screen.getAllByRole("menuitemradio")[0]!;
    first.focus();
    fireEvent.keyDown(first, { key: "End" });
    const last = screen.getAllByRole("menuitem").at(-1);
    expect(document.activeElement).toBe(last);
  });

  it("the menu is capped at the room the window has and scrolls; the picker's own rule doesn't undo that", () => {
    const menu = css.slice(css.indexOf(".dn-menu {"), css.indexOf("}", css.indexOf(".dn-menu {")));
    expect(menu).toContain("max-height: var(--radix-dropdown-menu-content-available-height)");
    expect(menu).toContain("overflow-y: auto");
    const own = rule(".model-picker-menu");
    expect(own).not.toMatch(/max-height|overflow|height:/);
  });
});
