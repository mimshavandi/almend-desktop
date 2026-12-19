// What the person sees while an answer hasn't started: how long it has been, how much the
// model has reasoned (that text isn't shown), the tool call it is writing (its name and how
// many bytes so far, never the arguments), and, once nothing has arrived for a while, how long
// that has been. The stream carries nothing else during a long reply or tool call.

import { useEffect, useState } from "react";
import type { RunActivity } from "../state/chat";
import { formatBytes } from "./ArtifactPermissions";
import { showName, toolLabel } from "./ToolCards";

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

/** "Writing create_artifact: 34 KB so far": the tool call the model is writing, as the tool cards name it. */
export function writingLine({ name, bytes }: { name: string; bytes: number }): string {
  const { server, tool } = toolLabel(name);
  const where = server !== null ? ` (${showName(server)} server)` : "";
  return `Writing ${showName(tool)}${where}: ${formatBytes(bytes)} so far`;
}

export function RunProgress({ summarising, activity }: { summarising: boolean; activity: RunActivity | null }) {
  const now = useNow();
  const title = summarising ? "Summarising earlier messages…" : "Thinking…";
  if (activity === null) return <span className="thinking">{title}</span>;
  const idle = now - activity.lastAt;
  const quiet = idle >= QUIET_SECONDS * 1000;
  const announced = quiet ? Math.floor(idle / 1000 / ANNOUNCE_EVERY) * ANNOUNCE_EVERY : 0;
  return (
    <span className="thinking run-progress" data-testid="run-progress">
      <span>{title}</span>
      <span className="dn-help">{`${formatWait(now - activity.since)} so far`}</span>
      {activity.reasoning > 0 && (
        <span className="dn-help">{`Reasoned ${activity.reasoning.toLocaleString()} characters so far`}</span>
      )}
      {activity.tool !== null && <span className="dn-help">{writingLine(activity.tool)}</span>}
      {quiet && <span className="run-quiet">{`No response for ${formatWait(idle)}`}</span>}
      <span className="dn-visually-hidden" role="status" aria-live="polite">
        {announced > 0 ? `No response for ${announced} seconds` : ""}
      </span>
    </span>
  );
}
