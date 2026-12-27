import { describe, expect, it } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { cachedName, cachedOwner, describeModel, uploadLine } from "../models";
import { pickerGroups } from "./ChatModelPicker";

/** What a real file row carries besides its name: its size and the fit estimate (#1726). */
const FILE = { size: 4e9, params_b: 7, fit: { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 5e9, n_ctx: 4096, split: false } };

const m = (ref: string, label: string) => ({ model_ref: ref, label, source: "local", capabilities: ["chat"], available: true, note: null });
const cached = (id: string, repo: string, quant: string) => ({ id, origin: "hf_cache", on_list: false, model_ref: `local:${id}`, repo, quant, ...FILE });

function catalog(): ModelCatalog {
  return {
    models: [
      m("local:qwen3-8b", "Qwen3 8B (Q4_K_M)"),
      m("local:hfcache/Qwen/Qwen3-30B-A3B-GGUF/Qwen3-30B-A3B-Q4_K_M", "Qwen3-30B-A3B-GGUF"),
      m("local:hfcache/bartowski/Qwen_Qwen3-30B-A3B-GGUF/Qwen_Qwen3-30B-A3B-Q4_K_M", "Qwen_Qwen3-30B-A3B-GGUF"),
    ],
    local_models: [
      cached("hfcache/Qwen/Qwen3-30B-A3B-GGUF/Qwen3-30B-A3B-Q4_K_M", "Qwen/Qwen3-30B-A3B-GGUF", "Q4_K_M"),
      cached("hfcache/bartowski/Qwen_Qwen3-30B-A3B-GGUF/Qwen_Qwen3-30B-A3B-Q4_K_M", "bartowski/Qwen_Qwen3-30B-A3B-GGUF", "Q4_K_M"),
    ],
    compute: null,
    providers: [],
    remote_servers: [],
  } as unknown as ModelCatalog;
}

describe("models found on this computer (#1049)", () => {
  it("names a repository without -GGUF and says whose upload it is", () => {
    expect(cachedName("Qwen/Qwen3-30B-A3B-GGUF")).toBe("Qwen3-30B-A3B");
    expect(cachedName("google/gemma-3-4b-it")).toBe("gemma-3-4b-it");
    expect(cachedOwner("bartowski/Qwen_Qwen3-30B-A3B-GGUF")).toBe("bartowski");
    expect(uploadLine("bartowski/Qwen_Qwen3-30B-A3B-GGUF")).toBe("From bartowski on Hugging Face");
    expect(cachedName("owner/")).toBe("");
    expect(uploadLine("loose-file")).toBe("From a file on this computer");
  });

  it("puts cache files in their own group after the catalog's, each with its uploader", () => {
    const groups = pickerGroups(catalog(), null);
    expect(groups.map((g) => g.name)).toEqual(["On this device", "Found on this computer"]);
    expect(groups[0]!.options.map((o) => o.ref)).toEqual(["local:qwen3-8b"]);
    const found = groups[1]!.options;
    // bartowski's "Qwen_" prefix is dropped; whose upload it is stays on the second line.
    expect(found.map((o) => o.label)).toEqual(["Qwen3-30B-A3B", "Qwen3-30B-A3B"]);
    expect(found.map((o) => o.source)).toEqual(["From Qwen on Hugging Face", "From bartowski on Hugging Face"]);
    expect(groups[0]!.options.every((o) => o.source === null)).toBe(true);
    // Only the files that aren't in Almend's list carry the label (#1248).
    expect(groups[0]!.options.map((o) => o.unlisted)).toEqual([false]);
    expect(found.map((o) => o.unlisted)).toEqual([true, true]);
  });

  it("lists a cache file that is a catalogue model as that model, with no label (#1641)", () => {
    const c = catalog();
    c.models.push(m("local:qwen3-8b-q4_k_m", "Qwen3 8B (Q4_K_M)") as never);
    c.local_models.push({ ...cached("qwen3-8b-q4_k_m", "Qwen/Qwen3-8B-GGUF", "Q4_K_M"), on_list: true } as never);
    const groups = pickerGroups(c, null);
    expect(groups.map((g) => g.name)).toEqual(["On this device", "Found on this computer"]);
    const listed = groups[0]!.options.find((o) => o.ref === "local:qwen3-8b-q4_k_m")!;
    expect(listed.unlisted).toBe(false);
    expect(listed.source).toBeNull();
    // It keeps its catalogue name, not the cache repository's, everywhere the model is named.
    expect(listed.label).toBe("Qwen3 8B");
    expect(describeModel("local:qwen3-8b-q4_k_m", c)?.text).toBe("On this device · Qwen3 8B");
    expect(groups[1]!.options.map((o) => o.ref)).not.toContain("local:qwen3-8b-q4_k_m");
  });
});
