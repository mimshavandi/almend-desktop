import type { T } from "../messages/useT";
import { whenOf } from "./projectActivity";

/** The arguments of a message that picks its form by a count: the number, and the number as text. */
export const counted = (t: T, n: number) => ({ count: n, shown: t.num(n, { group: true }) });

/** When something happened, in the words of the project screens: "today", "yesterday", "3 days ago" or a date. */
export function whenIn(t: T, at: number): string {
  const w = whenOf(at);
  if (w.kind === "today") return t("projects-when-today");
  if (w.kind === "yesterday") return t("projects-when-yesterday");
  if (w.kind === "days") return t("projects-when-days", counted(t, w.days));
  return w.text;
}
