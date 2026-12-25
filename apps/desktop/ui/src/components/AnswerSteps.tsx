// What sits under an answer to say what the model did (#1544): the model's own notes, shown only
// on request and only while this window has them, and a short summary of a finished answer that
// opens to its steps. Both are closed by default and never move on their own.

import { ChevronRight } from "lucide-react";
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
  return (
    <details className="answer-detail answer-reasoning" data-testid="reasoning">
      <summary>
        <ChevronRight {...ICON} className="answer-chevron" aria-hidden="true" />
        <span className="answer-detail-title">Reasoning</span>
        <span className="dn-help">The model's notes, not checked</span>
      </summary>
      {notes.cut && <p className="dn-help">The start of the notes is left out.</p>}
      {/* A scrolling block: focusable, so the keyboard can reach text below the fold. */}
      <div className="answer-notes" dir="auto" tabIndex={0} role="region" aria-label="Reasoning" data-testid="reasoning-text">
        {notes.text}
      </div>
    </details>
  );
}

/** One thing the answer did: a tool it used, or an artifact it made or changed. */
export type DidStep =
  | { kind: "tool"; name: string; failed: boolean; tries: number; result: string }
  | { kind: "artifact"; title: string; version: number };

/** "Used 2 tools · updated “Snake game” to v5 · 42 seconds", or null when there is nothing to say. */
export function didSummary(steps: DidStep[], tookMs: number | undefined): string | null {
  const tools = steps.filter((s) => s.kind === "tool");
  const parts: string[] = [];
  if (tools.length > 0) {
    const failed = tools.filter((s) => s.failed).length;
    parts.push(`Used ${tools.length} ${tools.length === 1 ? "tool" : "tools"}${failed > 0 ? ` (${failed} failed)` : ""}`);
  }
  for (const s of steps) {
    if (s.kind === "artifact") parts.push(s.version === 1 ? `made “${s.title}”` : `updated “${s.title}” to v${s.version}`);
  }
  if (parts.length === 0) return null;
  if (tookMs !== undefined && tookMs >= 1000) parts.push(formatWait(tookMs));
  const text = parts.join(" · ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/**
 * Under a finished answer: what it did, in one line that opens to the steps. The time is shown
 * only for an answer finished while this window was watching: the stored answer doesn't keep it.
 */
export function WhatItDid({ steps, tookMs }: { steps: DidStep[]; tookMs?: number | undefined }) {
  const text = didSummary(steps, tookMs);
  if (text === null) return null;
  return (
    <details className="answer-detail answer-did" data-testid="what-it-did">
      <summary>
        <ChevronRight {...ICON} className="answer-chevron" aria-hidden="true" />
        <span className="answer-detail-title">What it did</span>
        <span className="dn-help" data-testid="what-it-did-summary">
          {text}
        </span>
      </summary>
      <ol className="answer-steps">
        {steps.map((s, i) =>
          s.kind === "tool" ? (
            <li key={i}>
              <span className="answer-step-name">{toolHead(s.name).label}</span>
              {` · ${s.failed ? "failed" : "done"}${s.tries > 0 ? ` after ${s.tries + 1} tries` : ""}`}
              {s.failed && <span className="dn-help">{firstLine(s.result)}</span>}
            </li>
          ) : (
            <li key={i}>{s.version === 1 ? `Made “${s.title}”` : `Updated “${s.title}” to v${s.version}`}</li>
          ),
        )}
      </ol>
    </details>
  );
}
