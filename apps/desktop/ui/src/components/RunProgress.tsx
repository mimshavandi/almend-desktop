// What the person sees while an answer hasn't started: how long it has been, how much the
// model has reasoned (that text isn't shown), and, once nothing has arrived for a while, how
// long that has been. Once the answer has started, the same is said by StreamNote below.

import { LoaderCircle } from "lucide-react";
import { useEffect, useState } from "react";
import type { RunActivity } from "../state/chat";
import { Button, ICON } from "./primitives";
import { toolDoing } from "./ToolCards";

/** Silence shorter than this is normal for a model that is starting up. */
export const QUIET_SECONDS = 15;
/** Once an answer has started, this much silence is said out loud (#1541). */
export const MID_QUIET_SECONDS = 3;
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

/** "4.2 KB" for the size of a tool call the model is writing. */
export function formatSize(bytes: number): string {
  return bytes < 1024 ? `${bytes} bytes` : `${(bytes / 1024).toFixed(1)} KB`;
}

/**
 * Under an answer that has started and is still being written (#1541): which of the two things
 * is true. The model is writing a tool call the stream doesn't show (its name and size so far),
 * or nothing has arrived for a few seconds. Both come from real events and clocks; nothing
 * shows while words are arriving. Stop is offered because a long wait is the time a person wants it.
 */
export function StreamNote({
  activity,
  summarising = false,
  approval = false,
  onStop,
}: {
  activity: RunActivity | null;
  /** The earlier messages are being summarised (between steps of this answer). */
  summarising?: boolean;
  /** A call of this answer waits for the person to allow or deny it. */
  approval?: boolean;
  onStop?: (() => void) | undefined;
}) {
  const now = useNow();
  const [stopping, setStopping] = useState(false);
  if (activity === null) return null;
  const idle = now - activity.lastAt;
  const writing = activity.writing;
  const thinking = activity.thinking;
  const quiet = idle >= MID_QUIET_SECONDS * 1000;
  const due = summarising || approval || writing !== null || thinking || quiet;
  const title = summarising
    ? "Summarising earlier messages…"
    : approval
      ? "Waiting for your approval…"
      : writing !== null
        ? `${toolDoing(writing.name)}…`
        : thinking
          ? "Thinking…"
          : "Waiting for the model…";
  // The slot and its live region stay while the answer streams, so the line coming and going
  // moves nothing and a screen reader hears the text change in a region that was already there.
  return (
    <span className="run-note">
      <span className="dn-visually-hidden" role="status">
        {due ? title : ""}
      </span>
      {due && (
        <span className="thinking run-progress" data-testid="stream-note" data-stage={summarising ? "summarising" : approval ? "approval" : writing !== null ? "writing" : thinking ? "thinking" : "quiet"}>
          <LoaderCircle {...ICON} className="dn-spin run-spinner" aria-hidden="true" />
          <span className="run-title" aria-hidden="true">
            {title}
          </span>
          {!summarising && (
            <span className="dn-help">
              {approval
                ? "Allow or deny it below."
                : writing !== null
                ? `${formatSize(writing.bytes)} so far${quiet ? ` · nothing new for ${formatWait(idle)}` : ""}`
                : thinking
                  ? `${activity.reasoning.toLocaleString()} characters so far${quiet ? ` · nothing new for ${formatWait(idle)}` : ""}`
                  : `Nothing new for ${formatWait(idle)}`}
            </span>
          )}
          {onStop !== undefined && (
            <Button
              size="sm"
              variant="secondary"
              disabled={stopping}
              onClick={() => {
                setStopping(true);
                onStop();
              }}
              aria-label={stopping ? "Stopping this answer" : "Stop this answer"}
              data-testid="run-stop"
            >
              {stopping ? "Stopping…" : "Stop"}
            </Button>
          )}
        </span>
      )}
    </span>
  );
}
