import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { ChatModelPicker } from "./ChatModelPicker";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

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
          onSetUp={() => {}}
        />
      </TooltipProvider>,
    );
    const menu = await screen.findByRole("menu");
    const item = within(menu).getByRole("menuitemradio", { name: new RegExp(LONG) });
    expect(item.querySelector(".model-picker-label")?.textContent).toContain(LONG);
    fireEvent.keyDown(menu, { key: "Escape" });
  });

  it("styles that label with min-width 0 and a wrap anywhere, so the row grows instead of overlapping", () => {
    const css = readFileSync(join(__dirname, "../styles.css"), "utf8");
    const rule = /\.model-picker-label\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule).toMatch(/min-width:\s*0/);
    expect(rule).toMatch(/overflow-wrap:\s*anywhere/);
  });
});
