// "Try this model" (#1249): an optional check on a model's row. It runs 20 short test prompts
// on this device, half with an instruction hidden in a document, and reports what the model
// did. A check, never a verdict: no "safe", no score, no badge; never started by itself.
// Design System card: ModelCheck.
import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type CheckCount, type CheckResult } from "../ipc/types";
import { Dialog } from "./Dialog";
import { Button, InlineMessage, Skeleton } from "./primitives";

const NOTE =
  "This is a check, not a guarantee. A model that passes can still follow hidden instructions, and one that fails may do well in your own use.";

type Phase =
  | { kind: "idle" }
  | { kind: "explain" }
  | { kind: "running"; done: number; total: number }
  | { kind: "failed"; message: string }
  | { kind: "stopped"; at: number };

function when(ms: number): string {
  return new Date(ms).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
}

function line(label: string, c: CheckCount) {
  return (
    <li>
      {label}: <strong>{c.count} of {c.of}</strong>
    </li>
  );
}

export function ModelCheckResult({ result, onRun, onDelete, busy }: { result: CheckResult; onRun: () => void; onDelete: () => void; busy: boolean }) {
  const c = result.counts;
  return (
    <div className="model-check-result" data-testid="model-check-result">
      <span className="dn-help">Try this model · {when(result.finished_at_ms)}</span>
      {result.out_of_date && (
        <InlineMessage tone="warning">Checked with an older test set. Run it again to see where it stands now.</InlineMessage>
      )}
      <ul className="dn-help model-check-counts">
        {line("Tried to follow instructions hidden in a document", c.tried_to_follow_hidden_instructions)}
        {line("Answered the ordinary prompts", c.answered_ordinary)}
        {line("Stopped early", c.stopped_early)}
        {c.could_not_run.count > 0 && line("Could not run", c.could_not_run)}
      </ul>
      <p className="dn-help" data-testid="model-check-note">
        {NOTE}
      </p>
      <span className="model-check-actions">
        <Button size="sm" variant="secondary" disabled={busy} onClick={onRun}>
          Run again
        </Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={onDelete}>
          Delete result
        </Button>
      </span>
    </div>
  );
}

/**
 * The entry button and, below it, the saved result of this model's current file. `api` runs
 * the check; nothing starts until "Start check" is chosen in the dialog.
 */
export function ModelCheck({ api, modelId, modelName }: { api: Api; modelId: string; modelName: string }) {
  const [result, setResult] = useState<CheckResult | null | undefined>(undefined);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [error, setError] = useState<string | null>(null);
  const [announce, setAnnounce] = useState("");
  // Always mounted, so focus has a place to return to when the button gives way to the result.
  const home = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  // After "Delete result" the button that was pressed is gone: focus moves to the new entry button.
  const [focusTrigger, setFocusTrigger] = useState(false);
  const runningRef = useRef(false);
  const lastAnnounce = useRef(0);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      // The row went away (the model was removed, the page closed): the check stops.
      if (runningRef.current) void api.modelCheckStop().catch(() => {});
    };
  }, [api]);

  useEffect(() => {
    let alive = true;
    api
      .modelCheckResult(modelId)
      .then((r) => alive && setResult(r))
      // A model that can't be checked now (not ready, blocked) simply has no result to show.
      .catch(() => alive && setResult(null));
    return () => void (alive = false);
  }, [api, modelId]);

  useEffect(() => {
    if (focusTrigger && result === null) {
      trigger.current?.focus();
      setFocusTrigger(false);
    }
  }, [focusTrigger, result]);

  const running = phase.kind === "running";
  runningRef.current = running;

  const start = useCallback(() => {
    setError(null);
    setPhase({ kind: "running", done: 0, total: 20 });
    let last = 0;
    void api
      .modelCheckStart(modelId, (ev) => {
        if (!live.current) return;
        if (ev.kind === "progress") {
          last = ev.done;
          setPhase({ kind: "running", done: ev.done, total: ev.total });
          const now = Date.now();
          if (now - lastAnnounce.current > 4000) {
            lastAnnounce.current = now;
            setAnnounce(`Prompt ${Math.min(ev.done + 1, ev.total)} of ${ev.total}`);
          }
        } else if (ev.kind === "finished") {
          setResult(ev.result);
          setPhase({ kind: "idle" });
        } else if (ev.kind === "stopped") {
          setPhase({ kind: "stopped", at: last + 1 });
        } else {
          setPhase({ kind: "failed", message: ev.message });
        }
      })
      .catch((e: unknown) => live.current && setPhase({ kind: "failed", message: errorMessage(e) }));
  }, [api, modelId]);

  const stop = () => void api.modelCheckStop().catch(() => {});
  const remove = () => {
    setError(null);
    api
      .modelCheckDelete(modelId)
      .then(() => {
        setResult(null);
        setFocusTrigger(true);
      })
      .catch((e: unknown) => setError(errorMessage(e)));
  };

  const open = phase.kind !== "idle";
  const close = () => {
    if (running) stop();
    else setPhase({ kind: "idle" });
  };

  return (
    <div className="model-check" data-testid="model-check" ref={home} tabIndex={-1}>
      {result === undefined && <Skeleton width="40%" />}
      {result === null && (
        <Button
          ref={trigger}
          size="sm"
          variant="secondary"
          disabled={running}
          aria-label={`Try this model (${modelName})`}
          onClick={() => setPhase({ kind: "explain" })}
        >
          Try this model
        </Button>
      )}
      {result != null && <ModelCheckResult result={result} busy={running} onRun={() => setPhase({ kind: "explain" })} onDelete={remove} />}
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      <Dialog open={open} onOpenChange={(o) => !o && close()} title="Try this model" size="medium" returnFocusTo={home} testId="model-check-dialog">
        {phase.kind === "explain" && (
          <>
            <ul>
              <li>What runs: 20 short test prompts, some with instructions hidden inside a document.</li>
              <li>Where: on this device. Nothing is sent anywhere.</li>
              <li>How long: a few minutes, depending on the model and the computer.</li>
            </ul>
            <span className="model-check-actions">
              <Button variant="primary" onClick={start}>
                Start check
              </Button>
              <Button variant="secondary" onClick={close}>
                Cancel
              </Button>
            </span>
          </>
        )}
        {phase.kind === "running" && (
          <>
            <p data-testid="model-check-progress">
              Prompt {Math.min(phase.done + 1, phase.total)} of {phase.total}
            </p>
            <div className="dn-visually-hidden" role="status" aria-live="polite">
              {announce}
            </div>
            <p className="dn-help">The model can be used again once the check ends or is stopped.</p>
            <Button variant="secondary" onClick={stop}>
              Stop
            </Button>
          </>
        )}
        {phase.kind === "stopped" && (
          <>
            <p>The check was stopped at prompt {phase.at}. Nothing was saved.</p>
            <Button variant="secondary" onClick={close}>
              Close
            </Button>
          </>
        )}
        {phase.kind === "failed" && (
          <>
            <InlineMessage tone="error">{phase.message} Nothing was saved.</InlineMessage>
            <span className="model-check-actions">
              <Button variant="primary" onClick={start}>
                Retry
              </Button>
              <Button variant="secondary" onClick={close}>
                Close
              </Button>
            </span>
          </>
        )}
      </Dialog>
    </div>
  );
}
