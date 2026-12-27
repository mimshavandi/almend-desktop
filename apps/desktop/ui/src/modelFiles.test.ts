import { describe, expect, it } from "vitest";
import type { FitView } from "./ipc/types";
import { compareSentence, describeQuant, detailsText, fileDetails, idPart, plainLabels, runsOn, type FileCopy } from "./modelFiles";

const GB = 1e9;
const f = (id: string, group: string, quant: string, gb: number): FileCopy => ({ id, group, quant, size: gb * GB });

describe("plainLabels", () => {
  it("says nothing for a model with one copy", () => {
    expect(plainLabels([f("a", "Qwen3 8B", "Q4_K_M", 5)]).size).toBe(0);
  });

  it("calls the largest copy Best quality and says how much less memory the other needs", () => {
    const l = plainLabels([f("q4", "Qwen3 30B", "Q4_K_M", 18.6), f("iq4", "Qwen3 30B", "IQ4_XS", 16.5)]);
    expect(l.get("q4")).toBe("Best quality");
    expect(l.get("iq4")).toBe("Smaller · uses about 2 GB less memory");
  });

  it("rounds to the nearest half GB under 5 GB and to a whole GB above", () => {
    const l = plainLabels([f("a", "m", "Q8_0", 8), f("b", "m", "Q6_K", 5.4), f("c", "m", "Q4_K_M", 4.7)]);
    expect(l.get("b")).toBe("Smaller · uses about 2.5 GB less memory");
    expect(l.get("c")).toBe("Smallest · uses about 3.5 GB less memory");
    const big = plainLabels([f("a", "m", "Q8_0", 32.5), f("b", "m", "Q4_K_M", 18.6)]);
    expect(big.get("b")).toBe("Smaller · uses about 14 GB less memory");
  });

  it("names the smallest of three or more, and only then", () => {
    const three = plainLabels([f("a", "m", "Q8_0", 32.5), f("b", "m", "Q5_K_M", 21.7), f("c", "m", "IQ4_XS", 16.5)]);
    expect(three.get("b")).toBe("Smaller · uses about 11 GB less memory");
    expect(three.get("c")).toBe("Smallest · uses about 16 GB less memory");
    const two = plainLabels([f("a", "m", "Q8_0", 32.5), f("c", "m", "IQ4_XS", 16.5)]);
    expect(two.get("c")).toBe("Smaller · uses about 16 GB less memory");
  });

  it("reads About the same size under half a GB, and orders equal sizes by the format", () => {
    const l = plainLabels([f("x", "m", "IQ4_XS", 18.6), f("y", "m", "Q4_K_M", 18.6), f("z", "m", "Q4_0", 18.4)]);
    expect(l.get("y")).toBe("Best quality");
    expect(l.get("x")).toBe("About the same size");
    expect(l.get("z")).toBe("About the same size");
  });

  it("leaves a file whose size isn't known (0) out of the comparison", () => {
    const l = plainLabels([f("a", "m", "Q4_K_M", 4), f("b", "m", "Q8_0", 0)]);
    expect(l.size).toBe(0);
    const three = plainLabels([f("a", "m", "Q8_0", 8), f("b", "m", "Q4_K_M", 4), f("z", "m", "Q2_K", 0)]);
    expect(three.get("a")).toBe("Best quality");
    expect(three.get("b")).toBe("Smaller · uses about 4 GB less memory");
    expect(three.has("z")).toBe(false);
  });

  it("says nothing when the copies are one format at one size (the same file from two uploaders)", () => {
    expect(plainLabels([f("a", "m", "Q4_K_M", 18.6), f("b", "m", "Q4_K_M", 18.6)]).size).toBe(0);
  });

  it("compares copies of one model only, within the files it is given", () => {
    const files = [f("a", "Qwen3 30B", "Q8_0", 32.5), f("b", "Qwen3 8B", "Q4_K_M", 5), f("c", "Qwen3 30B", "Q4_K_M", 18.6)];
    const l = plainLabels(files);
    expect(l.has("b")).toBe(false);
    expect(l.get("a")).toBe("Best quality");
    // The same file on a screen that holds only the smaller copy and one more: it is the best there.
    expect(plainLabels([files[2]!, f("d", "Qwen3 30B", "IQ4_XS", 16.5)]).get("c")).toBe("Best quality");
  });

  it("is never worked out per model: an unknown model and an unknown format get lines too", () => {
    const l = plainLabels([f("a", "Zorbo 1B", "weird", 3), f("b", "Zorbo 1B", "", 1)]);
    expect(l.get("a")).toBe("Best quality");
    expect(l.get("b")).toBe("Smaller · uses about 2 GB less memory");
  });
});

describe("compareSentence", () => {
  const files = [f("a", "m", "Q8_0", 32.5), f("b", "m", "Q4_K_M", 18.6), f("c", "m", "Q4_0", 32.3), f("s", "solo", "Q4_K_M", 4)];
  it("compares a copy with the largest one", () => {
    expect(compareSentence(files[1]!, files)).toBe("A smaller copy of the same model: a little less exact, about 14 GB lighter.");
    expect(compareSentence(files[0]!, files)).toBe("The largest copy of this model here.");
    expect(compareSentence(files[2]!, files)).toBe("About the same size as the largest copy of this model here.");
  });
  it("has nothing to say for a lone copy", () => {
    expect(compareSentence(files[3]!, files)).toBeNull();
  });
});

describe("describeQuant", () => {
  it("puts the usual format names in words and leaves the others alone", () => {
    expect(describeQuant("Q4_K_M")).toBe("4-bit, medium");
    expect(describeQuant("IQ4_XS")).toBe("4-bit, extra small");
    expect(describeQuant("Q8_0")).toBe("8-bit");
    expect(describeQuant("BF16")).toBe("16-bit");
    expect(describeQuant("Q2_K")).toBe("2-bit");
    expect(describeQuant("MXFP4")).toBeNull();
  });
});

describe("runsOn", () => {
  it("says where the model runs, and that part of it is on the processor when it is split", () => {
    const shared = { mode: "shared_gpu", name: "Apple M3 Max", backend: "Metal", description: "" } as const;
    expect(runsOn(shared, false)).toBe("Graphics, Apple M3 Max (shared memory)");
    expect(runsOn(shared, true)).toBe("Graphics, Apple M3 Max (shared memory), part on the processor");
    expect(runsOn({ mode: "gpu", name: "RTX 4090", backend: "Vulkan", vram: 24e9, description: "" }, false)).toBe("Graphics card, RTX 4090");
    expect(runsOn({ mode: "cpu", reason: "no_gpu", description: "" }, true)).toBe("Processor");
    expect(runsOn(null, false)).toBeNull();
  });
});

describe("fileDetails", () => {
  const fit: FitView = { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 21.4 * GB, n_ctx: 4096, split: false };
  const shared = { mode: "shared_gpu", name: "Apple M3 Max", backend: "Metal", description: "" } as const;

  it("has the five lines, with bits per weight worked out from the size and the parameters", () => {
    const d = fileDetails({ name: "Qwen3 30B A3B", quant: "Q4_K_M", size: 18.6 * GB, paramsB: 30.5, fit, compute: shared, compare: null });
    expect(d.title).toBe("Qwen3 30B A3B · Q4_K_M");
    expect(d.lines).toEqual([
      ["Format", "GGUF · Q4_K_M (4-bit, medium)"],
      ["Bits per weight", "4.9"],
      ["File size", "18.6 GB"],
      ["Memory needed", "about 21 GB (with a 4,096-token chat)"],
      ["Runs on", "Graphics, Apple M3 Max (shared memory)"],
    ]);
  });

  it("has no size line, and no comparison, for a file whose size isn't known", () => {
    const files = [f("a", "m", "Q4_K_M", 4), f("z", "m", "Q8_0", 0)];
    const d = fileDetails({ name: "x", quant: "Q8_0", size: 0, paramsB: 8, fit: null, compute: null, compare: compareSentence(files[1]!, files) });
    expect(d.lines.map(([k]) => k)).toEqual(["Format"]);
    expect(d.compare).toBeNull();
  });

  it("leaves out a line it has no number for instead of guessing", () => {
    const d = fileDetails({ name: "x", quant: "", size: 2 * GB, paramsB: null, fit: null, compute: null, compare: "The largest copy of this model here." });
    expect(d.lines).toEqual([["File size", "2.0 GB"]]);
    expect(detailsText(d)).toBe("File size 2.0 GB. The largest copy of this model here.");
  });
});

describe("idPart", () => {
  it("keeps letters and digits, encodes the rest, and never gives two strings one id", () => {
    expect(idPart("abc123")).toBe("abc123");
    expect(idPart("a b")).toBe("a_20_b");
    expect(idPart("local:hf/a/b_c")).not.toBe(idPart("local:hf/a/b-c"));
    expect(idPart("a-b")).not.toBe(idPart("a_2d_b"));
  });
});
