import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ProviderInfo } from "../ipc/types";
import { NativeSearch } from "./NativeSearch";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const provider = (id: string, name: string) => ({ id, name }) as unknown as ProviderInfo;

function fake(on: string[], fail = false) {
  const calls: [string, boolean][] = [];
  const api = {
    getSettings: async () => ({ slots: {}, telemetry_enabled: false, native_web_search: on }),
    setNativeWebSearch: async (ref: string, v: boolean) => {
      calls.push([ref, v]);
      if (fail) throw { code: "invalid_input", message: "No.", recovery: [] };
      return null;
    },
  } as unknown as Api;
  return { api, calls };
}

describe("NativeSearch", () => {
  it("says the query goes to the provider, and turns search on for that model", async () => {
    const { api, calls } = fake([]);
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef="byok:anthropic:m" name="M" provider={provider("anthropic", "Anthropic")} />
      </ToastProvider>,
    );
    const sw = await screen.findByRole("switch", { name: "Search the web with M" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText(/goes to Anthropic, which runs the search/)).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:anthropic:m", true]]));
    expect(sw.getAttribute("aria-checked")).toBe("true");
  });

  it("lets any OpenAI model search, saying the query goes to OpenAI", async () => {
    const { api } = fake(["byok:openai:gpt-5"]);
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef="byok:openai:gpt-5" name="gpt-5" provider={provider("openai", "OpenAI")} />
      </ToastProvider>,
    );
    const sw = await screen.findByRole("switch", { name: "Search the web with gpt-5" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(/goes to OpenAI, which runs the search/)).toBeTruthy();
    expect(screen.queryByText(/search models/)).toBeNull();
  });

  it("goes back when saving fails", async () => {
    const { api } = fake([], true);
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef="byok:anthropic:g" name="G" provider={provider("anthropic", "Anthropic")} />
      </ToastProvider>,
    );
    const sw = await screen.findByRole("switch", { name: "Search the web with G" });
    fireEvent.click(sw);
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("false"));
  });

  it("turns Gemini's search on for that model, saying its suggestions are shown and links go through Google", async () => {
    const { api, calls } = fake([]);
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef="byok:gemini:g" name="G" provider={provider("gemini", "Google Gemini")} />
      </ToastProvider>,
    );
    const sw = await screen.findByRole("switch", { name: "Search the web with G" });
    expect(sw.hasAttribute("disabled")).toBe(false);
    expect(screen.getByText(/search suggestions are shown under each answer/)).toBeTruthy();
    expect(screen.getByText(/opening one tells Google/)).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:gemini:g", true]]));
  });
});
