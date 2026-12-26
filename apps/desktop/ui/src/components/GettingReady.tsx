// "Getting ready" (design: ModelTasks, #1667): a short screen at first launch, before the chat
// window, that downloads and checks the search model, so project search works as soon as the
// app is up. Shown while the model isn't there and "Skip for now" wasn't pressed; it opens the
// app by itself once the file is checked. The model is a pinned, verified download (nothing is
// used before its checksum matches).

import { useEffect, useRef, useState, type ReactNode } from "react";
import { RotateCcw } from "lucide-react";
import type { Api } from "../ipc/commands";
import { SearchModelBar, failureText, useKnowledgeStatus } from "./BetterSearch";
import { formatBytes } from "./LocalModels";
import { Button, InlineMessage } from "./primitives";

const ICON = { size: 16, strokeWidth: 1.5 } as const;

const dueStatus = (s: { setup: boolean }) => s.setup;

/** Shows `children` once the search model is there or the screen was skipped. */
export function SetupGate({ api, children }: { api: Api; children: ReactNode }) {
  // Reads again only while the screen is due: the app never polls for it once it is open.
  const { status, failed, refresh } = useKnowledgeStatus(api.knowledgeStatus, dueStatus);
  // A status that can't be read never keeps the app closed.
  if (failed || (status !== null && !status.setup)) return <>{children}</>;
  if (status === null || status.model === null) return null;
  return <GettingReady api={api} model={status.model} onChange={() => void refresh()} />;
}

function GettingReady({
  api,
  model,
  onChange,
}: {
  api: Api;
  model: NonNullable<Awaited<ReturnType<Api["knowledgeStatus"]>>["model"]>;
  onChange: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const progress = useRef<HTMLDivElement>(null);
  const [focusProgress, setFocusProgress] = useState(false);
  const start = async (fromRetry = false) => {
    setError(null);
    try {
      await api.knowledgeDownload();
    } catch (e) {
      console.error("knowledge download", e);
      setError("The download couldn't start.");
    }
    onChange();
    // Retry goes away once the download runs: focus goes to the progress, not to the page. The
    // progress isn't drawn until the status says so, so it's focused when it is there.
    if (fromRetry) setFocusProgress(true);
  };
  // Starts by itself the first time; a failed download waits for Retry.
  // (Paused: a partial file left by a quit, with nothing running; it continues.)
  const idle = model.state.state === "not_downloaded" || model.state.state === "paused";
  useEffect(() => {
    if (idle) void start();
    // Once per screen: `start` only reads `api`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const skip = async () => {
    try {
      await api.knowledgeSkipSetup();
    } catch (e) {
      console.error("knowledge skip", e);
    }
    onChange();
  };
  const reason = failureText(model) ?? error;
  useEffect(() => {
    if (focusProgress && reason === null && progress.current !== null) {
      progress.current.focus();
      setFocusProgress(false);
    }
  }, [focusProgress, reason]);
  return (
    <main className="getting-ready" data-tauri-drag-region>
      <section className="getting-ready-card" aria-labelledby="getting-ready-h" data-testid="getting-ready">
        <h1 id="getting-ready-h" className="getting-ready-title">
          Getting ready
        </h1>
        <p className="dn-help">
          Almend is getting the model that powers project search, so it works as soon as you start. About{" "}
          {formatBytes(model.size)}, once.
        </p>
        {reason === null ? (
          <div role="status" ref={progress} tabIndex={-1} className="getting-ready-progress">
            {idle ? <span className="dn-help">Starting…</span> : <SearchModelBar state={model.state} />}
          </div>
        ) : (
          <InlineMessage tone="error">{`The download stopped: ${reason}`}</InlineMessage>
        )}
        <div className="getting-ready-actions">
          {reason !== null && (
            <Button variant="primary" onClick={() => void start(true)} data-testid="getting-ready-retry">
              <RotateCcw {...ICON} aria-hidden="true" />
              Retry
            </Button>
          )}
          <Button onClick={() => void skip()} data-testid="getting-ready-skip">
            Skip for now
          </Button>
        </div>
      </section>
    </main>
  );
}
