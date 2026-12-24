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

  it("keeps a surrogate pair whole, and an accent written as a separate mark with its letter", () => {
    expect(highlights("Plan 😀", ["😀"])).toEqual([[5, 7]]);
    // "e" followed by U+0301
    expect(highlights("cafe\u0301 au lait", ["cafe"])).toEqual([[0, 5]]);
    expect(matches("cafe\u0301", ["cafe"])).toBe(true);
  });

  it("treats a capital sigma, a sigma and a final sigma alike", () => {
    expect(matches("ΟΔΟΣ", words("οδοσ"))).toBe(true);
    expect(matches("οδος", words("ΟΔΟΣ"))).toBe(true);
    expect(highlights("ΟΔΟΣ", ["οδοσ"])).toEqual([[0, 4]]);
  });
});
