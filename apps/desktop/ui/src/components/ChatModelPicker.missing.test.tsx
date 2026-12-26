import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { ChatModelPicker, pickerGroups } from "./ChatModelPicker";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

function catalog(provider: { models_error: string | null; models_listing: boolean }): ModelCatalog {
  return {
    models: [{ model_ref: "byok:openai:gpt-5.2", label: "OpenAI · gpt-5.2", source: "byok", capabilities: ["chat"], available: true, note: null }],
    local_models: [],
    providers: [{ id: "openai", name: "OpenAI", key: "saved", ...provider }],
    remote_servers: [],
    settings: {},
  } as unknown as ModelCatalog;
}

const option = (c: ModelCatalog, ref: string) =>
  pickerGroups(c, null, ref)
    .flatMap((g) => g.options)
    .find((o) => o.ref === ref);

describe("a chat's provider model missing from the provider's list", () => {
  it("stays in view, can't be picked, and says why", () => {
    const gone = option(catalog({ models_error: null, models_listing: false }), "byok:openai:gpt-5");
    expect(gone).toMatchObject({ available: false, offNote: "No longer offered by OpenAI" });
    expect(option(catalog({ models_error: null, models_listing: true }), "byok:openai:gpt-5")?.offNote).toBe(
      "Still listing OpenAI's models",
    );
    expect(option(catalog({ models_error: "Couldn't list OpenAI's models: offline", models_listing: false }), "byok:openai:gpt-5")?.offNote).toBe(
      "Couldn't list OpenAI's models: offline",
    );
  });

  it("adds nothing for a model that's listed", () => {
    const groups = pickerGroups(catalog({ models_error: null, models_listing: false }), null, "byok:openai:gpt-5.2");
    expect(groups.flatMap((g) => g.options).map((o) => o.ref)).toEqual(["byok:openai:gpt-5.2"]);
  });

  it("is a disabled row with the reason, not a Set up row, and keeps the check column", async () => {
    const onSetUp = vi.fn();
    const onPick = vi.fn();
    render(
      <TooltipProvider>
        <ChatModelPicker
          catalog={catalog({ models_error: null, models_listing: false })}
          presets={null}
          model="byok:openai:gpt-5"
          defaultModel={null}
          streaming={false}
          limited={{}}
          open
          onOpenChange={() => {}}
          onPick={onPick}
          onSetDefault={() => {}}
          backgroundModel={null}
          onSetBackground={() => {}}
          onSetUp={onSetUp}
        />
      </TooltipProvider>,
    );
    const menu = await screen.findByRole("menu");
    fireEvent.change(screen.getByRole("combobox", { name: "Search models" }), { target: { value: "gpt" } });
    const row = within(menu).getByRole("menuitem", { name: "gpt-5, No longer offered by OpenAI. Can't be picked." });
    expect(row.getAttribute("data-disabled")).not.toBeNull();
    expect(row.firstElementChild?.className).toBe("dn-menu-check-slot");
    expect(row.textContent).toContain("No longer offered by OpenAI");
    expect(row.textContent).not.toContain("Set up");
    fireEvent.click(row);
    expect(onSetUp).not.toHaveBeenCalled();
    expect(onPick).not.toHaveBeenCalled();
  });

  it("is listed with the provider's models without a search, and offers no Use for new chats", async () => {
    render(
      <TooltipProvider>
        <ChatModelPicker
          catalog={catalog({ models_error: null, models_listing: false })}
          presets={null}
          model="byok:openai:gpt-5"
          defaultModel="byok:openai:gpt-5.2"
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
    // One maker: its models are listed directly, the missing one beside the listed one.
    expect(within(menu).getByRole("menuitem", { name: "gpt-5, No longer offered by OpenAI. Can't be picked." })).toBeTruthy();
    expect(within(menu).getByRole("menuitemradio", { name: "gpt-5.2, OpenAI's API" })).toBeTruthy();
    expect(within(menu).queryByRole("menuitem", { name: /for new chats/ })).toBeNull();
  });
});
