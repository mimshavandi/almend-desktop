// The artifact pane's open tabs, kept per chat for the session (a closed tab is still in the
// pane's "more" menu). Pure functions: App.tsx holds the state.

import type { Id } from "./ipc/types";

/** `tabs` with `id` added at the end; unchanged if it is already open (its place is kept). */
export function addTab(tabs: readonly Id[], id: Id): Id[] {
  return tabs.includes(id) ? [...tabs] : [...tabs, id];
}

/**
 * Closing `id`: the tabs without it, and which one is shown afterwards. Closing the shown tab
 * moves to the next one, else the previous one, and none when it was the last. Closing another
 * tab leaves the shown one as it is.
 */
export function closeTab(
  tabs: readonly Id[],
  active: Id | null,
  id: Id,
): { tabs: Id[]; active: Id | null } {
  const at = tabs.indexOf(id);
  if (at === -1) return { tabs: [...tabs], active };
  const rest = tabs.filter((t) => t !== id);
  if (active !== id) return { tabs: rest, active };
  return { tabs: rest, active: rest[at] ?? rest[at - 1] ?? null };
}

/**
 * The tabs a chat has after its artifacts were loaded: what was open before, without artifacts
 * that are gone; a chat that never had tabs starts with its newest artifact; `focus` (just made
 * or changed) is added.
 */
export function tabsAfterLoad(before: readonly Id[] | undefined, all: readonly Id[], focus?: Id): Id[] {
  const tabs = before === undefined ? (focus === undefined && all.length > 0 ? [all[all.length - 1]!] : []) : before.filter((t) => all.includes(t));
  return focus === undefined ? tabs : addTab(tabs, focus);
}
