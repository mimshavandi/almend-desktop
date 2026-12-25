import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { OTHER_MAKER, describeModel, displayName, dropMakerPrefix, modelMaker } from "../models";
import { ChatModelPicker, pickerGroups, pickerRows, searchModels } from "./ChatModelPicker";

afterEach(() => {
  cleanup();
  Object.defineProperty(window, "innerWidth", { configurable: true, value: 1024 });
});

const opt = (ref: string, label: string, available = true) => ({
  model_ref: ref,
  label,
  source: "local",
  capabilities: ["chat"],
  available,
  note: null,
});
const hf = (id: string, repo: string, quant: string) => ({ id, origin: "hf_cache", model_ref: `local:${id}`, repo, quant });

function catalog(): ModelCatalog {
  return {
    models: [
      opt("local:qwen3-8b", "Qwen3 8B · Q4_K_M"),
      opt("local:hf/bart", "bartowski raw"),
      opt("local:hf/gemma", "unsloth raw"),
      opt("byok:anthropic:claude-opus-5-5", "Anthropic · claude-opus-5-5"),
      opt("byok:openai:gpt-5.2", "OpenAI · gpt-5.2"),
      opt("remote:groq:llama-3.3-70b-versatile", "Groq · llama-3.3-70b-versatile"),
      opt("remote:or:meta-llama/llama-3.3-70b-instruct:free", "OpenRouter · meta-llama/llama-3.3-70b-instruct:free"),
      opt("remote:or:mystery-7b", "OpenRouter · mystery-7b"),
    ],
    local_models: [
      { id: "qwen3-8b", origin: "catalog", model_ref: "local:qwen3-8b", repo: "Qwen/Qwen3-8B-GGUF", quant: "Q4_K_M" },
      hf("hf/bart", "bartowski/Qwen_Qwen3-30B-A3B-GGUF", "IQ4_XS"),
      hf("hf/gemma", "unsloth/gemma-3-4b-it-GGUF", "Q8_0"),
    ],
    providers: [
      { id: "anthropic", name: "Anthropic", key: "saved", models_error: null },
      { id: "openai", name: "OpenAI", key: "saved", models_error: null },
    ],
    remote_servers: [
      { id: "groq", name: "Groq", models: [] },
      { id: "or", name: "OpenRouter", models: [] },
    ],
    settings: { slots: {} },
  } as unknown as ModelCatalog;
}

describe("who made a model", () => {
  it("uses the provider, a known owner, or the start of the name; an uploader is never the maker", () => {
    const c = catalog();
    expect(modelMaker("byok:anthropic:claude-opus-5-5", c)).toBe("Anthropic");
    expect(modelMaker("byok:openai:gpt-5.2", c)).toBe("OpenAI");
    expect(modelMaker("byok:gemini:gemini-3-pro", c)).toBe("Google");
    expect(modelMaker("local:qwen3-8b", c)).toBe("Qwen");
    expect(modelMaker("local:hf/bart", c)).toBe("Qwen");
    expect(modelMaker("local:hf/gemma", c)).toBe("Google");
    expect(modelMaker("remote:groq:llama-3.3-70b-versatile", c)).toBe("Llama");
    expect(modelMaker("remote:or:meta-llama/llama-3.3-70b-instruct:free", c)).toBe("Llama");
    expect(modelMaker("remote:or:openai/gpt-oss-120b", c)).toBe("OpenAI");
    expect(modelMaker("remote:x:mistralai/devstral-small", c)).toBe("Mistral");
    expect(modelMaker("remote:x:phi-4", c)).toBe("Microsoft");
    expect(modelMaker("remote:x:bartowski/some-model", c)).toBe(OTHER_MAKER);
    expect(modelMaker("remote:or:mystery-7b", c)).toBe(OTHER_MAKER);
  });
});

describe("one name for a model", () => {
  it("drops a leading Maker_ that repeats the model's name, and nothing else", () => {
    expect(dropMakerPrefix("Qwen_Qwen3-30B-A3B")).toBe("Qwen3-30B-A3B");
    expect(dropMakerPrefix("google_gemma-3-4b-it")).toBe("google_gemma-3-4b-it");
    expect(dropMakerPrefix("Qwen3-30B-A3B")).toBe("Qwen3-30B-A3B");
  });

  it("gives the button and the menu row the same name", () => {
    const c = catalog();
    expect(displayName("local:hf/bart", c)).toBe("Qwen3-30B-A3B · IQ4_XS");
    expect(describeModel("local:hf/bart", c)?.text).toBe("On this device · Qwen3-30B-A3B · IQ4_XS");
    const row = pickerGroups(c, null)
      .flatMap((g) => g.options)
      .find((o) => o.ref === "local:hf/bart");
    expect(row?.label).toBe("Qwen3-30B-A3B · IQ4_XS");
    expect(displayName("byok:openai:gpt-5.2", c)).toBe("gpt-5.2");
  });
});

describe("search", () => {
  it("orders names that start with the text, then names that contain it, then maker or place matches", () => {
    const c = catalog();
    const rows = pickerRows(pickerGroups(c, null), c);
    expect(searchModels(rows, "llama").map((r) => r.o.ref)).toEqual([
      "remote:groq:llama-3.3-70b-versatile",
      "remote:or:meta-llama/llama-3.3-70b-instruct:free",
    ]);
    expect(searchModels(rows, "qwen").map((r) => r.o.ref)).toEqual(["local:qwen3-8b", "local:hf/bart"]);
    // "groq" is only where it runs.
    expect(searchModels(rows, "GROQ").map((r) => r.o.ref)).toEqual(["remote:groq:llama-3.3-70b-versatile"]);
    expect(searchModels(rows, "  ")).toEqual([]);
  });
});

function picker(model: string | null = "local:hf/bart", onPick = vi.fn()) {
  render(
    <ChatModelPicker
      catalog={catalog()}
      presets={null}
      model={model}
      defaultModel={null}
      streaming={false}
      limited={{}}
      open
      onOpenChange={() => {}}
      onPick={onPick}
      onSetDefault={() => {}}
      onSetUp={() => {}}
    />,
  );
  return onPick;
}

describe("the picker by maker", () => {
  it("opens with focus in the search field and one row per maker, A to Z, Other models last", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = within(menu).getByRole("combobox", { name: "Search models" });
    await waitFor(() => expect(document.activeElement).toBe(search));
    const makers = within(menu)
      .getAllByRole("menuitem")
      .filter((m) => m.getAttribute("aria-haspopup") === "menu")
      .map((m) => m.getAttribute("aria-label"));
    expect(makers).toEqual([
      "Anthropic, 1 model",
      "Google, 1 model",
      "Llama, 2 models",
      "OpenAI, 1 model",
      "Qwen, 2 models, has this chat's model",
      "Other models, 1 model",
    ]);
    expect(within(menu).getByText("This chat: Qwen3-30B-A3B · IQ4_XS")).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Manage models…" })).toBeTruthy();
  });

  it("opens a maker's models with the right arrow, grouped by where they run, each row saying where", async () => {
    const onPick = picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const llama = within(menu).getByRole("menuitem", { name: "Llama, 2 models" });
    llama.focus();
    fireEvent.keyDown(llama, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: "Llama, 2 models" });
    expect(llama.getAttribute("aria-expanded")).toBe("true");
    const rows = within(sub).getAllByRole("menuitemradio");
    expect(rows.map((r) => r.getAttribute("aria-label"))).toEqual([
      "llama-3.3-70b-versatile, Groq",
      "meta-llama/llama-3.3-70b-instruct:free, OpenRouter",
    ]);
    // Every row has the check's column, checked or not.
    expect(rows.every((r) => r.querySelector(".model-picker-check") !== null)).toBe(true);
    fireEvent.click(rows[0]!);
    expect(onPick).toHaveBeenCalledWith("remote:groq:llama-3.3-70b-versatile");
  });

  it("checks this chat's model inside its maker", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const qwen = within(menu).getByRole("menuitem", { name: /^Qwen,/ });
    qwen.focus();
    fireEvent.keyDown(qwen, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: /^Qwen, 2 models/ });
    const checked = within(sub).getByRole("menuitemradio", { name: /^Qwen3-30B-A3B · IQ4_XS,/ });
    expect(checked.getAttribute("aria-checked")).toBe("true");
    expect(checked.getAttribute("aria-label")).toBe("Qwen3-30B-A3B · IQ4_XS, From bartowski on Hugging Face");
  });

  it("searches every model into one flat list, says how many, and Esc clears it", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = within(menu).getByRole("combobox", { name: "Search models" });
    fireEvent.change(search, { target: { value: "70b" } });
    const rows = within(menu).getAllByRole("menuitemradio");
    expect(rows.map((r) => r.getAttribute("aria-label"))).toEqual([
      "llama-3.3-70b-versatile, Llama · Groq",
      "meta-llama/llama-3.3-70b-instruct:free, Llama · OpenRouter",
    ]);
    expect(within(menu).getByRole("status").textContent).toBe("2 models");
    expect(within(menu).queryAllByRole("menuitem").some((m) => m.getAttribute("aria-haspopup") === "menu")).toBe(false);
    fireEvent.keyDown(search, { key: "Escape" });
    expect((search as HTMLInputElement).value).toBe("");
    expect(within(menu).getByRole("menuitem", { name: "Anthropic, 1 model" })).toBeTruthy();
  });

  it("says so when nothing matches, with Manage models… under it", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    fireEvent.change(within(menu).getByRole("combobox", { name: "Search models" }), { target: { value: "grok" } });
    expect(within(menu).getByText("No models match ‘grok’.")).toBeTruthy();
    expect(within(menu).queryAllByRole("menuitemradio")).toHaveLength(0);
    expect(within(menu).getByRole("status").textContent).toBe("0 models");
    expect(within(menu).getByRole("menuitem", { name: "Manage models…" })).toBeTruthy();
    expect(within(menu).queryByRole("menuitem", { name: /for new chats/ })).toBeNull();
  });

  it("in a narrow window, a maker's models replace the list, with a way back", async () => {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 400 });
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    expect(within(menu).queryAllByRole("menuitem").some((m) => m.getAttribute("aria-haspopup") === "menu")).toBe(false);
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Anthropic, 1 model" }));
    expect(within(menu).getByRole("menuitemradio", { name: "claude-opus-5-5, Anthropic's API" })).toBeTruthy();
    const back = within(menu).getByRole("menuitem", { name: "Back to makers" });
    back.focus();
    fireEvent.keyDown(back, { key: "ArrowLeft" });
    expect(within(menu).getByRole("menuitem", { name: "Llama, 2 models" })).toBeTruthy();
  });

  it("shows one maker's models directly, without a submenu", async () => {
    const c = catalog();
    c.models = c.models.filter((m) => m.model_ref.includes("llama"));
    render(
      <ChatModelPicker
        catalog={c}
        presets={null}
        model={null}
        defaultModel={null}
        streaming={false}
        limited={{}}
        open
        onOpenChange={() => {}}
        onPick={() => {}}
        onSetDefault={() => {}}
        onSetUp={() => {}}
      />,
    );
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    expect(within(menu).getAllByRole("menuitemradio")).toHaveLength(2);
  });
});
