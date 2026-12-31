import { describe, expect, it } from "vitest";
import { shownLang, textOf } from "./useT";

describe("the text a screen reads", () => {
  const t = textOf("chat", "en");

  it("joins names the way English does", () => {
    expect(t.list([])).toBe("");
    expect(t.list(["A"])).toBe("A");
    expect(t.list(["A", "B"])).toBe("A and B");
    expect(t.list(["A", "B", "C"])).toBe("A, B and C");
  });

  it("writes a number whole, with thousands separators, or with decimals", () => {
    expect(t.num(1840)).toBe("1840");
    expect(t.num(1840, { group: true })).toBe("1,840");
    expect(t.num(4.25, { decimals: 1 })).toBe("4.3");
  });

  it("shows English in an area that doesn't list the language", () => {
    expect(shownLang("chat", "de")).toBe("en");
    expect(textOf("chat", "de").lang).toBe("en");
    expect(shownLang("tour", "de")).toBe("de");
  });
});
