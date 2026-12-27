// How the model menu names the copies of one model (#1726).
import { describe, expect, it } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { pickerGroups, pickerRows, searchModels } from "./ChatModelPicker";

const fit = { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 21e9, n_ctx: 4096, split: false };
const file = (id: string, repo: string, quant: string, size: number, params_b: number) => ({
  id,
  origin: "hf_cache",
  on_list: false,
  model_ref: `local:${id}`,
  repo,
  quant,
  size,
  params_b,
  fit,
});
const m = (id: string) => ({ model_ref: `local:${id}`, label: id, source: "local", capabilities: ["chat"], available: true, note: null });

function catalog(): ModelCatalog {
  return {
    models: [m("hf/q4"), m("hf/iq4"), m("hf/gemma")],
    local_models: [
      // Files found on this computer have no parameter count (0): grouped by name, and no bits per weight.
      file("hf/q4", "Qwen/Qwen3-30B-A3B-GGUF", "Q4_K_M", 18.6e9, 0),
      file("hf/iq4", "unsloth/Qwen3-30B-A3B-GGUF", "IQ4_XS", 16.5e9, 0),
      file("hf/gemma", "unsloth/gemma-3-4b-it-GGUF", "Q8_0", 4.1e9, 0),
    ],
    compute: { mode: "shared_gpu", name: "Apple M3 Max", backend: "Metal", description: "" },
    providers: [],
    remote_servers: [],
  } as unknown as ModelCatalog;
}

describe("the model menu's rows for files on this computer", () => {
  const options = () => pickerGroups(catalog(), null).flatMap((g) => g.options);

  it("names a file without its format, says how it differs from its other copies, and keeps the details for the ⓘ", () => {
    const pick = (id: string) => options().find((o) => o.ref === `local:${id}`)!;
    const [q4, iq4, gemma] = [pick("hf/q4"), pick("hf/iq4"), pick("hf/gemma")] as const;
    expect(q4.label).toBe("Qwen3-30B-A3B");
    expect(q4.file?.plain).toBe("Best quality");
    expect(iq4.label).toBe("Qwen3-30B-A3B");
    expect(iq4.file?.plain).toBe("Smaller · uses about 2 GB less memory");
    // One copy: no plain line, but the details are there.
    expect(gemma.file?.plain).toBeNull();
    expect(gemma.file?.details.lines.map(([k]) => k)).toEqual(["Format", "File size", "Memory needed", "Runs on"]);
    expect(iq4.file?.details.title).toBe("Qwen3-30B-A3B · IQ4_XS");
    expect(iq4.file?.details.compare).toBe("A smaller copy of the same model: a little less exact, about 2 GB lighter.");
  });

  it("still finds a file by its format or its plain line when searching", () => {
    const c = catalog();
    const rows = pickerRows(pickerGroups(c, null), c);
    expect(searchModels(rows, "iq4_xs").map((r) => r.o.ref)).toEqual(["local:hf/iq4"]);
    expect(searchModels(rows, "best quality").map((r) => r.o.ref)).toEqual(["local:hf/q4"]);
  });
  it("compares catalogue files too: their labels end with the format, as the backend writes them", () => {
    const row = (id: string, quant: string, size: number) => ({ ...file(id, "Qwen/Qwen3-8B-GGUF", quant, size, 8.2), origin: "catalog", on_list: true });
    const c = {
      models: [{ ...m("q4"), label: "Qwen3 8B · Q4_K_M" }, { ...m("q8"), label: "Qwen3 8B · Q8_0" }],
      local_models: [row("q4", "Q4_K_M", 5e9), row("q8", "Q8_0", 8.7e9)],
      compute: null,
      providers: [],
      remote_servers: [],
    } as unknown as ModelCatalog;
    const options = pickerGroups(c, null).flatMap((g) => g.options);
    expect(options.map((o) => o.label)).toEqual(["Qwen3 8B", "Qwen3 8B"]);
    expect(options.map((o) => o.file?.plain)).toEqual(["Smaller · uses about 3.5 GB less memory", "Best quality"]);
  });
});
