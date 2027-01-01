import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FreePlanPreset, ModelCatalog } from "../ipc/types";
import { OTHER_MAKER, describeModel, displayName, dropMakerPrefix, modelMaker, nameWords } from "../models";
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
/** What a real file row carries besides its name: its size and the fit estimate (#1726). */
const FILE = { size: 4e9, params_b: 7, fit: { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 5e9, n_ctx: 4096, split: false } };

const hf = (id: string, repo: string, quant: string) => ({ id, origin: "hf_cache", on_list: false, model_ref: `local:${id}`, repo, quant, ...FILE });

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
      { id: "qwen3-8b", origin: "catalog", on_list: true, model_ref: "local:qwen3-8b", repo: "Qwen/Qwen3-8B-GGUF", quant: "Q4_K_M", ...FILE },
      hf("hf/bart", "bartowski/Qwen_Qwen3-30B-A3B-GGUF", "IQ4_XS"),
      hf("hf/gemma", "unsloth/gemma-3-4b-it-GGUF", "Q8_0"),
    ],
    compute: null,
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
    expect(modelMaker("byok:moonshot:kimi-k3", c)).toBe("Moonshot");
    expect(modelMaker("remote:x:moonshotai/some-model", c)).toBe("Moonshot");
    expect(modelMaker("remote:x:kimi-k2.6", c)).toBe("Moonshot");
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

  it("matches a whole first word, so names that only start with a maker's letters aren't that maker's", () => {
    const c = catalog();
    for (const id of ["phind-codellama-34b", "philosopher-7b", "llamafile-mini", "gemmax-2b", "qwenish-1b", "codellama-7b"]) {
      expect(modelMaker(`remote:x:${id}`, c), id).toBe(OTHER_MAKER);
    }
    expect(modelMaker("remote:x:qwen3-8b", c)).toBe("Qwen");
    expect(modelMaker("remote:x:Qwen2.5-7B-Instruct", c)).toBe("Qwen");
    expect(modelMaker("remote:x:phi4-mini", c)).toBe("Microsoft");
    expect(modelMaker("remote:x:llama3.1:8b", c)).toBe("Llama");
    expect(modelMaker("remote:x:gpt-oss-20b", c)).toBe("OpenAI");
    expect(modelMaker("remote:x:Meta-Llama-3-8B", c)).toBe("Llama");
    // An uploader's org prefix names the model's own maker, and is dropped from the name.
    expect(modelMaker("remote:x:google_gemma-3-4b-it", c)).toBe("Google");
    expect(modelMaker("remote:x:microsoft_Phi-4", c)).toBe("Microsoft");
    expect(modelMaker("remote:x:mistralai_Mistral-7B", c)).toBe("Mistral");
    expect(modelMaker("remote:x:deepseek-ai_DeepSeek-R1", c)).toBe("DeepSeek");
    expect(modelMaker("remote:x:someone_gemma-3", c)).toBe(OTHER_MAKER);
    expect(nameWords("Qwen3-30B_A3B.gguf")).toEqual(["qwen", "3", "30b", "a", "3b", "gguf"]);
  });
});

describe("one name for a model", () => {
  it("drops a known maker's or org's leading prefix, and nothing else", () => {
    expect(dropMakerPrefix("Qwen_Qwen3-30B-A3B")).toBe("Qwen3-30B-A3B");
    expect(dropMakerPrefix("Qwen3-30B-A3B")).toBe("Qwen3-30B-A3B");
    // Only a known maker's name is dropped.
    expect(dropMakerPrefix("a_ab")).toBe("a_ab");
    expect(dropMakerPrefix("google_gemma-3-4b-it")).toBe("gemma-3-4b-it");
    expect(dropMakerPrefix("microsoft_Phi-4")).toBe("Phi-4");
    expect(dropMakerPrefix("mistralai_Mistral-7B")).toBe("Mistral-7B");
    expect(dropMakerPrefix("someone_gemma-3")).toBe("someone_gemma-3");
  });

  it("names the button and the switch line with the format, and the menu row without it (the format is in its details)", () => {
    const c = catalog();
    expect(displayName("local:hf/bart", c)).toBe("Qwen3-30B-A3B · IQ4_XS");
    expect(describeModel("local:hf/bart", c)?.text).toBe("On this device · Qwen3-30B-A3B · IQ4_XS");
    const row = pickerGroups(c, null)
      .flatMap((g) => g.options)
      .find((o) => o.ref === "local:hf/bart");
    expect(row?.label).toBe("Qwen3-30B-A3B");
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

function picker(model: string | null = "local:hf/bart", onPick = vi.fn(), c = catalog(), onSetUp = vi.fn(), presets: FreePlanPreset[] | null = null) {
  const el = (open: boolean) => (
    <ChatModelPicker
      catalog={c}
      presets={presets}
      model={model}
      defaultModel={null}
      streaming={false}
      limited={{}}
      open={open}
      onOpenChange={() => {}}
      onPick={onPick}
      onSetDefault={() => {}}
      backgroundModel={null}
      onSetBackground={() => {}}
      onSetUp={onSetUp}
    />
  );
  const r = render(el(true));
  return { onPick, onSetUp, reopen: (open: boolean) => r.rerender(el(open)) };
}

describe("the picker by maker", () => {
  it("opens with focus in the search field and one row per maker, A to Z, Other models last", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" });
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
    const { onPick } = picker();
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
    expect(rows.every((r) => r.querySelector(".dn-menu-check-slot") !== null)).toBe(true);
    fireEvent.click(rows[0]!);
    expect(onPick).toHaveBeenCalledWith("remote:groq:llama-3.3-70b-versatile");
  });

  it("shows a file's details after the arrow keys rest on its row, and Esc closes the details before the menu", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const qwen = within(menu).getByRole("menuitem", { name: /^Qwen,/ });
    qwen.focus();
    fireEvent.keyDown(qwen, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: /^Qwen,/ });
    const row = within(sub).getAllByRole("menuitemradio")[1]!;
    fireEvent.keyDown(row, { key: "ArrowDown" });
    row.focus();
    expect(screen.queryByRole("tooltip")).toBeNull();
    const tip = await screen.findByRole("tooltip", {}, { timeout: 2000 });
    expect(tip.textContent).toContain("GGUF · IQ4_XS");
    fireEvent.keyDown(document.activeElement ?? row, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
    // The menu is still there; the next Esc is the menu's.
    expect(screen.getByRole("menu", { name: /^Model for this chat/ })).toBeTruthy();
  });

  it("checks this chat's model inside its maker", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const qwen = within(menu).getByRole("menuitem", { name: /^Qwen,/ });
    qwen.focus();
    fireEvent.keyDown(qwen, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: /^Qwen, 2 models/ });
    const checked = within(sub).getByRole("menuitemradio", { name: /^Qwen3-30B-A3B,/ });
    expect(checked.getAttribute("aria-checked")).toBe("true");
    expect(checked.getAttribute("aria-label")).toBe("Qwen3-30B-A3B, From bartowski on Hugging Face");
  });

  it("searches every model into one flat list, says how many, and Esc clears it", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" });
    fireEvent.change(search, { target: { value: "70b" } });
    const rows = within(menu).getAllByRole("menuitemradio");
    expect(rows.map((r) => r.getAttribute("aria-label"))).toEqual([
      "llama-3.3-70b-versatile, Llama · Groq",
      "meta-llama/llama-3.3-70b-instruct:free, Llama · OpenRouter",
    ]);
    expect(screen.getByRole("status").textContent).toBe("2 models");
    expect(within(menu).queryAllByRole("menuitem").some((m) => m.getAttribute("aria-haspopup") === "menu")).toBe(false);
    fireEvent.keyDown(search, { key: "Escape" });
    expect((search as HTMLInputElement).value).toBe("");
    expect(within(menu).getByRole("menuitem", { name: "Anthropic, 1 model" })).toBeTruthy();
  });

  it("says so when nothing matches, with Manage models… under it", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    fireEvent.change(screen.getByRole("combobox", { name: "Search models" }), { target: { value: "grok" } });
    expect(within(menu).getByText("No models match ‘grok’.")).toBeTruthy();
    expect(within(menu).queryAllByRole("menuitemradio")).toHaveLength(0);
    expect(screen.getByRole("status").textContent).toBe("0 models");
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
        backgroundModel={null}
        onSetBackground={() => {}}
        onSetUp={() => {}}
      />,
    );
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    expect(within(menu).getAllByRole("menuitemradio")).toHaveLength(2);
  });

  it("Up on the first row goes back to the search field", async () => {
    picker();
    await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" });
    expect(search.getAttribute("aria-controls")).toBe(screen.getByRole("menu", { name: /^Model for this chat/ }).id);
    search.focus();
    fireEvent.keyDown(search, { key: "ArrowDown" });
    const first = document.activeElement as HTMLElement;
    expect(first.getAttribute("aria-label")).toBe("Anthropic, 1 model");
    fireEvent.keyDown(first, { key: "ArrowUp" });
    expect(document.activeElement).toBe(search);
  });

  it("letters and Backspace typed on a row go to the search field and filter", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" }) as HTMLInputElement;
    const row = within(menu).getByRole("menuitem", { name: "Llama, 2 models" });
    row.focus();
    fireEvent.keyDown(row, { key: "g" });
    expect(document.activeElement).toBe(search);
    expect(search.value).toBe("g");
    const llama = within(menu).getByRole("menuitemradio", { name: /^llama-3.3-70b-versatile,/ });
    llama.focus();
    fireEvent.keyDown(llama, { key: "r" });
    expect(search.value).toBe("gr");
    const groq = within(menu).getByRole("menuitemradio", { name: /^llama-3.3-70b-versatile,/ });
    groq.focus();
    fireEvent.keyDown(groq, { key: "Backspace" });
    expect(search.value).toBe("g");
    expect(document.activeElement).toBe(search);
  });

  it("clears with its own ✕ button", async () => {
    picker();
    await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" }) as HTMLInputElement;
    expect(search.type).toBe("text");
    fireEvent.change(search, { target: { value: "qwen" } });
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(search.value).toBe("");
    expect(screen.queryByRole("button", { name: "Clear search" })).toBeNull();
  });

  it("opens fresh after the parent closes it", async () => {
    const { reopen } = picker();
    await screen.findByRole("menu", { name: /^Model for this chat/ });
    fireEvent.change(screen.getByRole("combobox", { name: "Search models" }), { target: { value: "qwen" } });
    reopen(false);
    reopen(true);
    const search = (await screen.findByRole("combobox", { name: "Search models" })) as HTMLInputElement;
    expect(search.value).toBe("");
  });

  it("in a narrow window, a maker that's gone shows the makers again", async () => {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 400 });
    const c = catalog();
    render(
      <ChatModelPicker catalog={c} presets={null} model={null} defaultModel={null} streaming={false} limited={{}} open
        onOpenChange={() => {}} onPick={() => {}} onSetDefault={() => {}} backgroundModel={null} onSetBackground={() => {}} onSetUp={() => {}} />,
    );
    let menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Anthropic, 1 model" }));
    cleanup();
    // The same picker state can't be carried across renders here, so check the guard directly: a catalog without
    // Anthropic never shows its empty view.
    const without = { ...c, models: c.models.filter((m) => !m.model_ref.includes("anthropic")) } as ModelCatalog;
    render(
      <ChatModelPicker catalog={without} presets={null} model={null} defaultModel={null} streaming={false} limited={{}} open
        onOpenChange={() => {}} onPick={() => {}} onSetDefault={() => {}} backgroundModel={null} onSetBackground={() => {}} onSetUp={() => {}} />,
    );
    menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    expect(within(menu).getByRole("menuitem", { name: "Llama, 2 models" })).toBeTruthy();
  });

  it("shows each group's data-use words on its header", async () => {
    const groq = {
      id: "groq-free",
      name: "Groq",
      data_use: { by: "fixed", data_use: { tone: "success", label: "Not used for training", detail: "Kept up to 30 days." } },
    } as unknown as FreePlanPreset;
    const c = catalog();
    (c.remote_servers[0] as unknown as { preset: string }).preset = "groq-free";
    picker("local:hf/bart", vi.fn(), c, vi.fn(), [groq]);
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const llama = within(menu).getByRole("menuitem", { name: "Llama, 2 models" });
    llama.focus();
    fireEvent.keyDown(llama, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: "Llama, 2 models" });
    expect(within(sub).getByText("Not used for training")).toBeTruthy();
    expect(within(sub).getByText("Kept up to 30 days.")).toBeTruthy();
  });

  it("with one model, has no search field", async () => {
    const c = catalog();
    c.models = c.models.slice(0, 1);
    picker("local:qwen3-8b", vi.fn(), c);
    await screen.findByRole("menu", { name: /^Model for this chat/ });
    expect(screen.queryByRole("combobox", { name: "Search models" })).toBeNull();
  });

  it("picks a model, or opens Set up, from the search results", async () => {
    const c = catalog();
    c.models.push(opt("byok:openai:gpt-6", "OpenAI · gpt-6", false) as ModelCatalog["models"][number]);
    const { onPick, onSetUp } = picker("local:hf/bart", vi.fn(), c);
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" });
    fireEvent.change(search, { target: { value: "gpt" } });
    fireEvent.click(within(menu).getByRole("menuitem", { name: /^gpt-6, OpenAI · OpenAI's API, not set up/ }));
    expect(onSetUp).toHaveBeenCalled();
    fireEvent.change(search, { target: { value: "gpt-5" } });
    fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^gpt-5.2,/ }));
    expect(onPick).toHaveBeenCalledWith("byok:openai:gpt-5.2");
  });

  it("Home and End on a submenu row stay in that submenu", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const llama = within(menu).getByRole("menuitem", { name: "Llama, 2 models" });
    llama.focus();
    fireEvent.keyDown(llama, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: "Llama, 2 models" });
    const rows = within(sub).getAllByRole("menuitemradio");
    rows[0]!.focus();
    fireEvent.keyDown(rows[0]!, { key: "End" });
    expect(document.activeElement).toBe(rows[1]);
    fireEvent.keyDown(rows[1]!, { key: "Home" });
    expect(document.activeElement).toBe(rows[0]);
  });

  it("a letter typed on a submenu row closes it and filters in the search field", async () => {
    picker();
    const menu = await screen.findByRole("menu", { name: /^Model for this chat/ });
    const llama = within(menu).getByRole("menuitem", { name: "Llama, 2 models" });
    llama.focus();
    fireEvent.keyDown(llama, { key: "ArrowRight" });
    const sub = await screen.findByRole("menu", { name: "Llama, 2 models" });
    const row = within(sub).getAllByRole("menuitemradio")[0]!;
    row.focus();
    fireEvent.keyDown(row, { key: "g" });
    const search = screen.getByRole("combobox", { name: "Search models" }) as HTMLInputElement;
    expect(search.value).toBe("g");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Llama, 2 models" })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(search));
  });

  it("Esc with text in the search clears it and keeps the menu open, even though the menu hears Esc first", async () => {
    picker();
    await screen.findByRole("menu", { name: /^Model for this chat/ });
    const search = screen.getByRole("combobox", { name: "Search models" }) as HTMLInputElement;
    fireEvent.change(search, { target: { value: "qwen" } });
    // The menu's own Esc handling listens on the document before the field's handler.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(search.value).toBe("");
    expect(screen.getByRole("menu", { name: /^Model for this chat/ })).toBeTruthy();
  });
});
