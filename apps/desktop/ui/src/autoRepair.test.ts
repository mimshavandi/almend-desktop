import { describe, expect, it } from "vitest";
import { AutoRepair, MAX_AUTO_REPAIRS, errorSignature } from "./autoRepair";

describe("AutoRepair", () => {
  it("repairs a first error", () => {
    expect(new AutoRepair().decide("a", "c1", "boom")).toEqual({ act: "repair", n: 1, of: MAX_AUTO_REPAIRS });
  });
  it("stops on the same error twice in a row, numbers aside", () => {
    const r = new AutoRepair();
    r.decide("a", "c1", "No diagram type detected at line 3");
    const d = r.decide("a", "c2", "No diagram type detected at line 4");
    expect(d).toMatchObject({ act: "stop", why: "same_error" });
  });
  it("stops when the repair left the content as it was", () => {
    const r = new AutoRepair();
    r.decide("a", "c1", "one");
    expect(r.decide("a", "c1", "two")).toMatchObject({ act: "stop", why: "same_content" });
  });
  it("stops after the limit, and keeps chains apart per artifact", () => {
    const r = new AutoRepair();
    r.decide("a", "c1", "one");
    r.decide("a", "c2", "two");
    expect(r.decide("a", "c3", "three")).toMatchObject({ act: "stop", why: "limit" });
    expect(r.decide("b", "x", "one")).toMatchObject({ act: "repair", n: 1 });
  });
  it("starts again after a reset", () => {
    const r = new AutoRepair();
    r.decide("a", "c1", "one");
    r.reset("a");
    expect(r.decide("a", "c1", "one")).toMatchObject({ act: "repair", n: 1 });
  });
  it("makes one signature of an error whatever its numbers", () => {
    expect(errorSignature("x  at 12:4")).toBe(errorSignature("x at 3:99"));
  });
});
