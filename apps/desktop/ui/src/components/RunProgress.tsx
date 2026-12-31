// What the person sees while an answer hasn't started: how long it has been, how much the
// model has reasoned (that text isn't shown), and, once nothing has arrived for a while, how
// long that has been. Once the answer has started, the same is said by StreamNote below.

import { LoaderCircle } from "lucide-react";
import { useEffect, useState } from "react";
import { useT, type T } from "../messages/useT";
import type { RunActivity } from "../state/chat";
import { ICON } from "./primitives";
import { toolDoing } from "./ToolCards";

/** Silence shorter than this is normal for a model that is starting up. */
export const QUIET_SECONDS = 15;
/** Once an answer has started, this much silence is said out loud (#1541). */
export const MID_QUIET_SECONDS = 3;
/** The screen-reader line changes this often, not every second. */
const ANNOUNCE_EVERY = 30;

/** "42 seconds", "2 min 14 s". */
export function formatWait(ms: number, t: T): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return t("wait-seconds", { count: s, shown: t.num(s) });
  const m = Math.floor(s / 60);
  return t("wait-minutes", { min: t.num(m), sec: t.num(s % 60) });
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
}: {
  summarising: boolean;
  activity: RunActivity | null;
  /** The name of the model being loaded, when `activity` says one is. */
  modelName?: string | undefined;
}) {
  const t = useT("chat");
  const now = useNow();
  const loadingId = activity?.loading ?? null;
  const loading = loadingId !== null;
  const title = summarising
    ? t("run-summarising")
    : loadingId !== null
      ? t("run-loading", { model: modelName ?? loadingId })
      : t("run-thinking");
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
      <span className="dn-help">{t("run-so-far", { wait: formatWait(now - activity.since, t) })}</span>
      {activity.reasoning > 0 && (
        <span className="dn-help">
          {t("run-reasoned", { count: activity.reasoning, shown: t.num(activity.reasoning, { group: true }) })}
        </span>
      )}
      {quiet && <span className="run-quiet">{t("run-quiet", { wait: formatWait(idle, t) })}</span>}
      <span className="dn-visually-hidden" role="status" aria-live="polite" data-testid="run-silence">
        {announced > 0 ? t("run-silence", { count: announced, shown: t.num(announced) }) : ""}
      </span>
    </span>
  );
}

/** "4.2 KB" for the size of a tool call the model is writing. */
export function formatSize(bytes: number, t: T): string {
  return bytes < 1024
    ? t("size-bytes", { count: bytes, shown: t.num(bytes) })
    : t("size-kb", { kb: t.num(bytes / 1024, { decimals: 1 }) });
}

/**
 * Under an answer that has started and is still being written (#1541): which of the two things
 * is true. The model is writing a tool call the stream doesn't show (its name and size so far),
 * or nothing has arrived for a few seconds. Both come from real events and clocks; nothing
 * shows while words are arriving. Stopping is the message box's button, not one in this line.
 */
export function StreamNote({
  activity,
  summarising = false,
  approval = false,
}: {
  activity: RunActivity | null;
  /** The earlier messages are being summarised (between steps of this answer). */
  summarising?: boolean;
  /** A call of this answer waits for the person to allow or deny it. */
  approval?: boolean;
}) {
  const t = useT("chat");
  const tc = useT("tools");
  const now = useNow();
  if (activity === null) return null;
  const idle = now - activity.lastAt;
  const wait = formatWait(idle, t);
  const writing = activity.writing;
  const thinking = activity.thinking;
  const quiet = idle >= MID_QUIET_SECONDS * 1000;
  const due = summarising || approval || writing !== null || thinking || quiet;
  const title = summarising
    ? t("run-summarising")
    : approval
      ? t("run-approval")
      : writing !== null
        ? t("stream-tool", { doing: toolDoing(writing.name, tc) })
        : thinking
          ? t("run-thinking")
          : t("run-waiting-model");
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
                ? t("run-approval-help")
                : writing !== null
                  ? t(quiet ? "stream-writing-quiet" : "stream-writing", { size: formatSize(writing.bytes, t), wait })
                  : thinking
                    ? t(quiet ? "stream-thinking-quiet" : "stream-thinking", {
                        count: activity.reasoning,
                        shown: t.num(activity.reasoning, { group: true }),
                        wait,
                      })
                    : t("stream-quiet", { wait })}
            </span>
          )}
        </span>
      )}
    </span>
  );
}
