// Right-hand artifact pane (ADR-0004, T-ART-06; design standard §4). The renderer and its
// chrome (the one-row bar, the older-version banner, error bar + Ask to fix, network notice) come
// from ui/artifact-sandbox; this component lists the chat's artifacts, mounts that view and draws
// the bar's "…" menu (Design System ArtifactHeader).
// The sandbox package is loaded only when an artifact is shown (its renderers are large).

import { ArrowLeft, ChevronDown, FileCode, FileText, Image, LayoutTemplate, Network, Presentation, Sparkles, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactElement } from "react";
import { createPortal } from "react-dom";
import type { ArtifactView as SandboxView, Artifact as SandboxArtifact, FixRequest, KeyPress } from "@dn-artifacts";
import { ArtifactWebviewFrame } from "../artifactWebview";
import { autoRepairs, liveVersions } from "../autoRepair";
import type { Api } from "../ipc/commands";
import { isMac, usesArtifactWebview } from "../platform";
import type { ArtifactCapability, ArtifactDetail, ArtifactSummary, ArtifactType, ArtifactVersionView, Id } from "../ipc/types";
import { ArtifactMenu, type PermissionSummary } from "./ArtifactMenu";
import { ArtifactPermissions, type ModelLine } from "./ArtifactPermissions";
import { DropdownMenu } from "./DropdownMenu";
import { Button, ICON, InlineMessage } from "./primitives";

/** Lower-case hex SHA-256 of `text` (UTF-8), as the bridge's `content_hash` makes it. */
export async function sha256Hex(text: string): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export interface ArtifactPaneProps {
  /** The app's IPC (the dev mock in a browser). */
  api: Api;
  /** Every artifact of the chat, oldest first. */
  artifacts: ArtifactSummary[];
  /** The ones that have a tab, in the order they were opened; the rest are in the "more" menu. */
  openTabs: Id[];
  /** The tab's × (also a middle click, ⌘/Ctrl+W on the tab): closes it; the last one closes the pane. */
  onCloseTab: (id: Id) => void;
  /** The artifact shown, with every version; `null` while none is open (or loading). */
  detail: ArtifactDetail | null;
  /** Frame shell on the artifact origin (see `artifactFrameUrl`). */
  frameUrl: string;
  onOpen: (id: Id) => void;
  /** Counts deliberate Opens (the card's Open, a tab) and names the artifact opened: each gives its page the keyboard. */
  focusRequest?: { n: number; id: Id | null };
  onRestore: (id: Id, n: number) => void;
  /** "Ask to fix": the prompt is sent as the user's next message. */
  onFix: (prompt: string) => void;
  /** One model turn without tools, for the app's own repair of a page; the answer's text, or null. */
  askRepair?: (id: Id, conversationId: Id, base: number, from: number, to: number, error: string, last: string | undefined) => Promise<string | null>;
  /** Saves a repair as a new version made from `base`; throws when the page has moved on. */
  saveRepair?: (id: Id, conversationId: Id, base: number, from: number, to: number, oldText: string, newText: string) => Promise<void>;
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

/** What the last test of an artifact's latest version said (ADR-0024 Amendment H). */
export type TestResult = { status: "passed" } | { status: "failed"; first: string };

/** Whether an artifact of this type has anything to run, so a test can say something about it. */
export function runsCode(t: ArtifactType): boolean {
  return t.kind === "html" || t.kind === "react" || t.kind === "svg" || t.kind === "mermaid";
}

/**
 * The line under an artifact's card, written by the app and never by the model: "Tested: runs
 * without errors.", "Not working yet: ‹first error›." or "Not tested." (no test of the latest
 * version, which is also what shows where the test tool is off). None for a type with nothing
 * to run.
 */
export function resultLine(t: ArtifactType, result?: TestResult): string | null {
  if (!runsCode(t)) return null;
  if (result?.status === "passed") return "Tested: runs without errors.";
  if (result?.status === "failed") return `Not working yet: ${result.first.replace(/\s+/g, " ").trim().replace(/[.!]+$/, "")}.`;
  return "Not tested.";
}

export function typeLabel(t: ArtifactType): string {
  switch (t.kind) {
    case "html":
      return "HTML";
    case "react":
      return "React";
    case "svg":
      return "Drawing (SVG)";
    case "mermaid":
      return "Diagram";
    case "markdown":
    case "doc":
      return "Document";
    case "slides":
      return "Slides";
    case "code":
      return t.language;
  }
}

/** Tabs shown in the strip; the rest are behind a "N more" menu. */
export const MAX_TABS = 4;

/**
 * The artifacts that get a tab: the open one and the newest others, up to {@link MAX_TABS}, in
 * their own order; `more` is the rest.
 */
export function splitTabs<T extends { id: string }>(all: T[], openId: string | undefined): { tabs: T[]; more: T[] } {
  if (all.length <= MAX_TABS) return { tabs: all, more: [] };
  const keep = new Set<string>();
  if (openId !== undefined) keep.add(openId);
  for (let i = all.length - 1; i >= 0 && keep.size < MAX_TABS; i--) keep.add(all[i]!.id);
  return { tabs: all.filter((a) => keep.has(a.id)), more: all.filter((a) => !keep.has(a.id)) };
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
            ? FileCode
            : type.kind === "slides"
              ? Presentation
              : LayoutTemplate;
  return <Icon {...ICON} aria-hidden="true" />;
}

/**
 * App shortcuts (App.tsx, design-system §7) that still work while the artifact has focus: new
 * chat, search, settings, sidebar. Artifact code can post a "key" report without any key being pressed,
 * so only shortcuts that just move around the app are passed on. Stop (⌘/Ctrl+.) and copy last
 * answer (⌘/Ctrl+Shift+C) are not: a forged report could cancel every answer or overwrite the
 * clipboard.
 */
export const FRAME_SHORTCUTS: ReadonlySet<string> = new Set(["n", "k", ",", "\\"]);

/**
 * The key events made from a frame's report, not from a key the person pressed. A shortcut that
 * toggles something only opens it for these: a frame can't close what the person is typing in.
 */
export const frameKeyEvents = new WeakSet<Event>();

/** Forwarded shortcuts closer together than this are dropped (a forged report can't loop one). */
export const FRAME_SHORTCUT_GAP_MS = 500;

/**
 * Previous and next version: ⌥⌘← and ⌥⌘→ on macOS, Ctrl+Alt+← and → elsewhere (ArtifactHeader).
 */
export function versionKey(k: KeyPress, mac = isMac): "prev" | "next" | null {
  const mods = mac ? k.meta && k.alt && !k.ctrl : k.ctrl && k.alt && !k.meta;
  if (!mods || k.shift) return null;
  return k.key === "ArrowLeft" ? "prev" : k.key === "ArrowRight" ? "next" : null;
}

type FrameKeyAction = "close" | "shortcut" | "prev" | "next";

/**
 * What a key pressed in the frame does: close the pane, run an app shortcut, show the previous or
 * next version, or nothing. A forged report can at most move between this artifact's own versions.
 */
export function frameKeyAction(k: KeyPress, mac = isMac): FrameKeyAction | null {
  if (k.key === "Escape" && !k.ctrl && !k.meta && !k.alt) return "close";
  const step = versionKey(k, mac);
  if (step !== null) return step;
  const mod = mac ? k.meta : k.ctrl;
  return mod && !k.alt && !k.shift && FRAME_SHORTCUTS.has(k.key.toLowerCase()) ? "shortcut" : null;
}

/** `frameKeyAction` with a rate limit on shortcuts and version steps (Escape only closes, so it isn't limited). */
export function frameKeyGate(now: () => number = () => Date.now()): (k: KeyPress, mac?: boolean) => FrameKeyAction | null {
  let last = Number.NEGATIVE_INFINITY;
  return (k, mac = isMac) => {
    const action = frameKeyAction(k, mac);
    if (action === null || action === "close") return action;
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

/**
 * Runs `wake` for a saved answer once the render the answer started is open (or failed to
 * open). Until then the old render is still the live one: its held call would ask again, run,
 * and take the artifact's one model request, so the new page would be told "busy" (#2004).
 */
export function wakeOnceOpen(opening: Promise<unknown>, wake: () => void): void {
  void opening.then(wake, wake);
}

/** The theme the app forces (`data-theme` on the root), or the system's (ADR-0010 Amendment A). */
export function appTheme(root: HTMLElement = document.documentElement): "system" | "light" | "dark" {
  const t = root.dataset["theme"];
  return t === "light" || t === "dark" ? t : "system";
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
  // The "…" menu: the permissions' summary, a request to open their dialog, and its button.
  const [permSummary, setPermSummary] = useState<PermissionSummary | null>(null);
  const [permRequest, setPermRequest] = useState(0);
  const menuTrigger = useRef<HTMLButtonElement | null>(null);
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
  // The newest render's open request, settled either way.
  const opening = useRef<Promise<unknown>>(Promise.resolve());
  const onAnswered = useCallback(() => wakeOnceOpen(opening.current, wake), [wake]);
  const onAnswerable = useCallback(
    (open: boolean) => {
      // An answerable notice is on screen. When it goes (Not now, a newer version), held calls
      // are let go: they ask again and are refused. After Keep or Allow the notice goes too,
      // and then they wait for the new render like any answer.
      canPrompt.current = open;
      if (!open) wakeOnceOpen(opening.current, wake);
    },
    [wake],
  );
  const [announce, setAnnounce] = useState("");
  const versionLabel = useRef<((v: ArtifactVersionView) => string) | null>(null);
  // The view keeps the callbacks it was built with; route them through a ref.
  const latest = useRef(p);
  latest.current = p;
  const hasDetail = p.detail !== null;
  const openList = p.openTabs.flatMap((id) => p.artifacts.find((a) => a.id === id) ?? []);
  const { tabs } = splitTabs(openList, p.detail?.id);
  // Everything without a tab: closed ones and, past MAX_TABS, open ones.
  const more = p.artifacts.filter((a) => !tabs.some((t) => t.id === a.id));
  const nav = useRef<HTMLElement>(null);
  // After a close, focus goes to the tab that is shown now, not to the page.
  const refocus = useRef(false);
  useEffect(() => {
    if (!refocus.current) return;
    refocus.current = false;
    nav.current?.querySelector<HTMLElement>('[aria-current="true"]')?.focus();
  });
  const closeTab = (id: Id) => {
    refocus.current = true;
    p.onCloseTab(id);
  };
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
    // A React page that does not build, with the line the error names: the app repairs only those
    // lines, with one model turn that has no tools, and saves only a page that builds. When that
    // fails there is no second way: the person has the error and "Ask to fix".
    const issue = req.issues[0];
    const where = issue?.detail ?? issue?.message ?? "";
    if (d.artifact_type.kind === "react" && cur.askRepair !== undefined && cur.saveRepair !== undefined && issue?.kind === "error" && /\(\d+:\d+\)/.test(where)) {
      const { askRepair, saveRepair } = cur;
      void loadSandbox().then((m) =>
        m
          .repairReact(req.version, req.content, where, {
            ask: (from, to, error, last) => askRepair(req.artifactId, d.conversation_id, req.version, from, to, error, last),
            save: (base, from, to, oldText, newText) => saveRepair(req.artifactId, d.conversation_id, base, from, to, oldText, newText),
            more: () => autoRepairs.spend(req.artifactId),
          })
          .then((o) => {
            if (!o.fixed) setStopped(`The repair did not work (${o.why}). The error is still: ${where.split("\n")[0]?.slice(0, 160) ?? ""}`);
          })
          .catch((e: unknown) => setStopped(`The repair was dropped: ${e instanceof Error ? e.message : typeof e === "object" && e !== null && "message" in e ? String((e as { message: unknown }).message) : String(e)}`)),
      );
      return;
    }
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
          theme: appTheme,
          onAllowNetwork: (id) => network.current.add(id),
          onKeys: () => setKeysHint(true),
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
            else if (action === "prev" || action === "next") step.current(action, "frame");
            else if (action === "shortcut") {
              const forwarded = new KeyboardEvent("keydown", { key: k.key, ctrlKey: k.ctrl, metaKey: k.meta, altKey: k.alt, shiftKey: k.shift, bubbles: true, cancelable: true });
              frameKeyEvents.add(forwarded);
              window.dispatchEvent(forwarded);
            }
          },
          // The bridge (ADR-0024 §4): a render per frame, every request checked in Rust. On
          // Windows the artifact webview relays with the ticket itself.
          // The ticket is for exactly the content shown: a copy from before a removal is
          // refused ("stale"), and the pane fetches the artifact again instead of running it.
          bridge: async (a, v) => {
            let ticket;
            const open = sha256Hex(v.content).then((hash) => latest.current.api.artifactRenderOpen(a.id, v.n, hash, usesArtifactWebview));
            opening.current = open;
            try {
              ticket = await open;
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
                // Calls held for this render ask once more and end ("ended"): wake them only
                // once the render is closed, or they would still find it live and run.
                void latest.current.api
                  .artifactRenderClose(ticket.render, ticket.token, usesArtifactWebview)
                  .catch(() => {})
                  .finally(wake);
              },
            };
          },
          // Windows: the frame is in a separate webview (ADR-0012).
          ...(usesArtifactWebview && { createFrame: (container, opts) => new ArtifactWebviewFrame(m, container, opts) }),
        });
        viewRef.current = view;
        versionLabel.current = m.versionLabel as (v: ArtifactVersionView) => string;
        setLoadError(null);
        setViewReady((n) => n + 1);
      })
      .catch((e: unknown) => {
        console.error("artifact renderer failed to load", e);
        sandbox = null;
        if (!dead) setLoadError("The artifact viewer couldn't load.");
      });
    // A change of the app's theme shows the artifact again, in a new frame: nothing is sent into a
    // running one.
    const themeWatch = new MutationObserver(() => void view?.reload());
    themeWatch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => {
      themeWatch.disconnect();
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
      void viewRef.current.setArtifact(p.detail as SandboxArtifact).then(() => {
        // After a deliberate Open, once that artifact's page is there.
        if (wantFocus.current !== null && wantFocus.current === latest.current.detail?.id) {
          wantFocus.current = null;
          viewRef.current?.focusContent();
        }
      });
    }
  }, [p.detail, viewReady]);

  // Each deliberate Open gives the content the keyboard; the first value is the pane's own start.
  const wantFocus = useRef<Id | null>(null);
  const seenFocusRequest = useRef(p.focusRequest?.n ?? 0);
  useEffect(() => {
    const n = p.focusRequest?.n ?? 0;
    if (n === seenFocusRequest.current) return;
    seenFocusRequest.current = n;
    const id = p.focusRequest?.id ?? null;
    // The artifact asked for may not be the one shown yet: wait for its page.
    if (id !== null && viewRef.current !== null && p.detail?.id === id) viewRef.current.focusContent();
    else wantFocus.current = id;
  }, [p.focusRequest, p.detail]);

  // A page that listens for keys only hears them once the frame has focus, which a click gives
  // it. Until focus leaves this page for the frame, say so; a new render asks again.
  const [keysHint, setKeysHint] = useState(false);
  // Another artifact is another page: its hint starts again from what its own frame says.
  useEffect(() => setKeysHint(false), [p.detail?.id]);
  useEffect(() => {
    if (!keysHint) return;
    const gone = () => setKeysHint(false);
    window.addEventListener("blur", gone);
    return () => window.removeEventListener("blur", gone);
  }, [keysHint]);

  /**
   * Shows version `n` (menu, shortcuts) and says so: "Showing v2 of 3". A step the frame
   * reported isn't announced: the artifact's code can send keys, and the live region speaks
   * only for what the person did here.
   */
  const showVersion = (n: number, from: "host" | "frame" = "host") => {
    const d = p.detail;
    if (d === null || viewRef.current === null) return;
    void viewRef.current.showVersion(n);
    if (from === "host") setAnnounce(`Showing v${n} of ${d.versions.at(-1)?.n ?? n}`);
  };
  const stepVersion = (dir: "prev" | "next", from: "host" | "frame" = "host") => {
    const d = p.detail;
    if (d === null || shown?.id !== d.id) return;
    // While a menu or dialog is open (the "…" menu, Permissions), the frame can't change the
    // version under it: a forged step could swap what Restore or a grant applies to.
    if (from === "frame" && overlayOpen()) return;
    const at = d.versions.findIndex((v) => v.n === shown.n);
    const to = d.versions[dir === "prev" ? at - 1 : at + 1];
    if (to !== undefined) showVersion(to.n, from);
  };
  // The frame's key reports come through the view's callbacks, built once.
  const step = useRef(stepVersion);
  step.current = stepVersion;
  const shownVersion =
    p.detail !== null && shown?.id === p.detail.id ? p.detail.versions.find((v) => v.n === shown.n) : undefined;
  const shownLabel = shownVersion !== undefined && versionLabel.current !== null ? versionLabel.current(shownVersion) : undefined;
  const madeBy = useCallback(
    (v: ArtifactVersionView) => (v.author !== "model" ? null : v.model === null ? "an AI model" : p.modelName(v.model)),
    [p],
  );

  return (
    <aside
      className="artifacts"
      aria-label="Artifacts"
      data-testid="artifact-pane"
      onKeyDown={(e) => {
        // Only keys pressed in the pane itself: a menu or dialog it opened is portalled out of
        // it, and its Esc closes that menu or dialog, not the pane (React bubbles portal events).
        if (!(e.target instanceof Node) || !e.currentTarget.contains(e.target)) return;
        if (e.key === "Escape") p.onClose();
        const dir = versionKey({ key: e.key, ctrl: e.ctrlKey, meta: e.metaKey, alt: e.altKey, shift: e.shiftKey });
        if (dir !== null) {
          e.preventDefault();
          stepVersion(dir);
        }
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
          {(tabs.length > 0 || more.length > 0) && (
            <nav ref={nav} className="artifact-list" aria-label="Artifacts in this chat">
              {tabs.map((a) => {
                const selected = a.id === p.detail?.id;
                return (
                  <div
                    key={a.id}
                    className={`artifact-tab-wrap${selected ? " selected" : ""}`}
                    onKeyDown={(e) => {
                      // ⌘W / Ctrl+W on a focused tab (or its ×) closes it.
                      // A held key doesn't close the next tab too.
                      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "w") {
                        e.preventDefault();
                        if (!e.repeat) closeTab(a.id);
                      }
                    }}
                    // A middle click closes it; its mouse-down would start scrolling on Windows.
                    onMouseDown={(e) => e.button === 1 && e.preventDefault()}
                    onAuxClick={(e) => {
                      if (e.button !== 1) return;
                      e.preventDefault();
                      closeTab(a.id);
                    }}
                  >
                    <button
                      type="button"
                      className="artifact-tab"
                      aria-current={selected ? "true" : undefined}
                      onClick={() => p.onOpen(a.id)}
                      data-testid="artifact-tab"
                    >
                      <TypeIcon type={a.artifact_type} />
                      <span>{a.title}</span>
                    </button>
                    <button
                      type="button"
                      className="dn-iconbtn dn-iconbtn-sm artifact-tab-close"
                      aria-label={`Close ${a.title}`}
                      onClick={() => closeTab(a.id)}
                      data-testid="artifact-tab-close"
                    >
                      <X {...ICON} aria-hidden="true" />
                    </button>
                  </div>
                );
              })}
              {more.length > 0 && (
                <DropdownMenu
                  label={`${more.length} more artifacts in this chat`}
                  trigger={<ChevronDown {...ICON} aria-hidden="true" />}
                  text={tabs.length === 0 ? "Open an artifact" : `${more.length} more`}
                  align="start"
                  testId="artifact-more"
                  entries={more
                    .slice()
                    .reverse()
                    .map((a) => ({
                      kind: "item" as const,
                      label: a.title,
                      icon: <TypeIcon type={a.artifact_type} />,
                      failure: "Couldn't open the artifact",
                      run: () => p.onOpen(a.id),
                    }))}
                />
              )}
            </nav>
          )}
          {loadError !== null && <InlineMessage tone="error">{loadError}</InlineMessage>}
          <div
            ref={hostRef}
            className="artifact-host artifact-host--fill"
            hidden={!hasDetail}
            data-testid="artifact-host"
            // The version shown, as the menu's Versions list names it (end-to-end tests read it).
            data-version-label={shownLabel}
          />
          {keysHint && hasDetail && (
            <p className="artifact-keys-hint" role="status" data-testid="artifact-keys-hint">
              Click the page to use the keyboard
            </p>
          )}
          {viewRef.current !== null &&
            p.detail !== null &&
            shown?.id === p.detail.id &&
            versionLabel.current !== null &&
            createPortal(
              <ArtifactMenu
                detail={p.detail}
                shown={shown.n}
                versionLabel={versionLabel.current}
                madeBy={madeBy}
                onShow={showVersion}
                onRestore={(n) => p.detail !== null && p.onRestore(p.detail.id, n)}
                permissions={permSummary}
                onOpenPermissions={() => setPermRequest((r) => r + 1)}
                triggerRef={menuTrigger}
              />,
              viewRef.current.barSlot,
            )}
          <div className="dn-visually-hidden" role="status" aria-live="polite" data-testid="artifact-version-announce">
            {announce}
          </div>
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
              noticeSlot={viewRef.current.noticeSlot}
              openRequest={permRequest}
              menuTrigger={menuTrigger}
              onSummary={setPermSummary}
              modelLine={p.modelLine}
              notNow={notNow.has(p.detail.id)}
              onNotNow={() => {
                const id = p.detail?.id;
                if (id !== undefined) setNotNow((s) => new Set(s).add(id));
              }}
              onAnswered={onAnswered}
              onAnswerable={onAnswerable}
              onReload={() => void viewRef.current?.reload()}
            />
          )}
        </div>
      )}
    </aside>
  );
}

/** A menu or dialog is open in the app (Radix marks both with their roles while open). */
function overlayOpen(): boolean {
  return document.querySelector('[role="menu"], [role="dialog"], [role="alertdialog"]') !== null;
}

/** Artifact card in a message (design standard §4): title, type icon, version, "Open". */
export function ArtifactCard({
  title,
  type,
  version,
  test,
  onOpen,
}: {
  title: string;
  type: ArtifactType;
  version: number;
  /** The last test of this version; none means it was not tested. */
  test?: TestResult | undefined;
  onOpen: () => void;
}) {
  const line = resultLine(type, test);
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
        {line !== null && (
          <span className="artifact-card-result" data-testid="artifact-card-result">
            {line}
          </span>
        )}
      </span>
      <Button size="sm" onClick={onOpen} data-testid="artifact-card-open" data-tour="open-artifact" aria-label={`Open ${title}`}>
        Open
      </Button>
    </div>
  );
}
