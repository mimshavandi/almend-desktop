import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { ModelCatalog } from "../ipc/types";
import { ChooseModelDialog } from "./ChooseModelDialog";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const m = (ref: string, label: string) => ({
  model_ref: ref,
  label,
  source: "x",
  capabilities: ["chat"],
  available: true,
  note: null,
});
const catalog = {
  models: [
    m("local:phi", "Phi-4-mini · Q4_K_M"),
    m("byok:anthropic:claude", "Anthropic · claude"),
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

function open(opts: { localOnly?: boolean; models?: ModelCatalog } = {}) {
  const saved: Record<string, unknown>[] = [];
  const api = {
    listModels: async () => opts.models ?? catalog,
    getSettings: async () => ({ slots: { chat: "local:phi" } }),
    updateSettings: async (s: Record<string, unknown>) => {
      saved.push(s);
      return s;
    },
  } as unknown as Api;
  const onClose = vi.fn();
  render(
    <TooltipProvider>
      <ToastProvider>
        <ChooseModelDialog
          api={api}
          task="background"
          localOnly={opts.localOnly ?? false}
          open
          onClose={onClose}
        />
      </ToastProvider>
    </TooltipProvider>,
  );
  return { saved, onClose };
}

describe("ChooseModelDialog (background)", () => {
  it("explains the task, lists this device first then each provider, and says where cloud rows send data", async () => {
    open();
    const dialog = await screen.findByRole("dialog", {
      name: "Choose a background model",
    });
    expect(dialog.textContent).toContain(
      "Background jobs, such as an add-on's morning brief, use this model. It is separate from your chats.",
    );
    const groups = (await within(dialog).findAllByRole("group")).filter((g) =>
      g.hasAttribute("aria-label"),
    );
    expect(groups.map((g) => g.getAttribute("aria-label"))).toEqual([
      "On this device",
      "Anthropic",
    ]);
    expect(
      within(groups[1]!)
        .getByRole("radio", { name: /claude/ })
        .getAttribute("aria-describedby"),
    ).toBeTruthy();
    expect(dialog.textContent).toContain(
      "Sends what the jobs read to Anthropic.",
    );
    expect(
      (
        screen.getByRole("button", {
          name: "Use for background jobs",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);
  });

  it("keeps a local model's name whole", async () => {
    open();
    expect(await screen.findByRole("radio", { name: "Phi-4-mini · Q4_K_M" })).toBeTruthy();
  });

  it("sets the Background model, keeps the other slots, and closes saying a model was chosen", async () => {
    const { saved, onClose } = open();
    fireEvent.click(await screen.findByRole("radio", { name: /Phi-4-mini/ }));
    fireEvent.click(
      screen.getByRole("button", { name: "Use for background jobs" }),
    );
    await waitFor(() => expect(onClose).toHaveBeenCalledWith(true));
    expect(saved).toEqual([
      { slots: { chat: "local:phi", fast: "local:phi" } },
    ]);
    expect(
      await screen.findByText("Now used for background jobs"),
    ).toBeTruthy();
  });

  it("with Local models only on, a cloud model is shown but can't be chosen", async () => {
    open({ localOnly: true });
    const cloud = (await screen.findByRole("radio", {
      name: /claude/,
    })) as HTMLInputElement;
    expect(cloud.disabled).toBe(true);
    expect(
      screen.getByText("Not allowed while Local models only is on"),
    ).toBeTruthy();
  });

  it("says so when no model is set up, and Cancel closes without choosing", async () => {
    const { onClose } = open({
      models: { ...catalog, models: [] } as ModelCatalog,
    });
    expect((await screen.findByRole("dialog")).textContent).toContain(
      "No model is set up yet.",
    );
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledWith(false);
  });
});
