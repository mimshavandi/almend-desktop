// What an answer was given from the project's files and the chat's attached documents (#116,
// knowledge.rs).
// The sources come from the retrieval itself, recorded when the turn started, not from what
// the model wrote, so a citation can't be invented. Shown under the answer: the file and line
// range of each excerpt, and, when the search model isn't downloaded, that the project's files
// weren't searched and where to get it (no keyword stand-in, #1667).

import { useCallback, useEffect, useState } from "react";
import type { Id, KnowledgeStatus, MessageSources } from "../ipc/types";
import { useT } from "../messages/useT";
import { progressText } from "./BetterSearch";
import { Button, InlineMessage } from "./primitives";

type Loader = (messageId: Id) => Promise<MessageSources | null>;
type StatusLoader = () => Promise<KnowledgeStatus>;

let loader: Loader | null = null;
let statusLoader: StatusLoader | null = null;

/** Set once by the app with its IPC (the real one, or the browser mock). */
export function configureSources(load: Loader, status?: StatusLoader): void {
  loader = load;
  statusLoader = status ?? null;
}

type State =
  | { kind: "loading" }
  | { kind: "none" }
  | { kind: "ready"; sources: MessageSources }
  | { kind: "error" };

export function Sources({ messageId }: { messageId: Id }) {
  const t = useT("chat");
  const [state, setState] = useState<State>({ kind: "loading" });
  // Keyword-only answers: whether the search model is on its way (download or embedding).
  const [progress, setProgress] = useState<string | null>(null);
  // The project's files weren't searched (no search model): said even when attached documents were read.
  const keyword = state.kind === "ready" && state.sources.project_unsearched === true;
  useEffect(() => {
    if (!keyword || statusLoader === null) return;
    let live = true;
    statusLoader()
      .then((s) => {
        if (live) setProgress(progressText(s));
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [keyword]);
  const load = useCallback(() => {
    if (loader === null) {
      setState({ kind: "none" });
      return () => {};
    }
    let live = true;
    setState({ kind: "loading" });
    loader(messageId)
      .then((s) => {
        if (live) setState(s === null ? { kind: "none" } : { kind: "ready", sources: s });
      })
      .catch((e: unknown) => {
        console.error("sources", e);
        if (live) setState({ kind: "error" });
      });
    return () => {
      live = false;
    };
  }, [messageId]);
  useEffect(() => load(), [load]);

  switch (state.kind) {
    case "none":
      return null;
    case "loading":
      return (
        <div className="sources sources-loading" aria-busy="true" data-testid="sources-loading">
          {t("sources-loading")}
        </div>
      );
    case "error":
      return (
        <div className="sources" data-testid="sources-error">
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={() => load()}>
                {t("try-again")}
              </Button>
            }
          >
            {t("sources-error")}
          </InlineMessage>
        </div>
      );
    case "ready": {
      const { citations } = state.sources;
      const leftOut = state.sources.documents_left_out ?? 0;
      return (
        <section className="sources" aria-label={t("sources-label")} data-testid="sources">
          {leftOut > 0 && (
            <div data-testid="sources-left-out">
              <InlineMessage tone="warning">
                {t("sources-left-out", { count: leftOut, shown: t.num(leftOut, { group: true }) })}
              </InlineMessage>
            </div>
          )}
          {citations.length === 0 && (leftOut > 0 || keyword) ? null : citations.length === 0 ? (
            <p className="sources-empty" data-testid="sources-empty">
              {t("sources-empty")}
            </p>
          ) : (
            <ol className="sources-list">
              {citations.map((c) => (
                <li key={c.label} data-testid="source">
                  <span className="sources-label">[{c.label}]</span> <span className="sources-file">{c.display_path}</span>
                  {/* A document's lines are lines of its extracted text, not of the page: not shown. */}
                  {c.document !== true && (
                    <>
                      {" "}
                      <span className="sources-lines">
                        {c.start_line === c.end_line
                          ? t("source-line", { line: t.num(c.start_line) })
                          : t("source-lines", { start: t.num(c.start_line), end: t.num(c.end_line) })}
                      </span>
                    </>
                  )}
                </li>
              ))}
            </ol>
          )}
          {keyword && (
            <p className="sources-mode" data-testid="sources-keyword-only">
              {progress ?? t("sources-keyword-only")}
            </p>
          )}
        </section>
      );
    }
  }
}
