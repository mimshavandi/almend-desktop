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

/** "today", "yesterday", "3 days ago", or the date once it is a week or more ago. */
export function whenText(at: number, now = Date.now()): string {
  const days = Math.floor((startOfDay(now) - startOfDay(at)) / DAY);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  if (days < 7) return `${days} days ago`;
  return new Date(at).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

function startOfDay(t: number): number {
  const d = new Date(t);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}
