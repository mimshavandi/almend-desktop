// How fast the last answer from a model on this computer came out, for Settings › Performance.
// Kept in memory only, per run of the app; a model that doesn't report timings (a provider's)
// leaves it as it was.
import type { Usage } from "@dn-core/Usage";

export interface AnswerSpeed {
  /** Tokens written per second. */
  generate: number;
  /** Prompt tokens read per second, when the prompt wasn't already cached; else null. */
  prompt: number | null;
}

/** Fewest tokens an answer needs to count: the time is whole milliseconds. */
const MIN_TOKENS = 8;
/** More tokens a second than any model on a computer writes: the time is missing or partial. */
const MAX_RATE = 1000;

let last: AnswerSpeed | null = null;
const listeners = new Set<() => void>();

/** Called with each finished answer's usage. A 0 for the time means it wasn't reported. */
export function noteAnswerSpeed(u: Usage): void {
  // Very short answers (a bare tool call) time too coarsely to give a rate.
  if (u.gen_ms <= 0 || u.output_tokens < MIN_TOKENS) return;
  // The usage is summed over a run's steps. A step with no timing (a cloud model's) adds
  // tokens but no time, which would read as an impossible rate: such a run isn't counted.
  if (u.output_tokens / (u.gen_ms / 1000) > MAX_RATE) return;
  const fresh = u.input_tokens - u.cached_input_tokens;
  last = {
    generate: u.output_tokens / (u.gen_ms / 1000),
    prompt: u.prompt_ms > 0 && fresh > 0 ? fresh / (u.prompt_ms / 1000) : null,
  };
  listeners.forEach((l) => l());
}

export function lastAnswerSpeed(): AnswerSpeed | null {
  return last;
}

export function subscribeSpeed(l: () => void): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

/** For tests. */
export function resetAnswerSpeed(): void {
  last = null;
  listeners.forEach((l) => l());
}
