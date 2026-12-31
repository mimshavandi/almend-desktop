// Stop everything (#1252; design StopEverything): one control that ends
// every answer and background job and pauses the jobs. The toolbar button shows only while
// something runs; the Mac menu item and Ctrl+Shift+. reach the same `stop`.
//
// Idle → Running (button) → Stopping ("Stopping…", disabled) → Done (status toast with
// "Resume jobs") or Partly failed (warning toast naming what didn't stop).

import * as RTooltip from "@radix-ui/react-tooltip";
import { CircleStop } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type MutableRefObject } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type StopRunning, type StopSummary } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { Button, ICON } from "./primitives";
import { useToast, type ToastSpec } from "./toast";

export const NOTHING_RUNNING: StopRunning = { answers: 0, jobs: 0, model_calls: 0 };

const answers = (n: number, t: T) => t("stop-count-answers", { count: n, shown: t.num(n, { group: true }) });
const requests = (n: number, t: T) => t("stop-count-requests", { count: n, shown: t.num(n, { group: true }) });

/** "1 answer and 2 background jobs": the parts that are not zero, as a list. */
function runningText(r: StopRunning, t: T): string {
  const parts = [
    r.answers > 0 ? answers(r.answers, t) : "",
    r.jobs > 0 ? t("stop-count-jobs", { count: r.jobs, shown: t.num(r.jobs, { group: true }) }) : "",
    r.model_calls > 0 ? requests(r.model_calls, t) : "",
  ].filter((p) => p !== "");
  return t.list(parts);
}

/** The button's tooltip: what it would stop. */
export function stopsText(r: StopRunning, t: T): string {
  return t("stop-tooltip", { what: runningText(r, t) });
}

/** What to tell the person once it is over. `resume` gets what Stop everything itself paused. */
export function summaryToast(s: StopSummary, resume: (here: boolean, node: boolean) => void, t: T): ToastSpec {
  if (s.idle) return { tone: "info", title: t("stop-nothing") };
  const stopped = [
    s.answers > 0 ? answers(s.answers, t) : "",
    s.job_stopped ? t("stop-one-job") : "",
    s.model_calls > 0 ? requests(s.model_calls, t) : "",
  ].filter((p) => p !== "");
  // Jobs the person had paused already are not "paused" by this: it says so and leaves them.
  const paused = !s.jobs_paused ? "" : s.jobs_were_paused ? "already" : "paused";
  const list = stopped.length > 1 ? "-list" : "";
  const kind = stopped.length === 0 ? paused : paused === "" ? "stopped" : `stopped-${paused}${list}`;
  const done = kind === "" ? "" : t("stop-done", { kind, stopped: t.list(stopped) });
  const problems: string[] = [];
  if (s.answers_left > 0) problems.push(t("stop-left-answers", { count: s.answers_left, shown: t.num(s.answers_left, { group: true }) }));
  if (s.job_left) problems.push(t("stop-left-job"));
  if (!s.jobs_paused) {
    const reason = (s.jobs_error ?? "").trim();
    problems.push(t("stop-not-paused", { hasReason: reason === "" ? "no" : "yes", reason }));
  }
  if (s.node.state === "no_answer") problems.push(t("stop-node-silent"));
  const nodePaused = s.node.state === "paused" && s.node.resumable;
  // Resume jobs undoes only what this paused, never a pause the person set.
  const here = s.jobs_paused && !s.jobs_were_paused;
  return {
    tone: problems.length === 0 ? "success" : "warning",
    title: [done, ...problems].filter((p) => p !== "").join(" "),
    duration: 10_000,
    ...(here || nodePaused ? { action: { label: t("stop-resume"), onAction: () => resume(here, nodePaused) } } : {}),
  };
}

/** Two requests this close together are one press. */
const SAME_PRESS_MS = 500;

/**
 * What runs now (polled while the window is open, and again whenever `refreshOn` changes),
 * and `stop`, which the button, the Mac menu and the keyboard all use. `busy` is set while it
 * runs, for the rest of the page to know (the per-answer announcement waits).
 */
export function useStopEverything(api: Api, refreshOn: unknown, busy: MutableRefObject<boolean>) {
  const t = useT("common");
  const toast = useToast();
  const [running, setRunning] = useState<StopRunning>(NOTHING_RUNNING);
  const [stopping, setStopping] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const r = await api.stopEverythingRunning();
      setRunning((old) =>
        old.answers === r.answers && old.jobs === r.jobs && old.model_calls === r.model_calls ? old : r,
      );
    } catch {
      // A missed look: the next one tries again, and the Mac menu item works without it.
    }
  }, [api]);

  useEffect(() => {
    void refresh();
    const id = window.setInterval(() => void refresh(), 1500);
    return () => window.clearInterval(id);
  }, [refresh, refreshOn]);

  const resume = useCallback(
    async (here: boolean, nodeToo: boolean) => {
      try {
        if (here) await api.addonsSetPaused(false);
        if (nodeToo) await api.nodeAddonsSetPaused(false);
        toast({ tone: "info", title: t("stop-resumed") });
      } catch (e) {
        toast({ tone: "error", title: t("stop-resume-failed", { reason: errorMessage(e) }) });
      }
    },
    [api, t, toast],
  );

  // On a Mac the menu item and the key can both report one press of ⇧⌘.: the second, within
  // a moment of the first, is the same press.
  const lastAt = useRef(0);
  const stop = useCallback(async () => {
    const now = Date.now();
    if (busy.current || now - lastAt.current < SAME_PRESS_MS) return;
    lastAt.current = now;
    busy.current = true;
    setStopping(true);
    try {
      const s = await api.stopEverything();
      toast(summaryToast(s, (here, nodeToo) => void resume(here, nodeToo), t));
    } catch (e) {
      toast({ tone: "error", title: t("stop-failed", { reason: errorMessage(e) }) });
    } finally {
      busy.current = false;
      setStopping(false);
      void refresh();
    }
  }, [api, refresh, resume, t, toast]);

  return { running, stopping, stop };
}

/** The toolbar button: shown only while something runs. */
export function StopEverythingButton({
  running,
  stopping,
  onStop,
  shortcut,
}: {
  running: StopRunning;
  stopping: boolean;
  onStop: () => void;
  shortcut: string;
}) {
  const t = useT("common");
  const none = running.answers + running.jobs + running.model_calls === 0;
  // While it stops, the counts drop to nothing: the button stays until it is over.
  if (none && !stopping) return null;
  return (
    <RTooltip.Root>
      <RTooltip.Trigger asChild>
        <Button
          size="sm"
          className="stop-everything dn-btn-stop"
          icon={<CircleStop {...ICON} aria-hidden="true" />}
          disabled={stopping}
          aria-keyshortcuts={shortcut}
          aria-label={stopping ? t("stop-stopping") : t("stop-everything")}
          onClick={onStop}
          data-testid="stop-everything"
        >
          <span className="stop-everything-label">{stopping ? t("stop-stopping") : t("stop-everything")}</span>
        </Button>
      </RTooltip.Trigger>
      <RTooltip.Portal>
        <RTooltip.Content className="dn-tooltip" sideOffset={6}>
          {stopping ? t("stop-stopping") : stopsText(running, t)}
          <kbd>{shortcut}</kbd>
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
}
