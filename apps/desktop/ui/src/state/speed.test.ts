import { afterEach, describe, expect, it } from "vitest";
import { lastAnswerSpeed, noteAnswerSpeed, resetAnswerSpeed } from "./speed";

const usage = (o: Record<string, number>) =>
  ({ input_tokens: 0, cached_input_tokens: 0, output_tokens: 0, gen_ms: 0, prompt_ms: 0, ...o }) as never;

afterEach(resetAnswerSpeed);

describe("answer speed", () => {
  it("is tokens written over the time spent writing, and the prompt read over its own time", () => {
    noteAnswerSpeed(usage({ input_tokens: 600, cached_input_tokens: 100, output_tokens: 90, gen_ms: 3000, prompt_ms: 1000 }));
    expect(lastAnswerSpeed()).toEqual({ generate: 30, prompt: 500 });
  });

  it("leaves the last figure alone when an answer reports no time (a provider's)", () => {
    noteAnswerSpeed(usage({ output_tokens: 90, gen_ms: 3000 }));
    noteAnswerSpeed(usage({ output_tokens: 500 }));
    expect(lastAnswerSpeed()?.generate).toBe(30);
  });

  it("ignores an answer too short to time", () => {
    noteAnswerSpeed(usage({ output_tokens: 2, gen_ms: 1 }));
    expect(lastAnswerSpeed()).toBeNull();
  });

  it("has no prompt speed when the whole prompt was cached", () => {
    noteAnswerSpeed(usage({ input_tokens: 50, cached_input_tokens: 50, output_tokens: 10, gen_ms: 1000, prompt_ms: 5 }));
    expect(lastAnswerSpeed()?.prompt).toBeNull();
  });
});
