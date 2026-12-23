// Right-hand artifact pane (ADR-0004, T-ART-06; design standard §4). The renderer and its
// chrome (version switcher, restore, error bar + Ask to fix, network notice) come from
// ui/artifact-sandbox; this component lists the chat's artifacts and mounts that view.
// The sandbox package is loaded only when an artifact is shown (its renderers are large).

import { ArrowLeft, Code2, FileText, Image, LayoutTemplate, Network, Sparkles } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactElement } from "react";
import type { ArtifactView as SandboxView, Artifact as SandboxArtifact, FixRequest, KeyPress } from "@dn-artifacts";
import { ArtifactWebviewFrame } from "../artifactWebview";
import { autoRepairs, liveVersions } from "../autoRepair";
import type { Api } from "../ipc/commands";
import { isMac, usesArtifactWebview } from "../platform";
import type { ArtifactCapability, ArtifactDetail, ArtifactSummary, ArtifactType, ArtifactVersionView, Id } from "../ipc/types";
import { ArtifactPermissions, type ModelLine } from "./ArtifactPermissions";
import { Button, ICON, InlineMessage } from "./primitives";

/** Lower-case hex SHA-256 of `text` (UTF-8), as the bridge's `content_hash` makes it. */
export async function sha256Hex(text: string): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export interface ArtifactPaneProps {
  /** The app's IPC (the dev mock in a browser). */
  api: Api;
  artifacts: ArtifactSummary[];
  /** The artifact shown, with every version; `null` while none is open (or loading). */
  detail: ArtifactDetail | null;
  /** Frame shell on the artifact origin (see `artifactFrameUrl`). */
  frameUrl: string;
  onOpen: (id: Id) => void;
  onRestore: (id: Id, n: number) => void;
  /** "Ask to fix": the prompt is sent as the user's next message. */
  onFix: (prompt: string) => void;
  /** Display name of a model ref, for "Made by <model>". */
  modelName: (ref: string) => string;
  /** Names the Chat model for the permissions' model line. */
  modelLine: (ref: string | null) => ModelLine | null;
  /** Content as rendered, with the AI-generated marker; stored versions stay unchanged. */
  mark?: (type: ArtifactType, version: ArtifactVersionView) => string;
  onClose: () => void;
  /** The open artifact's copy is from before a removal: fetch it again. */
  onStale: (id: Id) => void;
  /** Shown at the top of the pane, e.g. [`NO_ARTIFACT_TOOLS`] for a model without tool calling. */
  notice?: string | null;
  /** The model is answering: an automatic repair waits until it is done. */
  busy?: boolean;
  /** The chat that is open. An artifact of another chat is never repaired on its own. */
  chatId?: Id | null;
}

/**
 * The chat model can't make artifacts: artifacts are made only through tool calls, and there is
 * no text-format fallback (ADR-0004 amendment).
 */
export const NO_ARTIFACT_TOOLS = "This model can't make artifacts: it doesn't support tool calls.";

export function typeLabel(t: ArtifactType): string {
  switch (t.kind) {
    case "html":
      return "HTML";
    case "react":
      return "React";
    case "svg":
      return "SVG";
    case "mermaid":
      return "Diagram";
    case "markdown":
    case "doc":
      return "Document";
    case "code":
      return t.language;
  }
}

export function TypeIcon({ type }: { type: ArtifactType }): ReactElement {
  const Icon =
    type.kind === "markdown"
      ? FileText
      : type.kind === "svg"
        ? Image
        : type.kind === "mermaid"
          ? Network
          : type.kind === "code"
            ? Code2
            : LayoutTemplate;
  return <Icon {...ICON} aria-hidden="true" />;
}

/**
 * App shortcuts (App.tsx, design-system §7) that still work while the artifact has focus: new
 * chat, settings, sidebar. Artifact code can post a "key" report without any key being pressed,
 * so only shortcuts that just move around the app are passed on. Stop (⌘/Ctrl+.) and copy last
 * answer (⌘/Ctrl+Shift+C) are not: a forged report could cancel every answer or overwrite the
 * clipboard.
 */
export const FRAME_SHORTCUTS: ReadonlySet<string> = new Set(["n", ",", "\\"]);

/** Forwarded shortcuts closer together than this are dropped (a forged report can't loop one). */
export const FRAME_SHORTCUT_GAP_MS = 500;

/** What a key pressed in the frame does: close the pane, run an app shortcut, or nothing. */
export function frameKeyAction(k: KeyPress, mac = isMac): "close" | "shortcut" | null {
  if (k.key === "Escape" && !k.ctrl && !k.meta && !k.alt) return "close";
  const mod = mac ? k.meta : k.ctrl;
  return mod && !k.alt && !k.shift && FRAME_SHORTCUTS.has(k.key.toLowerCase()) ? "shortcut" : null;
}

/** `frameKeyAction` with a rate limit on shortcuts (Escape only closes, so it isn't limited). */
export function frameKeyGate(now: () => number = () => Date.now()): (k: KeyPress, mac?: boolean) => "close" | "shortcut" | null {
  let last = Number.NEGATIVE_INFINITY;
  return (k, mac = isMac) => {
    const action = frameKeyAction(k, mac);
    if (action !== "shortcut") return action;
    const t = now();
    if (t - last < FRAME_SHORTCUT_GAP_MS) return null;
    last = t;
    return action;
  };
}

type Sandbox = typeof import("@dn-artifacts");
let sandbox: Promise<Sandbox> | null = null;
function loadSandbox(): Promise<Sandbox> {
  sandbox ??= import("@dn-artifacts");
  return sandbox;
}

/**
 * What a version asks for that the pane can offer. The Windows artifact webview's relay answers
 * "unavailable" for the file items (ADR-0012), so they aren't offered there.
 */
export function askedCapabilities(caps: readonly string[], webview: boolean): ArtifactCapability[] {
  return caps.filter(
    (c): c is ArtifactCapability =>
      c === "storage" || c === "model" || (!webview && (c === "files.open" || c === "files.save")),
  );
}

/**
 * One request from the artifact. While the person has not answered the permission prompt the
 * host says `awaiting_answer`; the call then waits for the answer and asks again, so it does not
 * fail under an open prompt. A "no" comes back as the host's own refusal.
 */
/** Calls one artifact may hold at a time; more are refused at once. */
export const MAX_HELD_CALLS = 16;

export async function callUntilAnswered<R extends { Ok: unknown } | { Err: { code: string; message: string } }>(
  once: () => Promise<R>,
  nextAnswer: () => Promise<void>,
  /** Counts the answers given so far: one that came while the call was in flight is not missed. */
  answers: () => number,
  /** Whether a prompt is open to answer; without one the call is refused instead of held. */
  canWait: () => boolean,
): Promise<R> {
  for (;;) {
    const seen = answers();
    const r = await once();
    if (!("Err" in r) || r.Err.code !== "awaiting_answer") return r;
    if (!canWait()) return { Err: { code: "not_allowed", message: "This isn't allowed for this artifact" } } as R;
    if (answers() === seen) await nextAnswer();
  }
}

export function ArtifactPane(p: ArtifactPaneProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<SandboxView | null>(null);
  const [viewReady, setViewReady] = useState(0);
  const [loadError, setLoadError] = useState<string | null>(null);
  // Per-artifact network permission: this session only, never stored.
  const network = useRef<Set<Id>>(new Set());
  // The version on screen and what it asks for (ADR-0024 §4), and the artifacts whose asking
  // notice was folded with "Not now" (this session only).
  const [shown, setShown] = useState<{ id: Id; n: number; asks: ArtifactCapability[] } | null>(null);
  const [notNow, setNotNow] = useState<ReadonlySet<Id>>(new Set());
  const hasDetail = p.detail !== null;
  const latest = useRef(p);
  latest.current = p;
  // Calls held for the person's answer to a permission prompt, woken when one is given.
  const answered = useRef(new Set<() => void>());
  const answerCount = useRef(0);
  // An answerable notice is on screen.
  const canPrompt = useRef(false);
  const wake = useCallback(() => {
    answerCount.current += 1;
    const held = [...answered.current];
    answered.current.clear();
    for (const resolve of held) resolve();
  }, []);
  // Stable, because the permissions component runs it from an effect and again on cleanup: a new
  // function on each render would wake every held call each time the pane re-rendered.
  const onAnswerable = useCallback(
    (open: boolean) => {
      // An answerable notice is on screen. When it goes (Not now, a newer version), held calls
      // are let go: they ask again and are refused.
      canPrompt.current = open;
      if (!open) wake();
    },
    [wake],
  );
  // The app's own repairs of an error (autoRepair.ts): a bounded loop, with its state outside the
  // pane, only for what the model made in this session, and only in the chat that is open.
  const waiting = useRef<FixRequest | null>(null);
  const [stopped, setStopped] = useState<string | null>(null);
  const consider = (req: FixRequest): void => {
    const cur = latest.current;
    const d = cur.detail;
    if (d === null || d.id !== req.artifactId) return;
    if (d.versions.at(-1)?.n !== req.version) return; // an older version on screen is the person's to look at
    if (cur.chatId == null || d.conversation_id !== cur.chatId) return;
    if (!liveVersions.isLive(req.artifactId, req.version)) return;
    // A version that asks for the person's permission (storage, the model, files) may be
    // reporting a refusal that waits for their Allow: that is theirs to answer, not a bug to repair.
    if (askedCapabilities(d.versions.at(-1)?.capabilities ?? [], usesArtifactWebview).length > 0) return;
    if (cur.busy === true) {
      waiting.current = req;
      return;
    }
    const r = autoRepairs.decide(req.artifactId, req.version, req.content, req.issues[0]?.message ?? "");
    if (r.act === "ignore") return;
    if (r.act === "stop") {
      setStopped(r.message);
      return;
    }
    setStopped(null);
    cur.onFix(req.promptFor({ auto: { n: r.n, of: r.of } }));
  };
  const considerRef = useRef(consider);
  considerRef.current = consider;
  useEffect(() => {
    if (p.busy !== true && waiting.current !== null) {
      const req = waiting.current;
      waiting.current = null;
      considerRef.current(req);
    }
  }, [p.busy]);

  useEffect(() => {
    if (!hasDetail) return;
    let dead = false;
    let view: SandboxView | null = null;
    const keyGate = frameKeyGate();
    loadSandbox()
      .then((m) => {
        if (dead || hostRef.current === null) return;
        view = new m.ArtifactView(hostRef.current, {
          frameUrl: latest.current.frameUrl,
          onRestore: (id, n) => latest.current.onRestore(id, n),
          onFix: (req) => {
            // The person asked: fresh chains, and the note of a stop is answered.
            autoRepairs.reset();
            setStopped(null);
            latest.current.onFix(req.prompt);
          },
          onIssues: (req) => considerRef.current(req),
          allowNetwork: (id) => network.current.has(id),
          onAllowNetwork: (id) => network.current.add(id),
          onShow: (a, v) =>
            setShown({ id: a.id, n: v.n, asks: askedCapabilities(v.capabilities ?? [], usesArtifactWebview) }),
          madeBy: (v) => {
            if (v.author !== "model") return null;
            const model = (v as ArtifactVersionView).model;
            return model === null ? "an AI model" : latest.current.modelName(model);
          },
          mark: (a, v) =>
            v.author === "model"
              ? (latest.current.mark?.(a.artifact_type, v as ArtifactVersionView) ?? v.content)
              : v.content,
          onKey: (k) => {
            const action = keyGate(k);
            if (action === "close") latest.current.onClose();
            else if (action === "shortcut") {
              window.dispatchEvent(
                new KeyboardEvent("keydown", { key: k.key, ctrlKey: k.ctrl, metaKey: k.meta, altKey: k.alt, shiftKey: k.shift, bubbles: true, cancelable: true }),
              );
            }
          },
          // The bridge (ADR-0024 §4): a render per frame, every request checked in Rust. On
          // Windows the artifact webview relays with the ticket itself.
          // The ticket is for exactly the content shown: a copy from before a removal is
          // refused ("stale"), and the pane fetches the artifact again instead of running it.
          bridge: async (a, v) => {
            let ticket;
            try {
              ticket = await latest.current.api.artifactRenderOpen(a.id, v.n, await sha256Hex(v.content), usesArtifactWebview);
            } catch (e) {
              if ((e as { code?: unknown } | null)?.code === "stale") latest.current.onStale(a.id);
              throw e;
            }
            return {
              ticket,
              call: async (method, params) => {
                const r = await callUntilAnswered(
                  () => latest.current.api.artifactBridgeCall(ticket.render, ticket.token, method, params),
                  () => new Promise<void>((resolve) => answered.current.add(resolve)),
                  () => answerCount.current,
                  () => canPrompt.current && answered.current.size < MAX_HELD_CALLS,
                );
                return "Ok" in r ? { ok: true, value: r.Ok } : { ok: false, error: r.Err };
              },
              close: () => {
                wake(); // calls held for this render ask once more and end ("ended")
                void latest.current.api.artifactRenderClose(ticket.render, ticket.token, usesArtifactWebview).catch(() => {});
              },
            };
          },
          // Windows: the frame is in a separate webview (ADR-0012).
          ...(usesArtifactWebview && { createFrame: (container, opts) => new ArtifactWebviewFrame(m, container, opts) }),
        });
        viewRef.current = view;
        setLoadError(null);
        setViewReady((n) => n + 1);
      })
      .catch((e: unknown) => {
        console.error("artifact renderer failed to load", e);
        sandbox = null;
        if (!dead) setLoadError("The artifact viewer couldn't load.");
      });
    return () => {
      dead = true;
      view?.destroy();
      viewRef.current = null;
    };
  }, [hasDetail]);

  // Network permission is for the version the user saw: a newer version the model wrote
  // starts with the network off again (the toggle asks again).
  const seen = useRef<Map<Id, number>>(new Map());
  useEffect(() => {
    const d = p.detail;
    if (d === null) return;
    const last = d.versions.at(-1);
    const before = seen.current.get(d.id);
    if (last !== undefined && before !== undefined && last.n > before && last.author === "model") {
      network.current.delete(d.id);
    }
    if (last !== undefined) seen.current.set(d.id, last.n);
  }, [p.detail]);

  useEffect(() => {
    if (viewRef.current !== null && p.detail !== null) {
      void viewRef.current.setArtifact(p.detail as SandboxArtifact);
    }
  }, [p.detail, viewReady]);

  return (
    <aside
      className="artifacts"
      aria-label="Artifacts"
      data-testid="artifact-pane"
      onKeyDown={(e) => {
        if (e.key === "Escape") p.onClose();
      }}
    >
      {/* Shown only where the pane is an overlay over the chat (under 1024 px, design system §3). */}
      <Button
        size="sm"
        variant="ghost"
        className="artifacts-back"
        icon={<ArrowLeft {...ICON} aria-hidden="true" />}
        onClick={p.onClose}
      >
        Back to chat
      </Button>
      {p.notice ? (
        <div className="artifacts-notice" data-testid="artifacts-notice">
          <InlineMessage tone="info">{p.notice}</InlineMessage>
        </div>
      ) : null}
      {stopped !== null && (
        <div className="artifacts-notice" data-testid="artifacts-repair-stopped">
          <InlineMessage tone="warning">Stopped fixing this automatically. {stopped} Use “Ask to fix” to try again.</InlineMessage>
        </div>
      )}
      {p.artifacts.length === 0 ? (
        <div className="dn-empty">
          <Sparkles {...ICON} aria-hidden="true" />
          <h2>No artifact open</h2>
          <p>Documents, code and small apps the model makes will open here.</p>
        </div>
      ) : (
        <div className="artifact-pane-body">
          {p.artifacts.length > 1 && (
            <nav className="artifact-list" aria-label="Artifacts in this chat">
              {p.artifacts.map((a) => (
                <button
                  key={a.id}
                  type="button"
                  className={`artifact-tab${a.id === p.detail?.id ? " selected" : ""}`}
                  aria-current={a.id === p.detail?.id ? "true" : undefined}
                  onClick={() => p.onOpen(a.id)}
                  data-testid="artifact-tab"
                >
                  <TypeIcon type={a.artifact_type} />
                  <span>{a.title}</span>
                </button>
              ))}
            </nav>
          )}
          {loadError !== null && <InlineMessage tone="error">{loadError}</InlineMessage>}
          <div
            ref={hostRef}
            className={`artifact-host${usesArtifactWebview ? " artifact-host--webview" : ""}`}
            hidden={!hasDetail}
            data-testid="artifact-host"
          />
          {viewRef.current !== null && p.detail !== null && shown?.id === p.detail.id && (
            <ArtifactPermissions
              key={p.detail.id}
              api={p.api}
              conversationId={p.detail.conversation_id}
              artifactId={p.detail.id}
              title={p.detail.title}
              asks={shown.asks}
              version={shown.n}
              newest={p.detail.versions.at(-1)?.n === shown.n}
              barSlot={viewRef.current.barSlot}
              noticeSlot={viewRef.current.noticeSlot}
              modelLine={p.modelLine}
              notNow={notNow.has(p.detail.id)}
              onNotNow={() => {
                const id = p.detail?.id;
                if (id !== undefined) setNotNow((s) => new Set(s).add(id));
              }}
              onAnswered={wake}
              onAnswerable={onAnswerable}
              onReload={() => void viewRef.current?.reload()}
            />
          )}
        </div>
      )}
    </aside>
  );
}

/** Artifact card in a message (design standard §4): title, type icon, version, "Open". */
export function ArtifactCard({
  title,
  type,
  version,
  onOpen,
}: {
  title: string;
  type: ArtifactType;
  version: number;
  onOpen: () => void;
}) {
  return (
    <div className="artifact-card" data-testid="artifact-card">
      <span className="artifact-card-icon">
        <TypeIcon type={type} />
      </span>
      <span className="artifact-card-text">
        <span className="artifact-card-title">{title}</span>
        <span className="artifact-card-meta">
          {typeLabel(type)} · v{version}
        </span>
      </span>
      <Button size="sm" onClick={onOpen} data-testid="artifact-card-open" data-tour="open-artifact" aria-label={`Open ${title}`}>
        Open
      </Button>
    </div>
  );
}
