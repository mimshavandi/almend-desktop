import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import type { Api } from "../ipc/commands";
import { createMockApi } from "../ipc/mock";
import type { ModelCatalog } from "../ipc/types";
import { ProvidersCard } from "./SettingsView";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

function Harness({ api, initial }: { api: Api; initial: ModelCatalog }) {
  const [catalog, setCatalog] = useState(initial);
  return (
    <TooltipProvider>
      <ToastProvider>
        <ProvidersCard api={api} catalog={catalog} onCatalog={setCatalog} />
      </ToastProvider>
    </TooltipProvider>
  );
}

async function setup() {
  const api = createMockApi();
  const catalog = await api.listModels();
  render(<Harness api={api} initial={catalog} />);
  const gemini = (await screen.findAllByTestId("provider")).find((r) => r.textContent?.includes("Google Gemini"))!;
  return { api, gemini };
}

describe("Providers", () => {
  it("lists Moonshot (Kimi) as a provider a key can be added for", async () => {
    await setup();
    const row = (await screen.findAllByTestId("provider")).find((r) => r.textContent?.includes("Moonshot (Kimi)"));
    expect(row).toBeTruthy();
    expect(within(row!).getByText("No key")).toBeTruthy();
  });
  it("lists each provider with its key state and icons; adding opens the free-plan chooser in a dialog", async () => {
    await setup();
    expect(screen.getAllByText("No key").length).toBeGreaterThan(0);
    // No key yet: no Test or Remove.
    expect(screen.queryByRole("button", { name: /^Test / })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Remove key for/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Add provider" }));
    const dialog = screen.getByRole("dialog", { name: "Add provider" });
    expect(await within(dialog).findByRole("radiogroup")).toBeTruthy();
    // Every plan keeps its data use, its terms and when they were checked.
    expect(within(dialog).getByText("Not used for training")).toBeTruthy();
    expect(within(dialog).getAllByRole("button", { name: /terms \(opens in your browser\)/ }).length).toBe(3);
    expect(within(dialog).getAllByText(/^Checked /).length).toBe(3);
  });

  it("sets a key in a dialog that closes on save, so the typed key is gone; then Test and Remove with Undo", async () => {
    const { api } = await setup();
    const setKey = vi.spyOn(api, "setProviderKey");
    const check = vi.spyOn(api, "checkProviderKey");
    fireEvent.click(screen.getByRole("button", { name: "Set key for OpenAI" }));
    const dialog = screen.getByRole("dialog", { name: "Set key for OpenAI" });
    fireEvent.change(within(dialog).getByLabelText("OpenAI"), { target: { value: "sk-test" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save key" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(setKey).toHaveBeenCalledWith("openai", "sk-test");
    expect(await screen.findByText("Key saved")).toBeTruthy();
    // Reopened, the field is empty: the key isn't kept in the page.
    fireEvent.click(screen.getByRole("button", { name: "Replace key for OpenAI" }));
    expect((within(screen.getByRole("dialog")).getByLabelText("OpenAI") as HTMLInputElement).value).toBe("");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "Test OpenAI" }));
    expect(await screen.findByText(/Works: OpenAI lists/)).toBeTruthy();
    expect(check).toHaveBeenCalledWith("openai");

    const del = vi.spyOn(api, "deleteProviderKey");
    const restore = vi.spyOn(api, "restoreProviderKey");
    fireEvent.click(screen.getByRole("button", { name: "Remove key for OpenAI" }));
    await waitFor(() => expect(del).toHaveBeenCalledWith("openai"));
    await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Undo" })));
    await waitFor(() => expect(restore).toHaveBeenCalledWith("openai"));
  });

  it("shows why listing a provider's models failed, with a retry that lists them again", async () => {
    const api = createMockApi();
    await api.setProviderKey("openai", "sk-test");
    const base = await api.listModels();
    const failed: ModelCatalog = {
      ...base,
      providers: base.providers.map((p) =>
        p.id === "openai" ? { ...p, models_error: "Couldn't list OpenAI's models: OpenAI didn't answer in time." } : p,
      ),
    };
    const refresh = vi.spyOn(api, "refreshProviderModels").mockResolvedValue(base);
    render(<Harness api={api} initial={failed} />);
    const row = (await screen.findAllByTestId("provider")).find((r) => r.textContent?.includes("OpenAI"))!;
    expect(within(row).getByText(/Couldn't list OpenAI's models/)).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(refresh).toHaveBeenCalledWith("openai"));
    await waitFor(() => expect(screen.queryByText(/Couldn't list OpenAI's models/)).toBeNull());
    // A manual refresh is there too.
    fireEvent.click(screen.getByRole("button", { name: "Refresh OpenAI's models" }));
    await waitFor(() => expect(refresh).toHaveBeenCalledTimes(2));
  });

  it("Gemini shows its data use in the row and in its terms dialog, with its region and terms", async () => {
    const { api, gemini } = await setup();
    expect(gemini).toBeTruthy();
    const link = vi.spyOn(api, "openLink");
    fireEvent.click(screen.getByRole("button", { name: "Data use and terms of Google Gemini" }));
    const dialog = screen.getByRole("dialog", { name: "Google Gemini: data use and terms" });
    // No region yet: the label isn't guessed.
    expect(await within(dialog).findByText("Depends on your region")).toBeTruthy();
    expect(within(dialog).getByText(/^Checked /)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Google Gemini's terms (opens in your browser)" }));
    expect(link).toHaveBeenCalled();
  });
});
