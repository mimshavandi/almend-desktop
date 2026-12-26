// The chat's model menu and the tasks (ModelTasks, #1667): background jobs, task marks, a chat's model that is gone.
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { ChatModelPicker } from "./ChatModelPicker";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

const m = (ref: string, label: string, source: string) => ({
  model_ref: ref,
  label,
  source,
  capabilities: ["chat"],
  available: true,
  note: null,
});
const catalog = {
  models: [
    m("local:phi", "Phi-4-mini · Q4_K_M", "local"),
    m("byok:anthropic:claude", "Anthropic · claude", "byok"),
  ],
  providers: [
    {
      id: "anthropic",
      name: "Anthropic",
      key: "saved",
      models_error: null,
      models_listing: false,
    },
  ],
  remote_servers: [],
  local_models: [],
  settings: {},
} as unknown as ModelCatalog;

function picker(
  model: string | null,
  background: string | null = null,
  c: ModelCatalog = catalog,
) {
  const onSetBackground = vi.fn();
  const onSetDefault = vi.fn();
  render(
    <TooltipProvider>
      <ChatModelPicker
        catalog={c}
        presets={null}
        model={model}
        defaultModel={null}
        backgroundModel={background}
        streaming={false}
        limited={{}}
        open
        onOpenChange={() => {}}
        onPick={() => {}}
        onSetDefault={onSetDefault}
        onSetBackground={onSetBackground}
        onSetUp={() => {}}
      />
    </TooltipProvider>,
  );
  return { onSetBackground, onSetDefault };
}

describe("ChatModelPicker: background jobs", () => {
  it("Use for background jobs sets this chat's model for them", async () => {
    const { onSetBackground } = picker("local:phi");
    const menu = await screen.findByRole("menu");
    const item = within(menu).getByRole("menuitem", {
      name: "Use Phi-4-mini · Q4_K_M for background jobs",
    });
    expect(item.textContent).toBe("Use for background jobs");
    expect(within(menu).queryByText(/would send what they read/)).toBeNull();
    fireEvent.keyDown(item, { key: "Enter" });
    expect(onSetBackground).toHaveBeenCalledWith(
      "local:phi",
      "Phi-4-mini · Q4_K_M",
    );
  });

  it("says before pressing that a cloud model would be sent what the jobs read", async () => {
    picker("byok:anthropic:claude");
    const menu = await screen.findByRole("menu");
    const line = within(menu).getByText(
      "Background jobs would send what they read to Anthropic.",
    );
    const item = within(menu).getByRole("menuitem", {
      name: /for background jobs/,
    });
    expect(item.getAttribute("aria-describedby")).toBe(line.id);
  });

  it("names a model server's model by the server in the line and on its row", async () => {
    const remote = {
      ...catalog,
      models: [...catalog.models, m("remote:s-1f3a:qwen3:8b", "qwen3:8b", "remote")],
      remote_servers: [{ id: "s-1f3a", name: "Home server", preset: null, models: [] }],
    } as unknown as ModelCatalog;
    picker("remote:s-1f3a:qwen3:8b", null, remote);
    const menu = await screen.findByRole("menu");
    expect(within(menu).getByText("Background jobs would send what they read to Home server.")).toBeTruthy();
    expect(menu.textContent).not.toContain("s-1f3a");
  });

  it("shows a used row, not an action, when this chat's model already runs them", async () => {
    const { onSetBackground } = picker("local:phi", "local:phi");
    const menu = await screen.findByRole("menu");
    const used = within(menu).getByRole("menuitem", {
      name: "This chat's model is already used for background jobs.",
    });
    expect(used.textContent).toBe("Used for background jobs");
    fireEvent.keyDown(used, { key: "Enter" });
    expect(onSetBackground).not.toHaveBeenCalled();
  });

  it("marks the model that runs the jobs on its row", async () => {
    picker("local:phi", "byok:anthropic:claude");
    const menu = await screen.findByRole("menu");
    fireEvent.change(screen.getByRole("combobox", { name: "Search models" }), {
      target: { value: "claude" },
    });
    const row = within(menu).getByRole("menuitemradio", { name: /claude/ });
    expect(row.textContent).toContain(
      "Used for background jobs · sends data to Anthropic",
    );
  });
});

describe("ChatModelPicker: the chat's model is gone", () => {
  const gone = () => picker("local:old");

  it("says Model not found on the button and in the menu", async () => {
    gone();
    expect(
      screen.getByRole("button", {
        name: "Model for this chat: not found.",
        hidden: true,
      }).textContent,
    ).toContain("Model not found");
    expect(
      (
        await screen.findByText(
          /This chat's model, .*, isn't available. Choose another to continue./,
        )
      ).textContent,
    ).toBeTruthy();
  });

  it("names the model readably from its id, with the full id as the tooltip", async () => {
    picker("local:/Users/me/models/Qwen3-8B-Q4_K_M.gguf");
    const name = await screen.findByText("Qwen3-8B-Q4_K_M");
    expect(name.getAttribute("title")).toBe("local:/Users/me/models/Qwen3-8B-Q4_K_M.gguf");
  });

  it("is not said for a model that is there", async () => {
    picker("local:phi");
    await screen.findByRole("menu");
    expect(screen.queryByText(/isn't available/)).toBeNull();
  });
});
