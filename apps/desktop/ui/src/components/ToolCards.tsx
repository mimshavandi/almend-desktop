// Tool call, approval and outcome-unknown cards (design-system §4, chat-specific).
// Approval rules: the title says the action, the exact arguments are always shown, risk has
// a badge, "Allow 8 hours" is hidden for destructive/sensitive tools, ⌘↵ allows,
// Esc denies, and nothing ever auto-allows (an unanswered request is denied by the backend).

import { Check, ChevronRight, CircleAlert, Eye, KeyRound, Lock, LoaderCircle, Plug, RotateCcw, ShieldAlert, Wrench } from "lucide-react";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import type { ApprovalDecision, ApprovalPrompt, RiskTier, ToolFailure, UnknownOutcome } from "../ipc/types";
import { isMac, mod } from "../platform";
import { Badge, Button, ICON, InlineMessage } from "./primitives";

const SMALL = { size: 12, strokeWidth: 1.5 } as const;

/** `mcp__files__write_file` → server `files`, tool `write_file`. */
export function toolLabel(name: string): { server: string | null; tool: string } {
  const m = /^mcp__(.+?)__(.+)$/.exec(name);
  return m ? { server: m[1] ?? null, tool: m[2] ?? name } : { server: null, tool: name };
}

/** The plain labels of the app's own tools (design ToolCallCard). */
const OWN_TOOL_LABELS: Record<string, string> = {
  artifact_create: "Create artifact",
  artifact_rewrite: "Rewrite artifact",
  artifact_update: "Edit artifact",
  artifact_guide: "Read the artifact guide",
};

/** What the status line says while the model writes a call to one of the app's own tools. */
const OWN_TOOL_DOING: Record<string, string> = {
  artifact_create: "Writing the artifact",
  artifact_rewrite: "Rewriting the artifact",
  artifact_update: "Editing the artifact",
  artifact_guide: "Reading the artifact guide",
};

/** "Writing the artifact" for a tool the app knows; for any other, the tool as it is named. */
export function toolDoing(name: string): string {
  return OWN_TOOL_DOING[name] ?? `Writing a call to ${toolLabel(name).tool}`;
}

/** What a card's head says: a plain label for the app's own tools, else the tool as it is. */
export function toolHead(name: string): { label: string; raw: string | null; server: string | null } {
  const own = OWN_TOOL_LABELS[name];
  if (own !== undefined) return { label: own, raw: name, server: null };
  const { server, tool } = toolLabel(name);
  return { label: tool, raw: null, server };
}

const RISK: Record<RiskTier, { label: string; tone: "neutral" | "accent" | "warning" | "danger" }> = {
  read: { label: "Reads data", tone: "neutral" },
  low_write: { label: "Changes local data", tone: "accent" },
  external_write: { label: "Acts outside the app", tone: "warning" },
  destructive: { label: "Can delete or overwrite", tone: "danger" },
  sensitive: { label: "Sensitive", tone: "danger" },
};

export function RiskBadge({ risk }: { risk: RiskTier }) {
  const r = RISK[risk];
  return (
    <Badge tone={r.tone} icon={<ShieldAlert {...SMALL} aria-hidden="true" />}>
      {r.label}
    </Badge>
  );
}

/** JSON for display, with invisible and control characters (bidi overrides, zero-width
 * marks, C0/C1, U+2028/U+2029 line and paragraph separators) shown as `\u{…}` escapes,
 * so what the user reads is what the tool gets. */
export function showArgs(value: unknown): string {
  const text = JSON.stringify(value ?? {}, null, 2) ?? "null";
  return text.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, (c) =>
    c === "\n" ? c : `\\u{${(c.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}}`,
  );
}

function Args({ value }: { value: unknown }) {
  return <pre className="tool-args">{showArgs(value)}</pre>;
}

export type ToolCallStatus = "running" | "done" | "error";

/** An earlier try of the same call that failed (design ToolCallAttempts). */
export interface ToolAttempt {
  args: unknown;
  result: string;
}

/** The first line of a tool's message, for one row; a plain sentence when there is none. */
export function firstLine(result: string): string {
  const line = result.split("\n").find((l) => l.trim() !== "")?.trim() ?? "";
  return line === "" ? "No message from the tool." : line;
}

const CUT_OFF_LINE = "Cut off at the model's output limit. It's continuing in smaller steps.";

export function ToolCallCard({
  name,
  args,
  status,
  result: shownResult,
  tries = [],
  failure,
  afterRead,
  onRetry,
  onReconnect,
}: {
  name: string;
  args: unknown;
  status: ToolCallStatus;
  result: string;
  /** Earlier failed tries of this call, oldest first; the card is their last try. */
  tries?: ToolAttempt[];
  /** Why it failed, when `status` is "error". */
  failure?: ToolFailure | undefined;
  /** It asked first because the chat had read outside content, and wasn't allowed. */
  afterRead?: boolean | undefined;
  /** Answers again (the answer's own Retry), offered on a failed call when the answer can be retried. */
  onRetry?: (() => void) | undefined;
  /** Opens where a connected server is reconnected, offered when its server couldn't be reached. */
  onReconnect?: (() => void) | undefined;
}) {
  // A call the model's output limit cut off says so in plain words, not in the model's text.
  const result = failure === "cut_off" ? CUT_OFF_LINE : shownResult;
  const retried = tries.length > 0;
  const count = tries.length + 1;
  // A call that failed on every try opens by itself to show why; a single failure doesn't.
  const [open, setOpen] = useState(retried && status === "error");
  // Only the final outcome of a retried call is announced, and only when it changes here.
  const [said, setSaid] = useState<{ text: string; failed: boolean } | null>(null);
  const was = useRef(status);
  useEffect(() => {
    if (was.current === "running" && status !== "running" && retried) {
      setSaid({ text: `${toolHead(name).label}, ${status === "done" ? "done" : "failed"} after ${count} tries`, failed: status === "error" });
      if (status === "error") setOpen(true);
    }
    was.current = status;
  }, [status, retried, name, count]);
  const [started] = useState(() => Date.now());
  const [now, setNow] = useState(started);
  useEffect(() => {
    if (status !== "running") return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [status]);
  const { server, label, raw } = toolHead(name);
  const attemptsId = useId();
  const secs = Math.max(0, Math.round((now - started) / 1000));
  // Declined and refused calls didn't run: they say so instead of "Failed", and offer no Retry.
  const didntRun = status === "error" && (failure === "declined" || failure === "refused" || failure === "cut_off");
  const failedWord =
    failure === "declined" ? "Not approved" : failure === "refused" ? "Didn't run" : failure === "cut_off" ? "Cut off" : "Failed";
  const reconnect = status === "error" && failure === "unreachable" && server !== null ? onReconnect : undefined;
  const retryHere = didntRun ? undefined : onRetry;
  const outcome = status === "running" ? "running" : status === "done" ? "done" : failedWord.toLowerCase();
  return (
    <div className={`tool-card tool-${status}`} data-testid="tool-call-card">
      <button
        type="button"
        className="tool-head"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        {...(retried
          ? {
              "aria-label": `${server !== null ? `${server} · ` : ""}${label}, ${outcome}${
                status === "running" ? `, try ${count}` : ` after ${count} tries`
              }`,
            }
          : {})}
      >
        <ChevronRight {...ICON} className="tool-chevron" aria-hidden="true" />
        <Wrench {...ICON} aria-hidden="true" />
        <span className="tool-name">
          {server !== null && <span className="tool-server">{server} · </span>}
          {label}
        </span>
        {status === "running" && (
          <span className="tool-status">
            <LoaderCircle {...SMALL} className="dn-spin" aria-hidden="true" /> Running {secs} s
            {retried && ` · try ${count}`}
          </span>
        )}
        {status === "done" && (
          <span className="tool-status">
            <Check {...SMALL} aria-hidden="true" /> Done
            {retried && <span className="tool-tries">after {count} tries</span>}
          </span>
        )}
        {status === "error" && (
          <span className="tool-status tool-status-error">
            <CircleAlert {...SMALL} aria-hidden="true" /> {failedWord}
            {retried && ` after ${count} tries`}
          </span>
        )}
      </button>
      {/* Always in the page, so screen readers already watch them; only the text changes. */}
      <span className="dn-visually-hidden" role="status" data-testid="tool-outcome">
        {said !== null && !said.failed ? said.text : ""}
      </span>
      <span className="dn-visually-hidden" role="alert" data-testid="tool-outcome-failed">
        {said !== null && said.failed ? said.text : ""}
      </span>
      {afterRead === true && status !== "running" && (
        <p className="dn-help tool-after-read" data-testid="tool-after-read">
          <Eye {...SMALL} aria-hidden="true" /> Asked first because this chat had read content from outside.
        </p>
      )}
      {open && (
        <div className="tool-body">
          {status === "error" && (retried || retryHere !== undefined || reconnect !== undefined) && (
            <InlineMessage
              tone="error"
              {...(reconnect !== undefined || retryHere !== undefined
                ? {
                    action: (
                      <>
                        {reconnect !== undefined && (
                          <Button size="sm" icon={<Plug {...ICON} aria-hidden="true" />} onClick={reconnect}>
                            Reconnect
                          </Button>
                        )}
                        {retryHere !== undefined && (
                          <Button size="sm" icon={<RotateCcw {...ICON} aria-hidden="true" />} onClick={retryHere}>
                            Retry
                          </Button>
                        )}
                      </>
                    ),
                  }
                : {})}
            >
              {firstLine(result)}
            </InlineMessage>
          )}
          {retried && (
            <>
              <div className="tool-label" id={`${attemptsId}-h`}>
                Attempts
              </div>
              <ol className="tool-attempts" aria-labelledby={`${attemptsId}-h`}>
                {[...tries, { args, result }].map((t, i) => {
                  const last = i === tries.length;
                  const state = last ? (status === "running" ? "Running" : status === "done" ? "Done" : "Failed") : "Failed";
                  return (
                    <li key={i} className="tool-attempt">
                      <details>
                        <summary>
                          <span className="tool-attempt-n">Try {i + 1}</span>
                          <span className="tool-attempt-msg">
                            {last && status !== "error" ? (status === "done" ? "Ran" : "Running") : firstLine(t.result)}
                          </span>
                          <span className={`tool-attempt-state${state === "Failed" ? " tool-status-error" : ""}`}>{state}</span>
                        </summary>
                        <Args value={t.args} />
                        {state === "Failed" && (
                          <>
                            <div className="tool-label">Error</div>
                            <pre className="tool-args">{t.result === "" ? "No message from the tool." : t.result}</pre>
                          </>
                        )}
                      </details>
                    </li>
                  );
                })}
              </ol>
            </>
          )}
          {raw !== null && (
            <>
              <div className="tool-label">Tool</div>
              <pre className="tool-args">{raw}</pre>
            </>
          )}
          <div className="tool-label">Arguments</div>
          <Args value={args} />
          {result !== "" && (
            <>
              <div className="tool-label">Result</div>
              <pre className="tool-args">{result}</pre>
            </>
          )}
        </div>
      )}
    </div>
  );
}

export const KEY_GUARD_MS = 500;

export function ApprovalCard({
  prompt,
  onDecide,
}: {
  prompt: ApprovalPrompt;
  onDecide: (d: ApprovalDecision) => Promise<void>;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [busy, setBusy] = useState<ApprovalDecision | null>(null);
  // Input in the first moments after the card appears was meant for whatever the user was
  // doing (⌘↵ in the composer, a double-click on the previous card); it never decides.
  const mountedAt = useRef(Date.now());
  // A tool that sends, answers or pays always asks: no "Always allow", whatever its policy.
  // A key, token or password was found in the arguments or the result (#1244).
  const secret = prompt.secret ?? null;
  const mustAsk = prompt.approval_required === true || secret !== null;
  // The chat read from outside: this call asks again, and a standing choice is paused
  // (ADR-0033 §3.5). A tool that always asks keeps its own line.
  const read = prompt.read ?? [];
  const afterRead = read.length > 0;
  const canRemember =
    !mustAsk &&
    !afterRead &&
    prompt.policy === "ask_once_per_conversation" &&
    prompt.risk !== "destructive" &&
    prompt.risk !== "sensitive";
  const titleId = `approval-${prompt.request_id}`;
  const whyId = `approval-why-${prompt.request_id}`;

  // Take focus only when the user isn't typing: never pull focus out of the composer (or
  // any field) mid-message. The live region announces the card either way.
  useEffect(() => {
    const active = document.activeElement;
    const typing =
      active instanceof HTMLTextAreaElement ||
      active instanceof HTMLInputElement ||
      (active instanceof HTMLElement && active.isContentEditable);
    if (!typing) ref.current?.focus();
  }, []);

  const decide = async (d: ApprovalDecision) => {
    if (busy !== null) return;
    // Clicks and keys in the first half second after the card appears were aimed at
    // something else (e.g. a double-click on the previous card's "Allow once").
    if (Date.now() - mountedAt.current < KEY_GUARD_MS) return;
    setBusy(d);
    try {
      await onDecide(d);
    } finally {
      setBusy(null);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // Only keys pressed inside this card, and not in its first half second.
    if (!(e.target instanceof Node) || !e.currentTarget.contains(e.target)) return;
    if (Date.now() - mountedAt.current < KEY_GUARD_MS) return;
    const m = isMac ? e.metaKey : e.ctrlKey;
    if (m && e.key === "Enter") {
      e.preventDefault();
      void decide("approve");
    } else if (e.key === "Escape") {
      e.preventDefault();
      void decide("deny");
    }
  };

  const { server, tool } = toolLabel(prompt.capability_id.replace(/^mcp\.([^.]+)\./, "mcp__$1__"));
  return (
    <div
      ref={ref}
      className="approval-card"
      role="group"
      aria-labelledby={titleId}
      {...(mustAsk || afterRead ? { "aria-describedby": whyId } : {})}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      data-testid="approval-card"
    >
      <div className="approval-head">
        <h3 id={titleId}>{prompt.title}</h3>
        <RiskBadge risk={prompt.risk} />
      </div>
      {prompt.description !== "" && <p className="dn-help">{prompt.description}</p>}
      {secret === "result" ? (
        <div className="tool-label">Result of {server !== null ? `${server} · ${tool}` : prompt.capability_id}</div>
      ) : (
        <>
          <div className="tool-label">
            {server !== null ? `${server} · ${tool}` : prompt.capability_id} will receive
          </div>
          <Args value={prompt.arguments} />
        </>
      )}
      {secret !== null && (
        <p id={whyId} className="dn-help approval-why" data-testid="approval-why">
          <KeyRound {...SMALL} aria-hidden="true" />{" "}
          {secret === "arguments"
            ? "These arguments look like they hold a key, token or password. Check them before they go anywhere."
            : "This result looks like it holds a key, token or password. Let it through only if you expect that."}
        </p>
      )}
      {mustAsk && secret === null && (
        <p id={whyId} className="dn-help approval-why" data-testid="approval-why">
          <Lock {...SMALL} aria-hidden="true" /> This tool always asks, and each use is recorded.
          {afterRead && " This chat has also read content from outside."}
        </p>
      )}
      {!mustAsk && secret === null && afterRead && (
        <p id={whyId} className="dn-help approval-why" data-testid="approval-why">
          <Eye {...SMALL} aria-hidden="true" /> This chat has read content from outside, so it asks first.
          {prompt.paused === "chat_grant" && " Your “Allow 8 hours” for this tool is paused for this call."}
          {prompt.paused === "run_without_asking" && " Your “Run without asking” for this tool is paused for this call."}
        </p>
      )}
      {afterRead && (
        <details className="approval-read" data-testid="approval-read">
          <summary className="dn-help">What it read</summary>
          <ul className="dn-help">
            {read.map((r) => (
              <li key={`${r.kind}/${r.name}`}>
                {r.kind === "web_search"
                  ? "Web search"
                  : r.kind === "addon"
                    ? "Add-on"
                    : r.kind === "document"
                      ? "Attached document"
                      : "Tool server"}
                {r.kind === "web_search" ? "" : ` · ${r.name}`}
              </li>
            ))}
          </ul>
        </details>
      )}
      <div className="approval-actions">
        <Button
          variant="primary"
          loading={busy === "approve"}
          onClick={() => void decide("approve")}
          aria-keyshortcuts={`${isMac ? "Meta" : "Control"}+Enter`}
        >
          {secret === "result" ? "Let it through" : "Allow once"} <kbd className="on-accent">{mod}↵</kbd>
        </Button>
        {canRemember && (
          <Button
            loading={busy === "approve_for_conversation"}
            onClick={() => void decide("approve_for_conversation")}
          >
            Allow 8 hours
          </Button>
        )}
        <Button
          variant="ghost"
          loading={busy === "deny"}
          onClick={() => void decide("deny")}
          aria-keyshortcuts="Escape"
        >
          Deny <kbd>Esc</kbd>
        </Button>
      </div>
    </div>
  );
}

export function UnknownOutcomeCard({
  outcome,
  onResolve,
}: {
  outcome: UnknownOutcome;
  onResolve: (happened: boolean) => Promise<void>;
}) {
  const [busy, setBusy] = useState<boolean | null>(null);
  const resolve = async (happened: boolean) => {
    setBusy(happened);
    try {
      await onResolve(happened);
    } finally {
      setBusy(null);
    }
  };
  return (
    <div className="approval-card unknown-card" role="group" aria-label="Outcome unknown" data-testid="unknown-outcome-card">
      <div className="approval-head">
        <h3>Did this go through?</h3>
        <Badge tone="warning">Outcome unknown</Badge>
      </div>
      <p className="dn-help">
        <code>{outcome.capability_id}</code> was interrupted, so it may or may not have happened.
        Check, then tell the app. It won't run this again until you do.
      </p>
      <Args value={outcome.arguments} />
      <div className="approval-actions">
        <Button loading={busy === true} onClick={() => void resolve(true)}>
          It went through
        </Button>
        <Button variant="ghost" loading={busy === false} onClick={() => void resolve(false)}>
          It didn't happen
        </Button>
      </div>
    </div>
  );
}
