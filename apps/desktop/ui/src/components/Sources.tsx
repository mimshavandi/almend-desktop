// What an answer was given from the project's files and the chat's attached documents (#116,
// knowledge.rs).
// The sources come from the retrieval itself, recorded when the turn started, not from what
// the model wrote, so a citation can't be invented. Shown under the answer: the file and line
// range of each excerpt, and, when the search model isn't downloaded, that the project's files
// weren't searched and where to get it (no keyword stand-in, #1667).

import { useCallback, useEffect, useState } from "react";
import type { Id, KnowledgeStatus, MessageSources } from "../ipc/types";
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

export const KEYWORD_ONLY = "The project's files weren't searched: project search needs its search model. Download it from the project's Files.";

type State =
  | { kind: "loading" }
  | { kind: "none" }
  | { kind: "ready"; sources: MessageSources }
  | { kind: "error" };

export function Sources({ messageId }: { messageId: Id }) {
  const [state, setState] = useState<State>({ kind: "loading" });
  // Keyword-only answers: whether the search model is on its way (download or embedding).
  const [progress, setProgress] = useState<string | null>(null);
  // The advice to add the search model is about the project's files: an answer given
  // documents alone (always searched by keyword) doesn't get it.
  const keyword =
    state.kind === "ready" &&
    state.sources.mode === "keyword" &&
    !(state.sources.citations.length > 0 && state.sources.citations.every((c) => c.document === true));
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
          Loading sources…
        </div>
      );
    case "error":
      return (
        <div className="sources" data-testid="sources-error">
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={() => load()}>
                Try again
              </Button>
            }
          >
            The sources for this answer couldn't be loaded.
          </InlineMessage>
        </div>
      );
    case "ready": {
      const { citations } = state.sources;
      const leftOut = state.sources.documents_left_out ?? 0;
      return (
        <section className="sources" aria-label="Sources from the files" data-testid="sources">
          {leftOut > 0 && (
            <div data-testid="sources-left-out">
              <InlineMessage tone="warning">
                {leftOut === 1
                  ? "A passage of your documents didn't fit in what this model can read at once, so the answer didn't see it."
                  : `${leftOut} passages of your documents didn't fit in what this model can read at once, so the answer didn't see them.`}
              </InlineMessage>
            </div>
          )}
          {citations.length === 0 && (leftOut > 0 || keyword) ? null : citations.length === 0 ? (
            <p className="sources-empty" data-testid="sources-empty">
              No passages in the files matched this question.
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
                        {c.start_line === c.end_line ? `line ${c.start_line}` : `lines ${c.start_line}–${c.end_line}`}
                      </span>
                    </>
                  )}
                </li>
              ))}
            </ol>
          )}
          {keyword && (
            <p className="sources-mode" data-testid="sources-keyword-only">
              {progress ?? KEYWORD_ONLY}
            </p>
          )}
        </section>
      );
    }
  }
}
