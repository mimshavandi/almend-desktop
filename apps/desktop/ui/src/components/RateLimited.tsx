// The answer stopped because the provider is limiting requests (HTTP 429, #854). Nothing
// retries on its own and nothing switches model: the person waits, or chooses another
// model. Every value comes from closed fields the app parsed; no provider text is shown.

import { RotateCcw } from "lucide-react";
import { useEffect, useState } from "react";
import type { RecoveryAction } from "../ipc/types";
import { Button, ICON, InlineMessage } from "./primitives";

export type RateLimit = Extract<RecoveryAction, { action: "rate_limited" }>;

/** When the limit resets, as a time on the clock; null when the provider didn't say. */
export function resetAt(limit: RateLimit, receivedAt: number): number | null {
  return limit.resets_in_seconds === null ? null : receivedAt + limit.resets_in_seconds * 1000;
}

export function limitDetail(limit: RateLimit): string | null {
  const unit = limit.kind === "requests" ? "requests" : limit.kind === "tokens" ? "tokens" : null;
  if (limit.used !== null && limit.of !== null && unit !== null) {
    return `Used ${limit.used.toLocaleString()} of ${limit.of.toLocaleString()} ${unit}.`;
  }
  if (unit === "requests") return "The request limit is reached.";
  if (unit === "tokens") return "The token limit is reached.";
  return null;
}

function clock(t: number): string {
  return new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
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
  const at = resetAt(limit, receivedAt);
  const [now, setNow] = useState(() => Date.now());
  const waiting = !switched && at !== null && now < at;
  useEffect(() => {
    if (at === null || Date.now() >= at) return;
    const t = window.setTimeout(() => setNow(Date.now()), at - Date.now());
    return () => window.clearTimeout(t);
  }, [at]);
  const detail = limitDetail(limit);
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
              {switched ? "Send again" : waiting ? `Try again at ${clock(at)}` : "Try again"}
            </Button>
          )}
          {onChooseModel !== undefined && !switched && (
            <Button size="sm" variant="ghost" onClick={onChooseModel}>
              Choose another model
            </Button>
          )}
        </>
      }
    >
      {message}
      {detail !== null && ` ${detail}`}
      {at !== null ? ` It resets at ${clock(at)}.` : " It doesn't say when it resets."}
    </InlineMessage>
  );
}
