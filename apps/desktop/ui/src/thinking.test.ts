import { describe, expect, it } from "vitest";
import type { ModelCatalog } from "./ipc/types";
import { effectiveLevel, levelsFor, startingLevel } from "./thinking";

const catalog = (levels: string[] | undefined, def?: string) =>
  ({
    models: [
      { model_ref: "a", label: "A", source: "dev", capabilities: ["chat"], available: true, note: null, ...(levels ? { thinking_levels: levels } : {}) },
    ],
    settings: { slots: {}, ...(def ? { default_thinking: def } : {}) },
  }) as unknown as ModelCatalog;

describe("thinking levels (#1548)", () => {
  it("lists a model's levels in its own order, and none when the model or its list is missing", () => {
    expect(levelsFor(catalog(["high", "low"]), "a")).toEqual(["high", "low"]);
    expect(levelsFor(catalog(undefined), "a")).toEqual([]);
    expect(levelsFor(catalog(["low"]), "b")).toEqual([]);
    expect(levelsFor(null, "a")).toEqual([]);
    expect(levelsFor(catalog(["low"]), null)).toEqual([]);
  });

  it("uses the chat's own level, else the fallback, only while the model has it", () => {
    expect(effectiveLevel("low", "high", ["low", "high"])).toBe("low");
    expect(effectiveLevel(null, "high", ["low", "high"])).toBe("high");
    // A level of its own that the model lacks does not fall through to the fallback.
    expect(effectiveLevel("medium", "high", ["low", "high"])).toBeNull();
    expect(effectiveLevel(null, null, ["low"])).toBeNull();
    expect(effectiveLevel("off", null, ["off", "low"])).toBe("off");
  });

  it("starts a chat with the person's pick, else the default if the model has it", () => {
    expect(startingLevel("low", catalog(["low", "high"], "high"), "a")).toBe("low");
    expect(startingLevel(null, catalog(["low", "high"], "high"), "a")).toBe("high");
    expect(startingLevel(null, catalog(["low"], "high"), "a")).toBeNull();
    expect(startingLevel(null, catalog(undefined, "high"), "a")).toBeNull();
  });
});
