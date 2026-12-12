import { describe, expect, it } from "vitest";
import { joinClip, level, micProblem } from "./voice";

describe("dictation capture", () => {
  it("joins buffers into one clip, cut at the limit", () => {
    const clip = joinClip([new Float32Array([1, 2]), new Float32Array([3, 4])], 3);
    expect(Array.from(clip)).toEqual([1, 2, 3]);
  });

  it("names each microphone problem", () => {
    expect(micProblem(new DOMException("x", "NotAllowedError"))).toBe("refused");
    expect(micProblem(new DOMException("x", "NotFoundError"))).toBe("missing");
    expect(micProblem(new DOMException("x", "NotReadableError"))).toBe("busy");
    expect(micProblem(new Error("x"))).toBe("other");
  });

  it("silence has no level", () => {
    expect(level(new Float32Array(10))).toBe(0);
    expect(level(new Float32Array([1, -1]))).toBe(1);
  });
});
