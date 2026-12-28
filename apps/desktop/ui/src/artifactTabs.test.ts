import { describe, expect, it } from "vitest";
import { addTab, closeTab, tabsAfterLoad } from "./artifactTabs";

describe("addTab", () => {
  it("adds at the end and keeps the order", () => {
    expect(addTab(["a", "b"], "c")).toEqual(["a", "b", "c"]);
  });

  it("leaves an open tab where it is", () => {
    expect(addTab(["a", "b", "c"], "a")).toEqual(["a", "b", "c"]);
  });
});

describe("closeTab", () => {
  it("moves to the next tab when the shown one is closed", () => {
    expect(closeTab(["a", "b", "c"], "b", "b")).toEqual({ tabs: ["a", "c"], active: "c" });
    expect(closeTab(["a", "b", "c"], "a", "a")).toEqual({ tabs: ["b", "c"], active: "b" });
  });

  it("moves to the previous tab when there is no next one", () => {
    expect(closeTab(["a", "b", "c"], "c", "c")).toEqual({ tabs: ["a", "b"], active: "b" });
  });

  it("shows nothing after the last tab is closed", () => {
    expect(closeTab(["a"], "a", "a")).toEqual({ tabs: [], active: null });
  });

  it("keeps the shown tab when another is closed", () => {
    expect(closeTab(["a", "b", "c"], "c", "a")).toEqual({ tabs: ["b", "c"], active: "c" });
  });

  it("ignores a tab that isn't open", () => {
    expect(closeTab(["a", "b"], "a", "z")).toEqual({ tabs: ["a", "b"], active: "a" });
  });
});

describe("tabsAfterLoad", () => {
  it("starts a chat with its newest artifact", () => {
    expect(tabsAfterLoad(undefined, ["a", "b", "c"])).toEqual(["c"]);
    expect(tabsAfterLoad(undefined, [])).toEqual([]);
  });

  it("keeps the open tabs and their order, without artifacts that are gone", () => {
    expect(tabsAfterLoad(["c", "a", "x"], ["a", "b", "c"])).toEqual(["c", "a"]);
  });

  it("keeps a chat whose tabs were all closed closed", () => {
    expect(tabsAfterLoad([], ["a", "b"])).toEqual([]);
  });

  it("adds the artifact that was just made or changed, once", () => {
    expect(tabsAfterLoad(["a"], ["a", "b"], "b")).toEqual(["a", "b"]);
    expect(tabsAfterLoad(["a", "b"], ["a", "b"], "a")).toEqual(["a", "b"]);
    expect(tabsAfterLoad(undefined, ["a", "b"], "a")).toEqual(["a"]);
  });
});
