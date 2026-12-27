import { describe, expect, it } from "vitest";
import { AutoRepair, LIVE_WINDOW_MS, LiveVersions, MAX_AUTO_REPAIRS, errorSignature } from "./autoRepair";

describe("AutoRepair", () => {
  it("repairs a first error", () => {
    expect(new AutoRepair().decide("a", 1, "c1", "boom")).toEqual({ act: "repair", n: 1, of: MAX_AUTO_REPAIRS });
  });
  it("stops on the same error twice in a row, numbers aside", () => {
    const r = new AutoRepair();
    r.decide("a", 1, "c1", "No diagram type detected at line 3");
    expect(r.decide("a", 2, "c2", "No diagram type detected at line 4")).toMatchObject({ act: "stop", why: "same_error" });
  });
  it("stops when the repair left the content as it was", () => {
    const r = new AutoRepair();
    r.decide("a", 1, "c1", "one");
    expect(r.decide("a", 2, "c1", "two")).toMatchObject({ act: "stop", why: "same_content" });
  });
  it("does not call a version that reports again a repair that changed nothing", () => {
    const r = new AutoRepair();
    r.decide("a", 1, "c1", "one");
    // The frame reloaded and the same version reported once more.
    expect(r.decide("a", 1, "c1", "one")).toEqual({ act: "ignore" });
  });
  it("stops after the limit, and keeps chains apart per artifact", () => {
    const r = new AutoRepair();
    r.decide("a", 1, "c1", "one");
    r.decide("a", 2, "c2", "two");
    expect(r.decide("a", 3, "c3", "three")).toMatchObject({ act: "stop", why: "limit" });
  });
  it("makes at most two repairs across all artifacts between the person's messages", () => {
    const r = new AutoRepair();
    expect(r.decide("a", 1, "x", "one").act).toBe("repair");
    expect(r.decide("b", 1, "y", "two").act).toBe("repair");
    expect(r.decide("c", 1, "z", "three")).toMatchObject({ act: "stop", why: "limit_total" });
    r.reset();
    expect(r.decide("c", 1, "z", "three").act).toBe("repair");
  });
  it("starts again after a reset", () => {
    const r = new AutoRepair();
    r.decide("a", 1, "c1", "one");
    r.reset();
    expect(r.decide("a", 1, "c1", "one")).toMatchObject({ act: "repair", n: 1 });
  });
  it("makes one signature of an error whatever its numbers", () => {
    expect(errorSignature("x  at 12:4")).toBe(errorSignature("x at 3:99"));
  });
});

describe("LiveVersions", () => {
  it("knows only what the model made this session, and for a while", () => {
    const l = new LiveVersions();
    expect(l.isLive("a", 1)).toBe(false);
    l.note("a", 1, 1000);
    expect(l.isLive("a", 1, 1000 + LIVE_WINDOW_MS)).toBe(true);
    expect(l.isLive("a", 1, 1001 + LIVE_WINDOW_MS)).toBe(false);
    expect(l.isLive("a", 2, 1000)).toBe(false);
    expect(l.isLive("b", 1, 1000)).toBe(false);
  });
});

describe("a widened retry shares the budget", () => {
  it("spends the second of the two turns, then no more", () => {
    const a = new AutoRepair();
    expect(a.spend("x")).toBe(false); // nothing was decided yet
    a.decide("x", 1, "c1", "error one");
    expect(a.spend("x")).toBe(true);
    expect(a.spend("x")).toBe(false);
    // The budget is spent: a later error on a new version stops, and nothing new starts.
    expect(a.decide("x", 2, "c2", "error two").act).toBe("stop");
  });
  it("is limited by the total since the person's last message too", () => {
    const a = new AutoRepair();
    a.decide("x", 1, "c1", "one");
    a.decide("y", 1, "c1", "one");
    expect(a.spend("x")).toBe(false);
  });
});
