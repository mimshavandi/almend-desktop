// "Getting ready" (design: ModelTasks, #1667): a short screen at first launch, before the chat
// window, that downloads and checks the search model, so project search works as soon as the
// app is up. Shown while the model isn't there and "Skip for now" wasn't pressed; it opens the
// app by itself once the file is checked. The model is a pinned, verified download (nothing is
// used before its checksum matches).

import { useEffect, useState, type ReactNode } from "react";
import { RotateCcw } from "lucide-react";
import type { Api } from "../ipc/commands";
import { SearchModelBar, failureText, useKnowledgeStatus } from "./BetterSearch";
import { formatBytes } from "./LocalModels";
import { Button, InlineMessage } from "./primitives";

const ICON = { size: 16, strokeWidth: 1.5 } as const;

/** Shows `children` once the search model is there or the screen was skipped. */
export function SetupGate({ api, children }: { api: Api; children: ReactNode }) {
  const { status, failed, refresh } = useKnowledgeStatus(api.knowledgeStatus);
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
  const start = async () => {
    setError(null);
    try {
      await api.knowledgeDownload();
    } catch (e) {
      console.error("knowledge download", e);
      setError("The download couldn't start.");
    }
    onChange();
  };
  // Starts by itself the first time; a failed download waits for Retry.
  const idle = model.state.state === "not_downloaded";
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
          idle ? (
            <span className="dn-help" role="status">
              Starting…
            </span>
          ) : (
            <div role="status">
              <SearchModelBar state={model.state} />
            </div>
          )
        ) : (
          <InlineMessage tone="error">{`The download stopped: ${reason}`}</InlineMessage>
        )}
        <div className="getting-ready-actions">
          {reason !== null && (
            <Button variant="primary" onClick={() => void start()} data-testid="getting-ready-retry">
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
