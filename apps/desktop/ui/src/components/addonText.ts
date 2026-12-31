// Words for add-on permissions, schedules and job runs (design system: AddonConsent and
// AddonsSettings). The consent dialog and the add-on's page use the same labels. The words are in
// the `addons` catalogue; each function takes the `t` of the screen that asks.

import type { AddonPermission, AddonPermissionView, JobDayUsage, JobRun, JobSchedule, MissedRunRule } from "../ipc/types";
import type { T } from "../messages/useT";

export const PERMISSION_ORDER: AddonPermission[] = [
  "chats.read",
  "memory",
  "knowledge.search",
  "tools.call",
  "notify",
  "network",
  "jobs",
  "models",
];

/** The arguments of a message that picks its form by a count: the number, and the number as text. */
export const counted = (t: T, n: number) => ({ count: n, shown: t.num(n, { group: true }) });

export function permissionLabel(t: T, p: AddonPermission): string {
  switch (p) {
    case "chats.read":
      return t("addons-perm-chats-read");
    case "memory":
      return t("addons-perm-memory");
    case "knowledge.search":
      return t("addons-perm-knowledge");
    case "tools.call":
      return t("addons-perm-tools");
    case "notify":
      return t("addons-perm-notify");
    case "network":
      return t("addons-perm-network");
    case "jobs":
      return t("addons-perm-jobs");
    case "models":
      return t("addons-perm-models");
  }
}

/**
 * The help under a permission, naming exactly what it reads or does. `node` is the paired Node's
 * name when the choice is for that Node: the models text then says "on ‹Node›" for "on this computer".
 * Its English is word for word the app's `addons::model::CONSENT_TEXT` (a Rust test checks the
 * catalogue).
 */
export function permissionHelp(t: T, v: AddonPermissionView, node?: string): string {
  switch (v.permission) {
    case "chats.read":
      return t("addons-help-chats-read");
    case "memory":
      return t("addons-help-memory");
    case "knowledge.search":
      return t("addons-help-knowledge");
    case "tools.call":
      return t("addons-help-tools", { tools: v.tools.join(", ") });
    case "notify":
      return t("addons-help-notify");
    case "network":
      return t("addons-help-network", { hosts: v.hosts.join(", ") });
    case "jobs":
      return t("addons-help-jobs");
    case "models":
      return node === undefined ? t("addons-help-models") : t("addons-help-models-node", { node });
  }
}

export function sortPermissions(v: AddonPermissionView[]): AddonPermissionView[] {
  return [...v].sort((a, b) => PERMISSION_ORDER.indexOf(a.permission) - PERMISSION_ORDER.indexOf(b.permission));
}

const pad = (n: number) => String(n).padStart(2, "0");

export function scheduleText(t: T, s: JobSchedule): string {
  if (s.kind === "daily_at") return t("addons-schedule-daily", { time: `${pad(s.hour)}:${pad(s.minute)}` });
  const h = s.secs / 3600;
  if (Number.isInteger(h)) return t("addons-schedule-hours", counted(t, h));
  return t("addons-schedule-minutes", counted(t, Math.round(s.secs / 60)));
}

/** Local time of a Unix time, as 07:00 today, or a short date before that. */
export function timeText(unix: number, now: number = Date.now() / 1000): string {
  const d = new Date(unix * 1000);
  const t = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const today = new Date(now * 1000);
  if (d.toDateString() === today.toDateString()) return t;
  return `${d.toLocaleDateString(undefined, { day: "numeric", month: "short" })} ${t}`;
}

/** "Tokens: 3,100 today · 18,400 in the last 7 days", or the sentence for a quiet week. */
export function tokensText(t: T, usage: JobDayUsage[]): string | null {
  const [first] = usage;
  if (first === undefined) return null;
  const week = usage.reduce((n, d) => n + d.tokens, 0);
  if (week === 0) return t("addons-tokens-none");
  return t("addons-tokens-today", { today: t.num(first.tokens, { group: true }), week: t.num(week, { group: true }) });
}

/** A day of the usage table, "Today", "Yesterday" or the date. `day` counts from 1970-01-01. */
export function dayText(t: T, day: number, today: number): string {
  if (day === today) return t("addons-day-today");
  if (day === today - 1) return t("addons-day-yesterday");
  return new Date(day * 86_400_000).toLocaleDateString(undefined, { day: "numeric", month: "short", timeZone: "UTC" });
}

/** A run skipped because it didn't fit the daily token budget (its stored reason is the error). */
export function isOverBudget(r: JobRun): boolean {
  return r.outcome === "skipped" && r.error !== null;
}

export function hoursText(t: T, secs: number): string {
  const h = Math.round(secs / 3600);
  if (h >= 1) return t("addons-within-hours", counted(t, h));
  return t("addons-within-minutes", counted(t, Math.max(1, Math.round(secs / 60))));
}

export type RuleChoice = "catch_up_once" | "ask" | "skip";

export function ruleLabel(t: T, r: MissedRunRule): string {
  switch (r.rule) {
    case "catch_up_once":
      return t("addons-rule-catch-up", { within: hoursText(t, r.fresh_for_secs) });
    case "ask":
      return t("addons-rule-ask");
    case "skip":
      return t("addons-rule-skip");
  }
}

/** One line for the latest run, as the design's status line says it. */
export function runText(t: T, r: JobRun): string {
  switch (r.outcome) {
    case "running":
      return r.late ? t("addons-run-late-running", { missed: timeText(r.scheduled_for) }) : t("addons-run-running");
    case "succeeded":
      return r.late
        ? t("addons-run-late-ran", { missed: timeText(r.scheduled_for), ran: timeText(r.started_at) })
        : t("addons-run-ran", { ran: timeText(r.started_at) });
    case "skipped":
      if (r.error !== null) return t("addons-run-skipped-reason", { when: timeText(r.scheduled_for), reason: r.error });
      return r.not_fresh
        ? t("addons-run-skipped-stale", { when: timeText(r.scheduled_for) })
        : t("addons-run-skipped", { when: timeText(r.scheduled_for) });
    case "failed":
      return r.error === null
        ? t("addons-run-failed", { when: timeText(r.started_at) })
        : t("addons-run-failed-reason", { when: timeText(r.started_at), reason: r.error });
    case "timed_out":
      return t("addons-run-timed-out", { when: timeText(r.started_at) });
    case "cancelled":
      return t("addons-run-cancelled", { when: timeText(r.started_at) });
    case "interrupted":
      return t("addons-run-interrupted", { when: timeText(r.started_at) });
  }
}

/** The help under "Read what ‹service› returns on ‹Node›" (design AddonServerGrant). */
export function nodeOriginHelp(t: T, addon: string, service: string, node: string): string {
  return t("addons-origin-help-node", { addon, service, node });
}

/** The help under "Read what ‹service› returns" (ADR-0022 Amendment A, design AddonConsent). */
export function originHelp(t: T, addon: string, service: string, granted: boolean): string {
  return t(granted ? "addons-origin-help-granted" : "addons-origin-help", { addon, service });
}
