// The search model (#171, #1667). Project search has one built-in model, nomic-embed-text v2 MoE.
// It isn't bundled: the Getting ready screen downloads it at first launch (GettingReady.tsx),
// and a project's Files card offers it when that was skipped. There is no keyword search in
// its place: until the model is there, a project's files aren't searched, and the sources
// under an answer say so. After the download, the project's existing passages are embedded in
// the background, from the stored chunks (no file is read again).

import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import type { DownloadState, KnowledgeStatus, SearchModel } from "../ipc/types";
import { formatBytes, formatEta } from "./LocalModels";
import { Button, InlineMessage } from "./primitives";

/** How often the status is read again while something is in progress. */
const POLL_MS = 1500;

/** The line under a bar, and the bar's accessible value, for a download in progress; null otherwise. */
export function downloadText(st: DownloadState): string | null {
  switch (st.state) {
    case "queued":
      return "Starting…";
    case "downloading": {
      const eta = formatEta(st.total - st.done, st.bytes_per_sec);
      return `Downloading ${formatBytes(st.done)} of ${formatBytes(st.total)}${eta === null ? "" : ` · ${eta}`}`;
    }
    case "paused":
      return `Paused at ${formatBytes(st.done)} of ${formatBytes(st.total)}`;
    case "verifying":
      return "Checking the file…";
    default:
      return null;
  }
}

/** What is going on, for a progress line: downloading, improving search, or nothing. */
export function progressText(s: KnowledgeStatus | null): string | null {
  const st = s?.model?.state;
  if (st?.state === "downloading" || st?.state === "paused") {
    return `Downloading the search model: ${formatBytes(st.done)} of ${formatBytes(st.total)}.`;
  }
  if (st?.state === "queued" || st?.state === "verifying") return "Downloading the search model…";
  if (s?.embedding) return `Improving search: ${s.embedding.done} of ${s.embedding.total} passages.`;
  return null;
}

const busy = (s: KnowledgeStatus | null) => progressText(s) !== null;

/** Reads the status, and again every POLL_MS while a download or embedding is running. */
export function useKnowledgeStatus(
  load: () => Promise<KnowledgeStatus>,
  /** Whether to read again after this status; by default while a download or embedding runs. */
  again: (s: KnowledgeStatus) => boolean = busy,
) {
  const [status, setStatus] = useState<KnowledgeStatus | null>(null);
  const [failed, setFailed] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const alive = useRef(true);
  const refresh = useCallback(async () => {
    window.clearTimeout(timer.current);
    try {
      const s = await load();
      if (!alive.current) return;
      setStatus(s);
      setFailed(false);
      // A read that was running while another started (a poll and a click) leaves one timer, not two.
      window.clearTimeout(timer.current);
      if (again(s)) timer.current = window.setTimeout(() => void refresh(), POLL_MS);
    } catch (e) {
      console.error("knowledge status", e);
      setFailed(true);
    }
    // `again` is a fixed function of the caller.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [load]);
  useEffect(() => {
    alive.current = true;
    void refresh();
    return () => {
      alive.current = false;
      window.clearTimeout(timer.current);
    };
  }, [refresh]);
  return { status, failed, refresh };
}

/** The bar and its line for a download in progress (the same bar as a model's row). */
export function SearchModelBar({ state, label }: { state: DownloadState; label?: string }) {
  const text = downloadText(state);
  if (text === null) return null;
  const done = state.state === "downloading" || state.state === "paused" ? state.done : 0;
  const total = state.state === "downloading" || state.state === "paused" || state.state === "verifying" ? state.total : 0;
  return (
    <div className="dl-progress">
      <div
        className="dl-bar"
        role="progressbar"
        aria-label={label ?? "Search model"}
        aria-valuemin={0}
        aria-valuemax={total}
        aria-valuenow={state.state === "verifying" ? total : done}
        aria-valuetext={text}
      >
        <span
          style={{ width: `${total > 0 ? Math.min(100, ((state.state === "verifying" ? total : done) / total) * 100) : 0}%` }}
        />
      </div>
      <span className="dn-help">{text}</span>
    </div>
  );
}

/** Why the model isn't there, in words, for a download that failed. */
export function failureText(m: SearchModel): string | null {
  return m.state.state === "failed" ? m.state.message : null;
}

/**
 * The line in a project's Files card while the search model isn't there (only while the project
 * has files): what search needs, with Download; then the bar, then "Improving search".
 */
export function SearchModelNeeded({ api, hasFiles }: { api: Api; hasFiles: boolean }) {
  const { status, refresh } = useKnowledgeStatus(api.knowledgeStatus);
  const [error, setError] = useState<string | null>(null);
  const download = async () => {
    setError(null);
    try {
      await api.knowledgeDownload();
      await refresh();
    } catch (e) {
      setError("The search model couldn't be downloaded. Try again.");
      console.error("knowledge download", e);
    }
  };
  if (!hasFiles || status?.model == null) return null;
  const m = status.model;
  const st = m.state.state;
  const paused = m.state.state === "paused" ? m.state : null;
  if (st === "queued" || st === "downloading" || st === "verifying") {
    return (
      <div role="status" data-testid="better-search-progress">
        <SearchModelBar state={m.state} />
      </div>
    );
  }
  if (st === "ready") {
    return status.embedding === null ? null : (
      <p className="dn-help" role="status" data-testid="better-search-progress">
        {progressText(status)}
      </p>
    );
  }
  const reason = failureText(m);
  return (
    <div data-testid="better-search-offer">
      <InlineMessage
        tone={reason === null ? "info" : "error"}
        action={
          <Button size="sm" onClick={() => void download()} data-testid="better-search-download">
            {reason === null ? "Download" : "Retry"}
          </Button>
        }
      >
        {reason === null
          ? paused !== null
            ? `The search model's download stopped at ${formatBytes(paused.done)} of ${formatBytes(m.size)}.`
            : `Project search needs its search model (${formatBytes(m.size)}).`
          : `The download stopped: ${reason}`}
      </InlineMessage>
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
    </div>
  );
}
