import { describe, expect, it } from "vitest";
import { fold, highlights, matches, words } from "./searchMatch";

describe("search matching", () => {
  it("ignores case and accents, and needs every word", () => {
    expect(fold("Café ÉCOLE")).toBe("cafe ecole");
    const ws = words("  cafe  ECOLE ");
    expect(ws).toEqual(["cafe", "ecole"]);
    expect(matches("École du café", ws)).toBe(true);
    expect(matches("École du thé", ws)).toBe(false);
  });

  it("matches nothing for a blank query", () => {
    expect(words("   ")).toEqual([]);
    expect(matches("Anything", [])).toBe(false);
  });

  it("marks each word where it is found, merging overlaps", () => {
    expect(highlights("Thesis chapter", ["thes"])).toEqual([[0, 4]]);
    expect(highlights("Reading plan, thesis year", ["plan", "thes"])).toEqual([
      [8, 12],
      [14, 18],
    ]);
    expect(highlights("Thesis", ["the", "hes"])).toEqual([[0, 4]]);
  });

  it("keeps the marks in step with accented titles", () => {
    expect(highlights("Café au lait", ["cafe"])).toEqual([[0, 4]]);
    expect(highlights("Un café", ["cafe"])).toEqual([[3, 7]]);
  });
});
