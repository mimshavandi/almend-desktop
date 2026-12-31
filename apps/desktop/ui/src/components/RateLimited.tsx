// The answer stopped because the provider is limiting requests (HTTP 429, #854). Nothing
// retries on its own and nothing switches model: the person waits, or chooses another
// model. Every value comes from closed fields the app parsed; no provider text is shown.

import { RotateCcw } from "lucide-react";
import { useEffect, useState } from "react";
import type { RecoveryAction } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { Button, ICON, InlineMessage } from "./primitives";

export type RateLimit = Extract<RecoveryAction, { action: "rate_limited" }>;

/** When the limit resets, as a time on the clock; null when the provider didn't say. */
export function resetAt(limit: RateLimit, receivedAt: number): number | null {
  return limit.resets_in_seconds === null ? null : receivedAt + limit.resets_in_seconds * 1000;
}

export function limitDetail(limit: RateLimit, t: T): string | null {
  const requests = limit.kind === "requests";
  if (limit.used !== null && limit.of !== null && (requests || limit.kind === "tokens")) {
    const amount = { used: t.num(limit.used, { group: true }), of: t.num(limit.of, { group: true }) };
    return requests ? t("limit-used-requests", amount) : t("limit-used-tokens", amount);
  }
  if (requests) return t("limit-reached-requests");
  if (limit.kind === "tokens") return t("limit-reached-tokens");
  return null;
}

/** A time of day, written the way the computer's clock is set (12 or 24 hours), not by the language. */
function clock(at: number): string {
  return new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export function RateLimitedMessage({
  message,
  limit,
  receivedAt,
  canRetry,
  onRetry,
  onChooseModel,
  switched = false,
}: {
  message: string;
  limit: RateLimit;
  receivedAt: number;
  canRetry: boolean;
  onRetry: () => void;
  onChooseModel?: (() => void) | undefined;
  /** The chat has another model now (#878): sending again doesn't wait for this limit. */
  switched?: boolean;
}) {
  const t = useT("chat");
  const at = resetAt(limit, receivedAt);
  const [now, setNow] = useState(() => Date.now());
  const waiting = !switched && at !== null && now < at;
  useEffect(() => {
    if (at === null || Date.now() >= at) return;
    const timer = window.setTimeout(() => setNow(Date.now()), at - Date.now());
    return () => window.clearTimeout(timer);
  }, [at]);
  const detail = limitDetail(limit, t);
  return (
    <InlineMessage
      tone="warning"
      action={
        <>
          {canRetry && (
            <Button
              size="sm"
              icon={<RotateCcw {...ICON} aria-hidden="true" />}
              disabled={waiting}
              onClick={onRetry}
            >
              {switched ? t("limit-send-again") : waiting ? t("limit-retry-at", { time: clock(at) }) : t("try-again")}
            </Button>
          )}
          {onChooseModel !== undefined && !switched && (
            <Button size="sm" variant="ghost" onClick={onChooseModel}>
              {t("choose-another-model")}
            </Button>
          )}
        </>
      }
    >
      {t("limit-line", {
        hasDetail: detail === null ? "no" : "yes",
        message,
        detail: detail ?? "",
        reset: at !== null ? t("limit-resets-at", { time: clock(at) }) : t("limit-resets-unknown"),
      })}
    </InlineMessage>
  );
}
