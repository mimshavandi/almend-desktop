// What sits under an answer to say what the model did (#1544): the model's own notes, shown only
// on request and only while this window has them, and a short summary of a finished answer that
// opens to its steps. Both are closed by default and never move on their own.

import { ChevronRight } from "lucide-react";
import { useState } from "react";
import type { ToolFailure } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import type { Notes } from "../state/chat";
import { formatWait } from "./RunProgress";
import { firstLine, toolHead } from "./ToolCards";
import { ICON } from "./primitives";

/**
 * The reasoning the model wrote for this answer, collapsed. It is the model's text, not checked,
 * and it exists only in this window: it is not saved, sent or exported (#1544). Plain text, never
 * read as markup. The open state stays while more arrives.
 */
export function Reasoning({ notes }: { notes: Notes }) {
  const t = useT("chat");
  // The text is drawn only while the block is open: a closed one costs nothing as it grows.
  const [open, setOpen] = useState(false);
  return (
    <details className="answer-detail answer-reasoning" data-testid="reasoning" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        <ChevronRight {...ICON} className="answer-chevron" aria-hidden="true" />
        <span className="answer-detail-title">{t("reasoning-title")}</span>
        <span className="dn-help">{t("reasoning-note")}</span>
      </summary>
      {open && notes.cut && <p className="dn-help">{t("reasoning-cut")}</p>}
      {/* A scrolling block: focusable, so the keyboard can reach text below the fold. */}
      {open && (
        <div className="answer-notes" dir="auto" tabIndex={0} role="group" aria-label={t("reasoning-title")} data-testid="reasoning-text">
          {notes.text}
        </div>
      )}
    </details>
  );
}

/** One thing the answer did: a tool it used, or an artifact it made or changed. */
export type DidStep =
  | { kind: "tool"; name: string; failure: ToolFailure | undefined; failed: boolean; tries: number; result: string }
  | { kind: "artifact"; title: string; version: number };

/** A title keeps its own direction inside a sentence that reads the other way. */
const isolate = (title: string) => `\u2068${title}\u2069`;

/** Stands where a title goes while a message is read, so the title can be set apart in its own element. */
const TITLE_HERE = "\uE000";

/** A message with a title in it, the title in `<bdi>` so its direction doesn't change the words around it. */
function Titled({ text, title }: { text: string; title: string }) {
  const [before, after] = text.split(TITLE_HERE);
  return (
    <>
      {before}
      <bdi>{title}</bdi>
      {after}
    </>
  );
}

/** A call the person didn't allow, the engine refused, or the model's output cut off never ran. */
const NOT_RUN: ReadonlySet<ToolFailure> = new Set<ToolFailure>(["declined", "refused", "cut_off"]);
const didntRun = (s: Extract<DidStep, { kind: "tool" }>) => s.failure !== undefined && NOT_RUN.has(s.failure);

/** The card's own words for how a call ended (see ToolCallCard). */
function ended(s: Extract<DidStep, { kind: "tool" }>, t: T): string {
  if (!s.failed) return t("step-done");
  switch (s.failure) {
    case "declined":
      return t("step-declined");
    case "refused":
      return t("step-refused");
    case "cut_off":
      return t("step-cut-off");
    default:
      return t("step-failed");
  }
}

/** "Used 2 tools · updated “Snake game” to v5 · 42 seconds", or null when there is nothing to say. */
export function didSummary(steps: DidStep[], tookMs: number | undefined, t: T): string | null {
  const tools = steps.filter((s) => s.kind === "tool");
  const ran = tools.filter((s) => !didntRun(s));
  const parts: string[] = [];
  if (ran.length > 0) {
    const failed = ran.filter((s) => s.failed).length;
    const used = { count: ran.length, shown: t.num(ran.length) };
    parts.push(failed > 0 ? t("did-tools-failed", { ...used, failed: t.num(failed) }) : t("did-tools", used));
  }
  const notRun = tools.length - ran.length;
  if (notRun > 0) parts.push(t("did-not-run", { shown: t.num(notRun) }));
  for (const s of steps) {
    if (s.kind === "artifact") {
      parts.push(
        s.version === 1
          ? t("did-made", { title: isolate(s.title) })
          : t("did-updated", { title: isolate(s.title), version: t.num(s.version) }),
      );
    }
  }
  if (parts.length === 0) return null;
  if (tookMs !== undefined && tookMs >= 1000) parts.push(formatWait(tookMs, t));
  const text = parts.join(" · ");
  // The summary starts with a capital in the languages that have them; the rest has none to change.
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/**
 * Under a finished answer: what it did, in one line that opens to the steps. The time is shown
 * only for an answer this window watched from its start to its end, however it ended (finished,
 * stopped or failed): the stored answer doesn't keep it.
 */
export function WhatItDid({ steps, tookMs }: { steps: DidStep[]; tookMs?: number | undefined }) {
  const t = useT("chat");
  const tc = useT("tools");
  const text = didSummary(steps, tookMs, t);
  if (text === null) return null;
  return (
    <details className="answer-detail answer-did" data-testid="what-it-did">
      <summary>
        <ChevronRight {...ICON} className="answer-chevron" aria-hidden="true" />
        <span className="answer-detail-title">{t("did-title")}</span>
        <span className="dn-help" data-testid="what-it-did-summary">
          {text}
        </span>
      </summary>
      <ol className="answer-steps">
        {steps.map((s, i) =>
          s.kind === "tool" ? (
            <li key={i}>
              <span className="answer-step-name">{toolHead(s.name, tc).label}</span>
              {s.tries > 0
                ? t("step-ended-tries", { status: ended(s, t), count: s.tries + 1, shown: t.num(s.tries + 1) })
                : t("step-ended", { status: ended(s, t) })}
              {s.failed && <span className="dn-help">{firstLine(s.result, tc)}</span>}
            </li>
          ) : (
            <li key={i}>
              <Titled
                title={s.title}
                text={
                  s.version === 1
                    ? t("did-step-made", { title: TITLE_HERE })
                    : t("did-step-updated", { title: TITLE_HERE, version: t.num(s.version) })
                }
              />
            </li>
          ),
        )}
      </ol>
    </details>
  );
}
