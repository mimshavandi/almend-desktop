import type { Conversation, Id, ProjectSummary } from "../ipc/types";

const DAY = 86_400_000;

/** When each project was last used, by id: its newest chat, or the project itself. */
export function activityByProject(projects: ProjectSummary[], chats: Conversation[]): Record<Id, number> {
  const out: Record<Id, number> = {};
  for (const p of projects) out[p.id] = p.updated_at;
  for (const c of chats) {
    const at = out[c.project_id ?? ""];
    if (c.project_id !== null && at !== undefined && c.updated_at > at) out[c.project_id] = c.updated_at;
  }
  return out;
}

/** When something happened, said in parts: today, yesterday, so many days ago, or the date written out. */
export type When = { kind: "today" } | { kind: "yesterday" } | { kind: "days"; days: number } | { kind: "date"; text: string };

/** The day it was, or the date (with the year when it is not this year) once it is a week or more ago. */
export function whenOf(at: number, now = Date.now()): When {
  const days = Math.floor((startOfDay(now) - startOfDay(at)) / DAY);
  if (days <= 0) return { kind: "today" };
  if (days === 1) return { kind: "yesterday" };
  if (days < 7) return { kind: "days", days };
  const d = new Date(at);
  // Older than this year: with the year, so "12 Mar" is never a guess.
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return {
    kind: "date",
    text: d.toLocaleDateString(undefined, sameYear ? { day: "numeric", month: "short" } : { day: "numeric", month: "short", year: "numeric" }),
  };
}

/** "today", "yesterday", "3 days ago", or the date: in English, for the pages that are not translated yet. */
export function whenText(at: number, now = Date.now()): string {
  const w = whenOf(at, now);
  return w.kind === "today" ? "today" : w.kind === "yesterday" ? "yesterday" : w.kind === "days" ? `${w.days} days ago` : w.text;
}

function startOfDay(t: number): number {
  const d = new Date(t);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}
