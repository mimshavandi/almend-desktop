// The thinking level of a chat (#1548): the words, what each says, and which levels a model has.
// The engine lists each model's levels; nothing here guesses them.

import type { ModelCatalog, ThinkingLevel } from "./ipc/types";

/** What the menu and the button say for each level. */
export const LEVEL_WORDS: Record<ThinkingLevel, string> = {
  off: "Off",
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  max: "Max",
};

const LEVEL_HELP: Record<ThinkingLevel, string> = {
  off: "Answers straight away",
  minimal: "Thinks as little as the model allows",
  low: "Thinks briefly",
  medium: "Thinks for a while",
  high: "Thinks at length. Slower, and uses more tokens",
  max: "Thinks as much as the model can. Slowest, and uses the most tokens",
};

/**
 * The word for `level` in a menu of `levels`: a model that only thinks or doesn't (Off and one more)
 * says "On" for the one more, as local models do.
 */
export function wordFor(level: ThinkingLevel, levels: ThinkingLevel[]): string {
  if (levels.length === 2 && levels[0] === "off" && level === levels[1]) return "On";
  return LEVEL_WORDS[level];
}

export const AUTO_HELP = "Thinks on questions, not on small edits to an artifact";

export const levelHelp = (l: ThinkingLevel, levels: ThinkingLevel[]) =>
  levels.length === 2 && levels[0] === "off" && l === levels[1] ? "Thinks before it answers" : LEVEL_HELP[l];

/** The levels `modelRef` has, in the order they are shown; none = no control for this model. */
export function levelsFor(catalog: ModelCatalog | null, modelRef: string | null): ThinkingLevel[] {
  if (catalog === null || modelRef === null) return [];
  return catalog.models.find((m) => m.model_ref === modelRef)?.thinking_levels ?? [];
}

/** The model's name as the thinking menu says it ("Claude Opus"), and whether it always thinks. */
export function alwaysThinks(catalog: ModelCatalog | null, modelRef: string | null): string | null {
  const m = catalog?.models.find((x) => x.model_ref === modelRef);
  if (m === undefined || m.thinking_always_on !== true) return null;
  return m.label.split(" · ").pop() ?? m.label;
}

/**
 * The level a chat shows and uses: its own choice, else the default for new chats, each only while
 * the model has it. `null` is Auto.
 */
export function effectiveLevel(
  own: ThinkingLevel | null,
  fallback: ThinkingLevel | null,
  levels: ThinkingLevel[],
): ThinkingLevel | null {
  const pick = own ?? fallback;
  return pick !== null && levels.includes(pick) ? pick : null;
}

/** The level a chat gets when it is made: the person's pick, else the default for new chats, if its model has it. */
export function startingLevel(
  own: ThinkingLevel | null,
  catalog: ModelCatalog | null,
  modelRef: string | null,
): ThinkingLevel | null {
  return effectiveLevel(own, catalog?.settings.default_thinking ?? null, levelsFor(catalog, modelRef));
}
