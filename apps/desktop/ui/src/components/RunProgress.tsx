// What the person sees while an answer hasn't started: how long it has been, how much the
// model has reasoned (that text isn't shown), and, once nothing has arrived for a while, how
// long that has been. The stream carries nothing else during a long reply or tool call.

import { LoaderCircle } from "lucide-react";
import { useEffect, useState } from "react";
import type { RunActivity } from "../state/chat";
import { Button, ICON } from "./primitives";

/** Silence shorter than this is normal for a model that is starting up. */
export const QUIET_SECONDS = 15;
/** The screen-reader line changes this often, not every second. */
const ANNOUNCE_EVERY = 30;

/** "42 seconds", "2 min 14 s". */
export function formatWait(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return s === 1 ? "1 second" : `${s} seconds`;
  const m = Math.floor(s / 60);
  return `${m} min ${s % 60} s`;
}

/** The current time, refreshed every second while mounted. */
export function useNow(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, []);
  return now;
}

export function RunProgress({
  summarising,
  activity,
  modelName,
  onStop,
}: {
  summarising: boolean;
  activity: RunActivity | null;
  /** The name of the model being loaded, when `activity` says one is. */
  modelName?: string | undefined;
  /** Stops the answer; shown beside the time, where the person is looking while they wait. */
  onStop?: (() => void) | undefined;
}) {
  const now = useNow();
  const loading = activity?.loading != null;
  const title = summarising
    ? "Summarising earlier messages…"
    : loading
      ? `Loading ${modelName ?? activity.loading}…`
      : "Thinking…";
  if (activity === null) {
    return (
      <span className="thinking" role="status">
        {title}
      </span>
    );
  }
  const idle = now - activity.lastAt;
  const quiet = idle >= QUIET_SECONDS * 1000;
  const announced = quiet ? Math.floor(idle / 1000 / ANNOUNCE_EVERY) * ANNOUNCE_EVERY : 0;
  return (
    <span className="thinking run-progress" data-testid="run-progress" data-stage={loading ? "loading" : "waiting"}>
      <LoaderCircle {...ICON} className="dn-spin run-spinner" aria-hidden="true" />
      <span className="run-title" role="status">
        {title}
      </span>
      <span className="dn-help">{`${formatWait(now - activity.since)} so far`}</span>
      {activity.reasoning > 0 && (
        <span className="dn-help">{`Reasoned ${activity.reasoning.toLocaleString()} characters so far`}</span>
      )}
      {quiet && <span className="run-quiet">{`No response for ${formatWait(idle)}`}</span>}
      {onStop !== undefined && (
        <Button
          size="sm"
          variant="secondary"
          onClick={onStop}
          aria-label="Stop this answer"
          data-testid="run-stop"
        >
          Stop
        </Button>
      )}
      <span className="dn-visually-hidden" role="status" aria-live="polite" data-testid="run-silence">
        {announced > 0 ? `No response for ${announced} seconds` : ""}
      </span>
    </span>
  );
}
