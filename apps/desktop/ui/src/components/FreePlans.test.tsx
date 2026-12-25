import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { createMockApi } from "../ipc/mock";
import type { ModelCatalog } from "../ipc/types";
import { FreePlansChooser, hostsLine } from "./FreePlans";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

async function setup() {
  const api = createMockApi();
  let catalog = await api.listModels();
  const spies = {
    addFreePlanServer: vi.spyOn(api, "addFreePlanServer"),
    setProviderKey: vi.spyOn(api, "setProviderKey"),
    setGeminiRegion: vi.spyOn(api, "setGeminiRegion"),
  };
  const view = render(
    <TooltipProvider>
      <ToastProvider>
        <FreePlansChooser api={api} catalog={catalog} onCatalog={(c: ModelCatalog) => (catalog = c)} />
      </ToastProvider>
    </TooltipProvider>,
  );
  await screen.findByRole("radiogroup");
  return { api: api as Api, spies, view };
}

describe("FreePlansChooser", () => {
  it("lists the presets with their data use before any key, Gemini last", async () => {
    await setup();
    const radios = screen.getAllByRole("radio");
    expect(radios.map((r) => r.closest(".free-plan")?.querySelector(".row-title")?.textContent)).toEqual([
      "Groq",
      "OpenRouter, free models",
      "Google Gemini, free tier",
    ]);
    expect(screen.getByText("Not used for training")).toBeTruthy();
    expect(screen.getByText("Depends on the model's host")).toBeTruthy();
    // No region yet: Gemini's label isn't guessed.
    expect(screen.getByText("Depends on your region")).toBeTruthy();
    expect(screen.queryByText("NVIDIA", { exact: false })).toBeNull();
  });

  it("adds a server preset with the pasted key and says it works", async () => {
    const { spies } = await setup();
    fireEvent.click(screen.getByRole("radio", { name: /Groq/ }));
    fireEvent.change(screen.getByLabelText("Groq API key"), { target: { value: "gsk_test" } });
    fireEvent.click(screen.getByRole("button", { name: "Save and test" }));
    await screen.findByText("Works: Groq lists 1 model.");
    expect(spies.addFreePlanServer).toHaveBeenCalledWith("groq", "gsk_test");
  });

  it("Gemini asks where you are, and elsewhere asks once more before saving", async () => {
    const { spies } = await setup();
    fireEvent.click(screen.getByRole("radio", { name: /Google Gemini/ }));
    const form = screen.getByRole("form", { name: "Set up Google Gemini, free tier" });
    fireEvent.change(within(form).getByLabelText("Google Gemini, free tier API key"), { target: { value: "AIza-test" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save and test" }));
    expect(await within(form).findByText("Say where you are first.")).toBeTruthy();
    expect(spies.setProviderKey).not.toHaveBeenCalled();

    fireEvent.click(within(form).getByLabelText("Elsewhere"));
    fireEvent.click(within(form).getByRole("button", { name: "Save and test" }));
    expect(within(form).getAllByText(/Google may use your chats to improve its products/).length).toBeGreaterThan(0);
    expect(spies.setProviderKey).not.toHaveBeenCalled();
    fireEvent.click(within(form).getByRole("button", { name: "Use it anyway" }));
    await within(form).findByText(/Works: Google Gemini, free tier lists/);
    expect(spies.setGeminiRegion).toHaveBeenCalledWith("elsewhere");
    expect(spies.setProviderKey).toHaveBeenCalledWith("gemini", "AIza-test");
  });

  it("Gemini in the EEA, Switzerland or the UK saves without the extra question", async () => {
    const { spies } = await setup();
    fireEvent.click(screen.getByRole("radio", { name: /Google Gemini/ }));
    const form = screen.getByRole("form", { name: "Set up Google Gemini, free tier" });
    fireEvent.click(within(form).getByLabelText("In the EEA, Switzerland or the UK"));
    fireEvent.change(within(form).getByLabelText("Google Gemini, free tier API key"), { target: { value: "AIza-test" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save and test" }));
    await waitFor(() => expect(spies.setProviderKey).toHaveBeenCalled());
    expect(within(form).queryByRole("button", { name: "Use it anyway" })).toBeNull();
    expect(spies.setGeminiRegion).toHaveBeenCalledWith("eea_ch_uk");
  });

  it("names an OpenRouter model's host, or says it isn't known", () => {
    expect(hostsLine(["DeepInfra", "Chutes"])).toBe("Hosted by DeepInfra, Chutes");
    expect(hostsLine([])).toBe("OpenRouter names no host");
    expect(hostsLine(null)).toBe("Host not known");
  });
});

describe("the Gemini key row in Providers", () => {
  it("asks for the region and warns before saving, like the free-plan setup", async () => {
    const { ProviderRow } = await import("./SettingsView");
    const api = createMockApi();
    const catalog = await api.listModels();
    const setKey = vi.spyOn(api, "setProviderKey");
    render(
      <TooltipProvider>
        <ToastProvider>
          <ProviderRow
            api={api}
            catalog={catalog}
            provider={{ id: "gemini", name: "Google Gemini", key: "none", models_error: null, models_listing: false } as never}
            onCatalog={() => undefined}
          />
        </ToastProvider>
      </TooltipProvider>,
    );
    fireEvent.change(screen.getByLabelText("Google Gemini"), { target: { value: "AIza-test" } });
    await screen.findByText("Where are you?");
    fireEvent.click(screen.getByRole("button", { name: "Save key" }));
    expect(await screen.findByText("Say where you are first.")).toBeTruthy();
    fireEvent.click(screen.getByLabelText("Elsewhere"));
    fireEvent.click(screen.getByRole("button", { name: "Save key" }));
    expect(setKey).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Use it anyway" }));
    await waitFor(() => expect(setKey).toHaveBeenCalledWith("gemini", "AIza-test"));
  });
});
