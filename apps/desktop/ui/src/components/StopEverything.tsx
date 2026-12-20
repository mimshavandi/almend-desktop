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
import { Button, ICON } from "./primitives";
import { useToast, type ToastSpec } from "./toast";

export const NOTHING_RUNNING: StopRunning = { answers: 0, jobs: 0, model_calls: 0 };

const many = (n: number, one: string, more: string) => `${n} ${n === 1 ? one : more}`;

/** "1 answer and 2 background jobs": the parts that are not zero, joined as a sentence. */
function join(parts: string[]): string {
  if (parts.length <= 1) return parts.join("");
  return `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
}

/** The button's tooltip: what it would stop. */
export function stopsText(r: StopRunning): string {
  const parts = [
    r.answers > 0 ? many(r.answers, "answer", "answers") : "",
    r.jobs > 0 ? many(r.jobs, "background job", "background jobs") : "",
    r.model_calls > 0 ? many(r.model_calls, "model request", "model requests") : "",
  ].filter((p) => p !== "");
  return `Stops ${join(parts)}`;
}

/** What to tell the person once it is over. `resume` gets what Stop everything itself paused. */
export function summaryToast(s: StopSummary, resume: (here: boolean, node: boolean) => void): ToastSpec {
  if (s.idle) return { tone: "info", title: "Nothing was running." };
  const stopped = [
    s.answers > 0 ? many(s.answers, "answer", "answers") : "",
    s.job_stopped ? "a background job" : "",
    s.model_calls > 0 ? many(s.model_calls, "model request", "model requests") : "",
  ].filter((p) => p !== "");
  const stoppedText = stopped.length > 0 ? `Stopped ${join(stopped)}` : "";
  // Jobs the person had paused already are not "paused" by this: it says so and leaves them.
  const pausedText = !s.jobs_paused ? "" : s.jobs_were_paused ? "background jobs were already paused" : "paused background jobs";
  const done =
    stoppedText === "" && pausedText === ""
      ? ""
      : pausedText === ""
        ? `${stoppedText}.`
        : stoppedText === ""
          ? `${pausedText[0]?.toUpperCase()}${pausedText.slice(1)}.`
          : `${stoppedText}${stopped.length > 1 ? "," : ""} and ${pausedText}.`;
  const problems: string[] = [];
  if (s.answers_left > 0)
    problems.push(
      s.answers_left === 1
        ? "One answer didn't stop in time and may still be saved."
        : `${s.answers_left} answers didn't stop in time and may still be saved.`,
    );
  if (s.job_left) problems.push("A background job didn't end in time and may still finish.");
  if (!s.jobs_paused) problems.push(`Background jobs weren't paused. ${s.jobs_error ?? ""}`.trim());
  if (s.node.state === "no_answer") problems.push("Your Node didn't answer, so its jobs are still running.");
  const nodePaused = s.node.state === "paused" && s.node.resumable;
  // Resume jobs undoes only what this paused, never a pause the person set.
  const here = s.jobs_paused && !s.jobs_were_paused;
  return {
    tone: problems.length === 0 ? "success" : "warning",
    title: [done, ...problems].filter((t) => t !== "").join(" "),
    duration: 10_000,
    ...(here || nodePaused ? { action: { label: "Resume jobs", onAction: () => resume(here, nodePaused) } } : {}),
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
        toast({ tone: "info", title: "Background jobs resumed." });
      } catch (e) {
        toast({ tone: "error", title: `Couldn't resume background jobs. ${errorMessage(e)}` });
      }
    },
    [api, toast],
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
      toast(summaryToast(s, (here, nodeToo) => void resume(here, nodeToo)));
    } catch (e) {
      toast({ tone: "error", title: `Couldn't stop everything. ${errorMessage(e)}` });
    } finally {
      busy.current = false;
      setStopping(false);
      void refresh();
    }
  }, [api, refresh, resume, toast]);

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
          aria-label={stopping ? "Stopping…" : "Stop everything"}
          onClick={onStop}
          data-testid="stop-everything"
        >
          <span className="stop-everything-label">{stopping ? "Stopping…" : "Stop everything"}</span>
        </Button>
      </RTooltip.Trigger>
      <RTooltip.Portal>
        <RTooltip.Content className="dn-tooltip" sideOffset={6}>
          {stopping ? "Stopping…" : stopsText(running)}
          <kbd>{shortcut}</kbd>
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
}
