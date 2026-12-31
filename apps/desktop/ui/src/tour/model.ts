// The first-run tour's checklist (design: FirstRunGuide). Pure: what the app reports (Facts)
// and what was saved (TourState) say which items are done, next, waiting or later. Nothing here
// touches the screen, and nothing is sent anywhere.

import type { TourState } from "../ipc/types";

export type ItemId =
  | "get-model"
  | "choose-model"
  | "first-message"
  | "open-artifact"
  | "projects"
  | "tools"
  | "approval"
  | "memory"
  | "skills"
  | "dictate"
  | "node";

/** In tour order. Must match `TOUR_ITEMS` in `src/settings.rs`. */
export const ITEMS: readonly ItemId[] = [
  "get-model",
  "choose-model",
  "first-message",
  "open-artifact",
  "projects",
  "tools",
  "approval",
  "memory",
  "skills",
  "dictate",
  "node",
];

/** The four that count toward "done"; the rest is Explore. */
export const ESSENTIALS: readonly ItemId[] = ["get-model", "choose-model", "first-message", "open-artifact"];

/** What the app reports. Every field is a fact about this computer, read from the app's own state. */
export interface Facts {
  /** A model download is running (started, queued or verifying). */
  downloading: boolean;
  /** 0 to 100 while `downloading`, or null when the size isn't known. */
  downloadPercent: number | null;
  /** A model is on this computer, or a provider key is saved: something can be chosen for chat. */
  hasModel: boolean;
  /** The Chat task has a model that is ready to answer. */
  chatModelSet: boolean;
  /** At least one answer finished in a chat. */
  hasAnswer: boolean;
  /** At least one artifact exists. */
  hasArtifact: boolean;
  /** The artifact pane has been opened on an artifact. */
  artifactOpened: boolean;
  /** A tool's approval was shown and answered. */
  approvalSeen: boolean;
  /** This build has dictation. Left out of the list when it doesn't. */
  hasDictation: boolean;
  /** This build has the Node (the paid features). Left out of the list when it doesn't. */
  hasNode: boolean;
}

/** Why an item is Later: a key of the tour text's `card.reasons`. */
export type Reason = "needsModel" | "needsArtifact" | "whenToolAsks";

export type ItemState =
  | { kind: "done" }
  | { kind: "next" }
  /** Open, but not the one the tour is on. */
  | { kind: "todo" }
  /** A download is running: how far it is, or null when the size isn't known. */
  | { kind: "waiting"; percent: number | null }
  | { kind: "later"; reason: Reason };

export interface Item {
  id: ItemId;
  state: ItemState;
}

/** Items the app itself can see happening: once true they stay done, saved with the tour. */
export function derivedDone(f: Facts): ItemId[] {
  const out: ItemId[] = [];
  // A running download is "waiting", not done: Get a model is done once a model is there.
  if (f.hasModel) out.push("get-model");
  if (f.chatModelSet) out.push("choose-model");
  if (f.hasAnswer) out.push("first-message");
  if (f.artifactOpened) out.push("open-artifact");
  if (f.approvalSeen) out.push("approval");
  return out;
}

/** Which items this build has (a feature it lacks is left out, never shown as Later). */
export function itemsFor(f: Facts): ItemId[] {
  return ITEMS.filter((id) => (id !== "dictate" || f.hasDictation) && (id !== "node" || f.hasNode));
}

/** The checklist: each item's state, with one "next" at most (the first open item). */
export function checklist(tour: TourState, f: Facts): Item[] {
  const done = new Set<string>([...tour.done, ...derivedDone(f)]);
  let nextTaken = false;
  const open = (): ItemState => {
    if (nextTaken) return { kind: "todo" };
    nextTaken = true;
    return { kind: "next" };
  };
  return itemsFor(f).map((id) => {
    if (done.has(id)) return { id, state: { kind: "done" } };
    switch (id) {
      case "get-model":
        return { id, state: f.downloading ? waiting(f) : open() };
      case "choose-model":
        return { id, state: f.hasModel ? open() : { kind: "later", reason: "needsModel" } };
      case "first-message":
        return { id, state: f.chatModelSet ? open() : { kind: "later", reason: "needsModel" } };
      case "open-artifact":
        return {
          id,
          state: f.hasArtifact ? open() : { kind: "later", reason: "needsArtifact" },
        };
      case "approval":
        return { id, state: { kind: "later", reason: "whenToolAsks" } };
      default:
        return { id, state: open() };
    }
  });
}

function waiting(f: Facts): ItemState {
  return { kind: "waiting", percent: f.downloadPercent === null ? null : Math.round(f.downloadPercent) };
}

/** "3 of 4 done": the four essentials only. */
export function essentialsDone(items: Item[]): { done: number; of: number } {
  const e = items.filter((i) => ESSENTIALS.includes(i.id));
  return { done: e.filter((i) => i.state.kind === "done").length, of: e.length };
}

/** The item the tour is on: the first one that is next. Null when nothing is next. */
export function current(items: Item[]): ItemId | null {
  return items.find((i) => i.state.kind === "next")?.id ?? null;
}

/** The saved state after the app saw something new, or the same object when nothing changed. */
export function withDerived(tour: TourState, f: Facts): TourState {
  const add = derivedDone(f).filter((id) => !tour.done.includes(id));
  return add.length === 0 ? tour : { ...tour, done: [...tour.done, ...add] };
}
