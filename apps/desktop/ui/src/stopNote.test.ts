import { describe, expect, it } from "vitest";
import { parseStop, STOP_CODES } from "./stopNote";

/** Reads a note on the kind of message it belongs on. */
const read = (error: string) => parseStop(error, /^stop:(token_limit|length)\b/.test(error) ? "complete" : "error");

const ENGLISH = "This answer stopped at its limit of 200,000 tokens.";

describe("reading a stored stop note (#1163)", () => {
  it("takes the code, the values and the English sentence", () => {
    expect(read(`stop:token_limit?limit=200000|${ENGLISH}`)).toEqual({
      note: { code: "token_limit", limit: 200000 },
      text: ENGLISH,
    });
    expect(read("stop:length|The model hit its output limit.")).toEqual({
      note: { code: "length" },
      text: "The model hit its output limit.",
    });
    expect(read("stop:tool_errors?tries=3&tool=read_file|x").note).toEqual({
      code: "tool_errors",
      tries: 3,
      tool: "read_file",
    });
    expect(read("stop:time_limit?minutes=10|x").note).toEqual({ code: "time_limit", minutes: 10 });
    expect(read("stop:model_failed?tries=3|x").note).toEqual({ code: "model_failed", tries: 3 });
    expect(read("stop:repeated_call?tool=a&times=3|x").note).toEqual({ code: "repeated_call", tool: "a", times: 3 });
    expect(read("stop:repeated_create?tool=a&times=4|x").note).toEqual({ code: "repeated_create", tool: "a", times: 4 });
  });

  it("shows a row with no code as it was written: an error from a provider, an older note", () => {
    for (const plain of [ENGLISH, "The model ran out of room.", "", "Stopped: the connection dropped | please retry?"]) {
      expect(read(plain)).toEqual({ note: null, text: plain });
    }
  });

  it("keeps a `|` or a `?` of the English sentence whole", () => {
    const english = "Stopped: “a|b?c” failed 3 times | try again? Yes|no.";
    expect(read(`stop:repeated_call?tool=a%7Cb%3Fc&times=3|${english}`)).toEqual({
      note: { code: "repeated_call", tool: "a|b?c", times: 3 },
      text: english,
    });
  });

  it("decodes a name that holds the format's own characters", () => {
    const note = read("stop:repeated_call?tool=a%3Fb%26c%3Dd%7Ce%25f%20%C3%A9&times=3|x").note;
    expect(note).toEqual({ code: "repeated_call", tool: "a?b&c=d|e%f é", times: 3 });
  });

  it("shows the English of a note it can't read, and never throws", () => {
    for (const bad of [
      "stop:unknown_code?x=1|Something new.",
      "stop:token_limit|Missing its value.",
      "stop:token_limit?limit=abc|Not a number.",
      "stop:token_limit?limit=-5|Negative.",
      "stop:token_limit?limit=1e9|Exponent.",
      "stop:token_limit?limit=|Empty.",
      "stop:repeated_call?tool=%E0%A4%A&times=3|A bad escape.",
      "stop:repeated_call?tool=&times=3|No name.",
      "stop:tool_errors?tries=3|No tool.",
      "stop:?|No code.",
    ]) {
      const parsed = read(bad);
      expect(parsed.note, bad).toBeNull();
      expect(parsed.text, bad).toBe(bad.slice(bad.indexOf("|") + 1));
    }
  });

  it("shows the whole value when a stored note has lost its sentence", () => {
    expect(read("stop:token_limit?limit=5")).toEqual({ note: null, text: "stop:token_limit?limit=5" });
  });

  it("skips a pair with no name or no `=`, and uses the last value of a name given twice", () => {
    expect(read("stop:token_limit?&=2&junk&limit=7|x").note).toEqual({ code: "token_limit", limit: 7 });
    expect(read("stop:token_limit?limit=1&limit=2|x").note).toEqual({ code: "token_limit", limit: 2 });
  });

  it("reads a note only on the kind of message it belongs on", () => {
    const failed = "stop:model_failed?tries=3|Pick another model.";
    expect(parseStop(failed, "error").note).toEqual({ code: "model_failed", tries: 3 });
    // The same text on an answer that completed is just text: nothing is offered for it.
    expect(parseStop(failed, "complete")).toEqual({ note: null, text: failed });
    expect(parseStop(failed, "cancelled")).toEqual({ note: null, text: failed });
    expect(parseStop(failed, "streaming")).toEqual({ note: null, text: failed });
    const limit = "stop:token_limit?limit=5|This answer stopped.";
    expect(parseStop(limit, "complete").note).toEqual({ code: "token_limit", limit: 5 });
    expect(parseStop(limit, "error")).toEqual({ note: null, text: limit });
    for (const code of ["time_limit", "repeated_call", "repeated_create", "tool_errors", "tool_refused"]) {
      expect(parseStop(`stop:${code}?minutes=1&tool=t&times=3&tries=3&why=w|x`, "complete").note, code).toBeNull();
    }
  });

  it("holds a name to the same rules as the engine: one line, no direction controls, cut short", () => {
    const note = (tool: string) => read(`stop:repeated_call?tool=${encodeURIComponent(tool)}&times=3|x`).note;
    expect(note("a\nb\u0007c\u202Ed\u2069e\u200Ff")).toEqual({ code: "repeated_call", tool: "abcdef", times: 3 });
    const long = note("😀".repeat(100)) as { tool: string };
    expect([...long.tool]).toHaveLength(64);
    // Nothing is left of a name made only of such characters: the note is unreadable, English shows.
    expect(note("\u202E\u2069")).toBeNull();
  });

  it("reads a refusal with the tool's reason as one clean line, cut short, and needs a reason", () => {
    const n = (why: string) => read(`stop:tool_refused?tries=3&tool=artifact_create&why=${encodeURIComponent(why)}|x`).note;
    expect(n("\n missing field `layout`.\u202E\nsecond")).toEqual({ code: "tool_refused", tries: 3, tool: "artifact_create", why: "missing field `layout`." });
    expect([...(n("x".repeat(500)) as { why: string }).why]).toHaveLength(200);
    expect(n("\u202E")).toBeNull();
    // The final full stop is the sentence's, in every language: none is kept, a reason of only full stops is no reason.
    expect(n("missing field `layout`...")).toEqual({ code: "tool_refused", tries: 3, tool: "artifact_create", why: "missing field `layout`" });
    expect(n("Use v1.2.")).toEqual({ code: "tool_refused", tries: 3, tool: "artifact_create", why: "Use v1.2" });
    expect(n(" . ")).toBeNull();
    expect(read("stop:tool_refused?tries=3&tool=artifact_create|x").note).toBeNull();
  });

  it("lists a code for every note the parser can read", () => {
    expect([...STOP_CODES]).toEqual([
      "time_limit",
      "token_limit",
      "length",
      "repeated_call",
      "repeated_create",
      "model_failed",
      "tool_errors",
      "tool_refused",
    ]);
    const values = "?minutes=1&limit=1&tool=t&times=3&tries=3&why=w";
    for (const code of STOP_CODES) {
      const status = code === "token_limit" || code === "length" ? "complete" : "error";
      expect(parseStop(`stop:${code}${values}|x`, status).note?.code, code).toBe(code);
    }
  });
});
