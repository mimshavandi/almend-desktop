// What each checklist item points at (design: FirstRunGuide). What it says is in `text/`:
// Almend's own static strings only, in the person's language. A coachmark never shows model
// output, a file name or text anyone wrote.

import type { ItemId } from "./model";
import type { TourText } from "./text";

/**
 * The text of a coachmark for `id`, given the control it points at (null when it isn't on screen).
 * It is HTML: driver.js sets a step's text as HTML, so these are fixed strings with `<strong>`
 * only: nothing from the app, a person or a model is ever put in them.
 *
 * "Choose it for chat" names the control that is really there: the row shows a button ("Use for
 * Chat") when Chat is the only task left for the model, and a menu ("Set as default") when more are.
 * The control says which it is in `data-tour-control` (SetDefault.tsx). The names are bold, as in the design.
 */
export function coachText(t: TourText, id: ItemId, control: Element | null): string {
  if (id === "choose-model") {
    const form = control?.getAttribute("data-tour-control");
    if (form === "button" || form === "menu") return t.chooseModel[form];
  }
  return t.steps[id].text;
}

/** Items that need the person to do something; the rest are looks, done with Next. */
export const ACTION: ReadonlySet<ItemId> = new Set<ItemId>(["get-model", "choose-model", "first-message", "open-artifact"]);

/** The attribute a real control carries to be pointed at: `data-tour="<id>"`. */
export const target = (id: ItemId) => `[data-tour="${id}"]`;
