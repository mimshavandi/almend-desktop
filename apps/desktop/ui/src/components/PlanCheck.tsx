// Settings › Plan's check line and renewal row (#2034, design: PlanCheck). The plan's own
// check runs in PlanSettings; this draws what it found.

import { RefreshCw } from "lucide-react";
import type { ReactNode } from "react";
import { localeOf } from "../i18n";
import type { PlanView, Subscription } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { Button, ICON } from "./primitives";

/** Where the last check stands: nothing yet, running, or what it found. */
export type CheckLine =
  | { kind: "idle" }
  | { kind: "running" }
  | { kind: "same" }
  | { kind: "changed" }
  | { kind: "offline" }
  | { kind: "node-away" }
  | { kind: "failed"; reason: string };

/** A time of day and a short date, both in the language the text is shown in. */
function parts(t: T, ms: number): { time: string; date: string; today: boolean } {
  const d = new Date(ms);
  const locale = localeOf(t.lang);
  return {
    time: d.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" }),
    date: d.toLocaleDateString(locale, { day: "numeric", month: "short" }),
    today: new Date().toDateString() === d.toDateString(),
  };
}

/** "12 March 2027", in the language the text is shown in. */
function longDate(t: T, unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString(localeOf(t.lang), {
    day: "numeric",
    month: "long",
    year: "numeric",
  });
}

function idleText(t: T, view: PlanView, readAt: number): string {
  const sub = view.subscription;
  if (view.from_service && sub !== null) {
    const p = parts(t, sub.checked_at * 1000);
    return p.today ? t("checked-today", { time: p.time }) : t("checked-on", { date: p.date, time: p.time });
  }
  if (Date.now() - readAt < 60_000) return t("checked-here-now");
  const p = parts(t, readAt);
  return p.today ? t("checked-here-today", { time: p.time }) : t("checked-here-on", { date: p.date, time: p.time });
}

function resultText(t: T, line: CheckLine, view: PlanView): ReactNode {
  switch (line.kind) {
    case "idle":
      return null;
    case "running":
      return t("checking");
    case "same":
      return (
        <>
          <strong>{t("check-same")}</strong> {t("check-same-detail")}
        </>
      );
    case "changed":
      return <strong>{t("check-changed")}</strong>;
    case "offline": {
      const sub = view.subscription;
      if (!view.from_service || sub === null) return t("check-offline");
      const p = parts(t, sub.checked_at * 1000);
      const when = p.today ? t("when-today", { time: p.time }) : t("when-on", { date: p.date, time: p.time });
      return `${t("check-offline")} ${t("check-last", { when })}`;
    }
    case "node-away":
      return t("check-node-away");
    case "failed":
      return t("check-failed", { reason: line.reason });
  }
}

/** The line at the bottom of "Your plan": when it was checked, Check now, and the result. Only
 * the result is announced; the idle time isn't, so an unchanged check says nothing. */
export function PlanCheckLine({
  line,
  view,
  readAt,
  button,
  onCheck,
}: {
  line: CheckLine;
  view: PlanView;
  readAt: number;
  /** False where another part of the screen has its own Check now. */
  button: boolean;
  onCheck: () => void;
}) {
  const t = useT("plan");
  return (
    <div className="plan-check">
      <span>
        {line.kind === "idle" && idleText(t, view, readAt)}
        <span role="status">{resultText(t, line, view)}</span>
      </span>
      {button && (
        <Button size="sm" loading={line.kind === "running"} icon={<RefreshCw {...ICON} aria-hidden="true" />} onClick={onCheck}>
          {t("check-now")}
        </Button>
      )}
    </div>
  );
}

/** The first row of a paid plan's facts: when it renews or ends, or until when it runs; null
 * with no date to show. */
export function RenewalRow({ sub, end, plan }: { sub: Subscription | null; end: number | null; plan: string }) {
  const t = useT("plan");
  // A missing date falls back to the licence's end, never to today.
  const endsAt = sub?.ends_at ?? end;
  if (sub?.state === "cancelled" && endsAt !== null) {
    return (
      <>
        <dt>{t("renewal")}</dt>
        <dd>
          {t("ends-on-cancelled", { date: longDate(t, endsAt) })}
          <div className="dn-help">{t("ends-help-cancelled", { plan })}</div>
        </dd>
      </>
    );
  }
  if (sub?.state === "ended" && endsAt !== null) {
    return (
      <>
        <dt>{t("renewal")}</dt>
        <dd>
          {t("ends-on", { date: longDate(t, endsAt) })}
          <div className="dn-help">{t("ends-help")}</div>
        </dd>
      </>
    );
  }
  // Only while it renews: payment due has its own warning with its date.
  if (sub?.state === "active" && sub.renews_at !== undefined) {
    return (
      <>
        <dt>{t("renewal")}</dt>
        <dd>{t("renews-on", { date: longDate(t, sub.renews_at) })}</dd>
      </>
    );
  }
  if (end === null) return null;
  return (
    <>
      <dt>{t("until")}</dt>
      <dd>{longDate(t, end)}</dd>
    </>
  );
}
