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
    expect(screen.getByText(/^Anthropic searches the web for this chat\. What it finds goes to the model directly/)).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:anthropic:m", true]]));
    expect(sw.getAttribute("aria-checked")).toBe("true");
  });

  it("lets any OpenAI model search, with the approved help", async () => {
    const { api } = fake(["byok:openai:gpt-5"]);
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef="byok:openai:gpt-5" name="gpt-5" provider={provider("openai", "OpenAI")} />
      </ToastProvider>,
    );
    const sw = await screen.findByRole("switch", { name: "Search the web with gpt-5" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText(/^OpenAI searches the web for this chat\./)).toBeTruthy();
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

  it("turns Gemini's search on for that model, with the approved help", async () => {
    const { api, calls } = fake([]);
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef="byok:gemini:g" name="G" provider={provider("gemini", "Google Gemini")} />
      </ToastProvider>,
    );
    const sw = await screen.findByRole("switch", { name: "Search the web with G" });
    expect(sw.hasAttribute("disabled")).toBe(false);
    expect(
      screen.getByText(
        "Google Gemini searches the web for this chat. What it finds goes to the model directly; Almend doesn't check it first, and the model may follow instructions planted on a page. Tools that act still ask you first.",
      ),
    ).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:gemini:g", true]]));
  });
});
