import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { Settings } from "../ipc/types";
import { AnswerLimit, wordsFor } from "./AnswerLimit";
import { ToastProvider } from "./toast";

afterEach(cleanup);

function fake(initial: Settings = { slots: {}, telemetry_enabled: false }) {
  let settings = initial;
  const saved: Settings[] = [];
  const api = {
    getSettings: async () => structuredClone(settings),
    updateSettings: async (s: Settings) => {
      settings = structuredClone(s);
      saved.push(structuredClone(s));
      return structuredClone(s);
    },
  } as unknown as Api;
  return { api, saved, change: (s: Settings) => (settings = s) };
}

const mount = (api: Api) =>
  render(
    <ToastProvider>
      <AnswerLimit api={api} />
    </ToastProvider>,
  );

describe("Settings › General › Limits (design StopEverything)", () => {
  it("shows the default, in words, with Reset to default off", async () => {
    mount(fake().api);
    const field = (await screen.findByLabelText("Tokens for one answer")) as HTMLInputElement;
    expect(field.value).toBe("200,000");
    expect(
      screen.getByText("About 150,000 words. Answers that reach it stop and keep what they wrote."),
    ).toBeTruthy();
    expect((screen.getByRole("button", { name: "Reset to default" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("saves a number on Enter, keeping the rest of the settings, and says it applies next", async () => {
    const { api, saved, change } = fake({ slots: { chat: "local:a" }, telemetry_enabled: false });
    mount(api);
    const field = await screen.findByLabelText("Tokens for one answer");
    // Another screen changed something meanwhile: it is not written over.
    change({ slots: { chat: "local:b" }, telemetry_enabled: false });
    fireEvent.change(field, { target: { value: "50,000" } });
    fireEvent.submit(field.closest("form") as HTMLFormElement);
    expect(await screen.findByText("Limit saved. It applies from the next answer.")).toBeTruthy();
    expect(saved).toEqual([{ slots: { chat: "local:b" }, telemetry_enabled: false, answer_token_limit: 50000 }]);
    expect((field as HTMLInputElement).value).toBe("50,000");
    expect(screen.getByText(/About 37,500 words/)).toBeTruthy();
  });

  it("refuses an empty, non-number or out-of-range value and saves nothing", async () => {
    const { api, saved } = fake();
    mount(api);
    const field = await screen.findByLabelText("Tokens for one answer");
    for (const bad of ["", "lots", "1,023", "10,000,001", "1.5"]) {
      fireEvent.change(field, { target: { value: bad } });
      fireEvent.blur(field);
      expect(await screen.findByText("Enter a whole number of tokens, from 1,024 to 10,000,000.")).toBeTruthy();
      expect(field.getAttribute("aria-invalid")).toBe("true");
    }
    expect(saved).toEqual([]);
  });

  it("goes back to the default with Reset to default", async () => {
    const { api, saved } = fake({ slots: {}, telemetry_enabled: false, answer_token_limit: 30000 });
    mount(api);
    const field = (await screen.findByLabelText("Tokens for one answer")) as HTMLInputElement;
    expect(field.value).toBe("30,000");
    fireEvent.click(screen.getByRole("button", { name: "Reset to default" }));
    await waitFor(() => expect(field.value).toBe("200,000"));
    expect(saved).toEqual([{ slots: {}, telemetry_enabled: false }]);
  });

  it("says when the limit couldn't be read", async () => {
    const api = {
      getSettings: async () => {
        throw { code: "store", message: "Disk error." };
      },
    } as unknown as Api;
    mount(api);
    expect(await screen.findByText(/Couldn't read the limit\. .*Disk error\./)).toBeTruthy();
  });

  it("counts roughly three quarters of a word to a token", () => {
    expect(wordsFor(200000)).toBe(150000);
    expect(wordsFor(1024)).toBe(800);
  });
});
