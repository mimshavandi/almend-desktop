import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ProviderInfo } from "../ipc/types";
import { NativeSearch, searchNote } from "./NativeSearch";
import { ToastProvider } from "./toast";

afterEach(cleanup);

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
  const render1 = (api: Api, ref = "byok:anthropic:m", name = "M") =>
    render(
      <ToastProvider>
        <NativeSearch api={api} modelRef={ref} name={name} />
      </ToastProvider>,
    );

  it("is a label and a switch; turning it on saves it and shows one line under the model", async () => {
    const { api, calls } = fake([]);
    render1(api);
    const sw = await screen.findByRole("switch", { name: "Search the web with M" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText("Search the web")).toBeTruthy();
    // Off: no warning, no description, nothing under the row.
    expect(sw.hasAttribute("aria-describedby")).toBe(false);
    expect(screen.queryByText(/unchecked/)).toBeNull();
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:anthropic:m", true]]));
    expect(sw.getAttribute("aria-checked")).toBe("true");
    const line = screen.getByText("Pages it finds go straight to M, unchecked. Tools that act still ask you first.");
    expect(sw.getAttribute("aria-describedby")).toBe(line.id);
    // Off again: the line goes.
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:anthropic:m", true], ["byok:anthropic:m", false]]));
    expect(screen.queryByText(/unchecked/)).toBeNull();
    expect(sw.hasAttribute("aria-describedby")).toBe(false);
  });

  it("never repeats the long warning: that is the provider's, once (searchNote)", async () => {
    const { api } = fake(["byok:openai:gpt-5"]);
    render1(api, "byok:openai:gpt-5", "gpt-5");
    const sw = await screen.findByRole("switch", { name: "Search the web with gpt-5" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByText(/instructions planted on a page/)).toBeNull();
    expect(screen.getByText(/^Pages it finds go straight to gpt-5/)).toBeTruthy();
  });

  it("goes back when saving fails, and the line goes with it", async () => {
    const { api } = fake([], true);
    render1(api, "byok:anthropic:g", "G");
    const sw = await screen.findByRole("switch", { name: "Search the web with G" });
    fireEvent.click(sw);
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("false"));
    expect(screen.queryByText(/unchecked/)).toBeNull();
  });

  it("turns Gemini's search on for that model", async () => {
    const { api, calls } = fake([]);
    render1(api, "byok:gemini:g", "G");
    const sw = await screen.findByRole("switch", { name: "Search the web with G" });
    expect(sw.hasAttribute("disabled")).toBe(false);
    fireEvent.click(sw);
    await waitFor(() => expect(calls).toEqual([["byok:gemini:g", true]]));
  });
});

describe("searchNote", () => {
  it("names the provider and says where the results go, once per provider", () => {
    expect(searchNote({ id: "gemini", name: "Google Gemini" } as ProviderInfo)).toBe(
      "Turn on Search the web for a model and Google Gemini searches the web for its chats. What it finds goes to the model directly; Almend doesn't check it first, and the model may follow instructions planted on a page. Tools that act still ask you first.",
    );
  });
});
