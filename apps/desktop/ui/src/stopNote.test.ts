import { describe, expect, it } from "vitest";
import { parseStop } from "./stopNote";

const ENGLISH = "This answer stopped at its limit of 200,000 tokens.";

describe("reading a stored stop note (#1163)", () => {
  it("takes the code, the values and the English sentence", () => {
    expect(parseStop(`stop:token_limit?limit=200000|${ENGLISH}`)).toEqual({
      note: { code: "token_limit", limit: 200000 },
      text: ENGLISH,
    });
    expect(parseStop("stop:length|The model hit its output limit.")).toEqual({
      note: { code: "length" },
      text: "The model hit its output limit.",
    });
    expect(parseStop("stop:tool_errors?tries=3&tool=read_file|x").note).toEqual({
      code: "tool_errors",
      tries: 3,
      tool: "read_file",
    });
    expect(parseStop("stop:time_limit?minutes=10|x").note).toEqual({ code: "time_limit", minutes: 10 });
    expect(parseStop("stop:model_failed?tries=3|x").note).toEqual({ code: "model_failed", tries: 3 });
    expect(parseStop("stop:repeated_call?tool=a&times=3|x").note).toEqual({ code: "repeated_call", tool: "a", times: 3 });
    expect(parseStop("stop:repeated_create?tool=a&times=4|x").note).toEqual({ code: "repeated_create", tool: "a", times: 4 });
  });

  it("shows a row with no code as it was written: an error from a provider, an older note", () => {
    for (const plain of [ENGLISH, "The model ran out of room.", "", "Stopped: the connection dropped | please retry?"]) {
      expect(parseStop(plain)).toEqual({ note: null, text: plain });
    }
  });

  it("keeps a `|` or a `?` of the English sentence whole", () => {
    const english = "Stopped: “a|b?c” failed 3 times | try again? Yes|no.";
    expect(parseStop(`stop:repeated_call?tool=a%7Cb%3Fc&times=3|${english}`)).toEqual({
      note: { code: "repeated_call", tool: "a|b?c", times: 3 },
      text: english,
    });
  });

  it("decodes a name that holds the format's own characters", () => {
    const note = parseStop("stop:repeated_call?tool=a%3Fb%26c%3Dd%7Ce%25f%20%C3%A9&times=3|x").note;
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
      const parsed = parseStop(bad);
      expect(parsed.note, bad).toBeNull();
      expect(parsed.text, bad).toBe(bad.slice(bad.indexOf("|") + 1));
    }
  });

  it("shows the whole value when a stored note has lost its sentence", () => {
    expect(parseStop("stop:token_limit?limit=5")).toEqual({ note: null, text: "stop:token_limit?limit=5" });
  });

  it("skips a pair with no name or no `=`, and uses the last value of a name given twice", () => {
    expect(parseStop("stop:token_limit?&=2&junk&limit=7|x").note).toEqual({ code: "token_limit", limit: 7 });
    expect(parseStop("stop:token_limit?limit=1&limit=2|x").note).toEqual({ code: "token_limit", limit: 2 });
  });
});
