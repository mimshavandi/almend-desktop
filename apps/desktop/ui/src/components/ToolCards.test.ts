import { describe, expect, it } from "vitest";
import { showArgs } from "./ToolCards";
import { orderCards } from "./ChatView";

describe("showArgs", () => {
  it("shows invisible and bidi characters as escapes", () => {
    // U+202E RIGHT-TO-LEFT OVERRIDE would make "exe.txt" look like "txt.exe".
    const out = showArgs({ path: "report\u202Etxt.exe", note: "a\u200Bb", bell: "\u0007" });
    expect(out).toContain("report\\u{202E}txt.exe");
    expect(out).toContain("a\\u{200B}b");
    expect(out).not.toMatch(/[\u202E\u200B]/);
    expect(showArgs({ s: "a\u2028b\u2029c" })).toContain("a\\u{2028}b\\u{2029}c");
    // JSON already escapes C0 controls; they stay visible.
    expect(out).toContain("\\u0007");
  });
});

describe("orderCards", () => {
  const a = { id: "a1", title: "Pomodoro timer", type: "html", version: 1 } as never;
  const call = (name: string, status: string, summary = "") => ({ name, status, summary, call_id: name + status });
  it("keeps the failed call that came first above the card of the call that worked", () => {
    const failed = call("artifact_create", "error", "missing content");
    const ok = call("artifact_create", "done", JSON.stringify({ ok: true, id: "a1" }));
    const out = orderCards([failed, ok], [a]);
    expect(out.map((o) => o.kind)).toEqual(["call", "artifact"]);
  });
  it("shows one card per artifact however many calls changed it, and the rest last", () => {
    const made = call("artifact_create", "done", JSON.stringify({ id: "a1" }));
    const changed = call("artifact_rewrite", "done", JSON.stringify({ id: "a1" }));
    const other = { id: "b2", title: "x", type: "html", version: 1 } as never;
    const out = orderCards([made, changed], [a, other]);
    expect(out.map((o) => o.kind)).toEqual(["artifact", "artifact"]);
  });
});
