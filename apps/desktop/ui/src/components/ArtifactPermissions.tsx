// What an artifact may do beyond showing itself, and the person's answer for each item
// (ADR-0024 §4; Design System "ArtifactPermissions"). Drawn by the app in
// the artifact pane, outside the frame: the artifact can't reach it, and no line's text comes
// from the artifact. Items: storage, and the person's model (with its daily budget).

import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { Api } from "../ipc/commands";
import { errorMessage, type ArtifactCapability, type ArtifactPermissionsView, type ArtifactSite, type Id } from "../ipc/types";
import { BlockedNotice, SitesPanel } from "./ArtifactSites";
import { ConfirmDialog } from "./ConfirmDialog";
import type { PermissionSummary } from "./ArtifactMenu";
import { Dialog } from "./Dialog";
import { Button, InlineMessage } from "./primitives";
import { useToast } from "./toast";

/** How long "Turn off" can be undone. */
export const UNDO_MS = 10_000;

/** One item, in the person's words. */
interface ItemText {
  ask: string;
  detail: string;
  name: string;
  without: string;
}

const num = (n: number) => n.toLocaleString("en-US");

/** The model line names the model and the daily limits; a cloud model also says where the text goes. */
function itemText(c: ArtifactCapability, perms: ArtifactPermissionsView, line: ModelLine | null): ItemText {
  if (c === "model") {
    const limits = `up to ${num(perms.model_max_calls)} calls or ${num(perms.model_max_tokens)} tokens a day`;
    return {
      ask: `Ask your model questions: ${line === null ? "the Chat model you choose" : line.name}, ${limits}.`,
      detail: line?.provider != null ? `The text it sends goes to ${line.provider}.` : "",
      name: "Ask your model",
      without: "This artifact can't ask your model questions.",
    };
  }
  if (c === "network") {
    return {
      ask: "Send and receive data with sites you choose.",
      detail: "It reaches only the sites you add to its list, one by one.",
      name: "Reach sites",
      without: "This artifact can't send data anywhere.",
    };
  }
  if (c === "files.open") {
    return {
      ask: "Open a file you pick.",
      detail: "You choose the file each time; it can be up to 20 MB.",
      name: "Open files",
      without: "This artifact can't open files.",
    };
  }
  if (c === "files.save") {
    return {
      ask: "Save a file where you choose.",
      detail: "You see its name and size first, and pick the place each time.",
      name: "Save files",
      without: "This artifact can't save files.",
    };
  }
  return {
    ask: "Remember things on this computer",
    detail: "Up to 5 MB, only for this artifact.",
    name: "Remember things",
    without: "This artifact can't remember things.",
  };
}

/** The model the artifact's questions would go to, as the pane names it. */
export interface ModelLine {
  name: string;
  /** The provider's name for a model that isn't on this computer. */
  provider: string | null;
}

const KB = 1024;
const MB = 1024 * 1024;

/** "1.2 MB", "340 KB", "12 bytes", in the units the store's limit is set in (5 MB = 5 × 1024²). */
export function formatBytes(n: number): string {
  if (n < KB) return `${n} ${n === 1 ? "byte" : "bytes"}`;
  if (n < 100 * KB) return `${Math.round(n / KB)} KB`;
  const mb = n / MB;
  return `${mb >= 10 ? Math.round(mb) : Math.round(mb * 10) / 10} MB`;
}

function storageLine(p: ArtifactPermissionsView): string {
  const used = formatBytes(p.storage_used);
  const max = formatBytes(p.storage_max);
  return p.storage_used >= p.storage_max ? `Full: ${max} of ${max}.` : `${used} of ${max} on this computer.`;
}

/** The menu's short name of an item: "Storage allowed", "Model allowed". */
const SHORT: Record<ArtifactCapability, string> = {
  storage: "Storage",
  model: "Model",
  "files.open": "Open files",
  "files.save": "Save files",
  network: "Network",
};

/** Answers waiting (new asks, and paused grants on the newest version) and what is allowed. */
export function summarise(p: ArtifactPermissionsView, asks: ArtifactCapability[], newest: boolean): PermissionSummary {
  const grant = (c: ArtifactCapability) => p.grants.find((g) => g.capability === c);
  const unanswered = asks.filter((c) => grant(c) === undefined).length;
  const paused = newest ? p.grants.filter((g) => g.paused).length : 0;
  const allowed = asks.filter((c) => grant(c)?.allowed === true && grant(c)?.paused !== true).map((c) => SHORT[c]);
  return { waiting: unanswered + paused, allowed };
}

/** What the Permissions… dialog says about an allowed item. */
function rowLine(c: ArtifactCapability, p: ArtifactPermissionsView): string {
  if (c === "model") {
    const calls = `${num(p.model_calls)} ${p.model_calls === 1 ? "call" : "calls"}`;
    return `Today: ${calls} · about ${num(p.model_tokens)} tokens of ${num(p.model_max_tokens)}.`;
  }
  if (c === "network") return "Only the sites on its list.";
  if (c === "files.open") return "You pick each file it opens.";
  if (c === "files.save") return "You see the name and size, and pick where each file goes.";
  return storageLine(p);
}

export interface ArtifactPermissionsProps {
  api: Pick<
    Api,
    | "artifactPermissions"
    | "artifactSetGrant"
    | "artifactClearStorage"
    | "artifactResolvePaused"
    | "artifactSites"
    | "artifactAddSite"
    | "artifactRemoveSite"
    | "artifactBlockedSites"
  >;
  conversationId: Id;
  artifactId: Id;
  title: string;
  /** Names a model ref for the model line; `null` when the Chat model isn't known. */
  modelLine: (ref: string | null) => ModelLine | null;
  /** What the version on screen asks for (its `capabilities`, from the model's tool call). */
  asks: ArtifactCapability[];
  /** The version on screen: "Keep its permissions?" answers for it, and the host refuses if a newer one exists. */
  version: number;
  /** The version on screen is the newest: an older one never offers Keep (the host would refuse it). */
  newest: boolean;
  /** The view's host-drawn part under the bar (the notices). */
  noticeSlot: HTMLElement;
  /** A value that changes while this is mounted opens the Permissions… dialog (from the artifact's "…" menu); the value at mount opens nothing. */
  openRequest: number;
  /** The "…" menu's button, where focus goes back when the dialog was opened from the menu. */
  menuTrigger: RefObject<HTMLButtonElement | null>;
  /** What the menu's Permissions… entry says; `null` when there is nothing to show. */
  onSummary: (s: PermissionSummary | null) => void;
  /** "Not now" was pressed for this artifact (kept by the pane for this session). */
  notNow: boolean;
  onNotNow: () => void;
  /** Show the artifact again, so it starts with what was allowed or turned off. */
  onReload: () => void;
  /** An answer was saved: a call the artifact made while the prompt was open can go on. */
  onAnswered: () => void;
  /** Whether a notice the person can answer is on screen (the ask, or "Keep its permissions?"). */
  onAnswerable: (open: boolean) => void;
}

export function ArtifactPermissions(p: ArtifactPermissionsProps) {
  const toast = useToast();
  const [perms, setPerms] = useState<ArtifactPermissionsView | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const [announce, setAnnounce] = useState("");
  const foldOpener = useRef<HTMLButtonElement>(null);
  const [returnTo, setReturnTo] = useState<RefObject<HTMLButtonElement | null>>(p.menuTrigger);
  const { api, conversationId, artifactId, openRequest, menuTrigger, onSummary, onAnswered } = p;
  // Sites (Amendment E): the list, what the page asked for that isn't on it, and the second step.
  const [sites, setSites] = useState<ArtifactSite[]>([]);
  const [blocked, setBlocked] = useState<string[]>([]);
  const [kept, setKept] = useState<ReadonlySet<string>>(new Set());
  const [pending, setPending] = useState<string | null>(null);
  const [siteError, setSiteError] = useState<string | null>(null);


  const refresh = useCallback(async () => {
    try {
      setPerms(await api.artifactPermissions(conversationId, artifactId));
      onAnswered();
    } catch (e) {
      setPerms(null);
      toast({ tone: "error", title: errorMessage(e) });
    }
  }, [api, conversationId, artifactId, toast, onAnswered]);

  const answerable =
    perms !== null &&
    !perms.incognito &&
    p.asks.length > 0 &&
    ((!p.notNow && p.asks.some((c) => !perms.grants.some((g) => g.capability === c))) ||
      (p.newest && perms.grants.some((g) => g.paused)));
  const { onAnswerable } = p;
  useEffect(() => {
    onAnswerable(answerable);
    return () => onAnswerable(false);
  }, [answerable, onAnswerable]);

  const asksAnything = p.asks.length > 0;
  // Read again when the shown version changes: a model's new version pauses grants, and the
  // notice that asks to keep them has to appear without reopening the artifact.
  const { version } = p;
  useEffect(() => {
    setPerms(null);
    setSaveFailed(false);
    if (asksAnything) void refresh();
  }, [refresh, asksAnything, version]);

  const netOn = perms?.grants.some((g) => g.capability === "network" && g.allowed && !g.paused) === true;
  const asksNetwork = p.asks.includes("network");
  const loadSites = useCallback(async () => {
    try {
      setSites(await api.artifactSites(conversationId, artifactId));
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  }, [api, conversationId, artifactId, toast]);
  useEffect(() => {
    if (asksNetwork && perms !== null) void loadSites();
  }, [asksNetwork, perms, loadSites]);
  // The host keeps what the page asked for in memory; the pane reads it while sites are on.
  useEffect(() => {
    setBlocked([]);
    setKept(new Set());
    if (!netOn) return;
    let live = true;
    const read = () =>
      void api
        .artifactBlockedSites(artifactId)
        .then((h) => live && setBlocked(h))
        .catch(() => undefined);
    read();
    const t = window.setInterval(read, 2000);
    return () => {
      live = false;
      window.clearInterval(t);
    };
  }, [api, artifactId, netOn, version]);

  // The "…" menu asked for the dialog. Only a value that changed while this artifact is shown
  // opens it: the counter outlives a switch to another artifact, which mounts this again.
  const handledRequest = useRef(openRequest);
  useEffect(() => {
    if (openRequest === handledRequest.current) return;
    handledRequest.current = openRequest;
    setReturnTo(menuTrigger);
    setDialog(true);
  }, [openRequest, menuTrigger]);

  const visible = perms !== null && !perms.incognito && p.asks.length > 0;
  // What the menu entry says: unanswered asks plus a changed version's paused grants are
  // waiting; otherwise what is allowed.
  const summaryKey = !visible
    ? ""
    : JSON.stringify(summarise(perms, p.asks, p.newest));
  useEffect(() => {
    onSummary(summaryKey === "" ? null : (JSON.parse(summaryKey) as PermissionSummary));
  }, [summaryKey, onSummary]);
  useEffect(() => () => onSummary(null), [onSummary]);

  if (!visible) return null;

  const text = (c: ArtifactCapability) => itemText(c, perms, p.modelLine(perms.model));
  const grant = (c: ArtifactCapability) => perms.grants.find((g) => g.capability === c);
  const unanswered = p.asks.filter((c) => grant(c) === undefined);
  const paused = perms.grants.filter((g) => g.paused).map((g) => g.capability);

  const answer = async (c: ArtifactCapability, allowed: boolean) => {
    setBusy(true);
    try {
      await api.artifactSetGrant(conversationId, artifactId, c, allowed);
      setSaveFailed(false);
      setAnnounce(`${allowed ? "Allowed" : "Not allowed"}: ${text(c).name}`);
      // Show the page again first: a call held for the old render must end with it, not run.
      if (allowed) p.onReload();
      await refresh();
      if (allowed) toast({ tone: "success", title: "Allowed for this artifact." });
    } catch {
      setSaveFailed(true);
    } finally {
      setBusy(false);
    }
  };

  const turnOff = async (c: ArtifactCapability) => {
    try {
      await api.artifactSetGrant(conversationId, artifactId, c, false);
      await refresh();
      p.onReload();
      // Closed, so the Undo in the toast can be reached (a modal dialog hides the rest).
      setDialog(false);
      toast({
        tone: "info",
        title: `Turned off “${text(c).name}” for this artifact.`,
        duration: UNDO_MS,
        action: {
          label: "Undo",
          onAction: () => {
            void api
              .artifactSetGrant(conversationId, artifactId, c, true)
              .then(async () => {
                await refresh();
                p.onReload();
              })
              .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
          },
        },
      });
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  // "Keep its permissions?": exactly what the model's version paused, nothing new.
  const resolvePaused = async (keep: boolean) => {
    setBusy(true);
    try {
      await api.artifactResolvePaused(conversationId, artifactId, p.version, keep);
      setSaveFailed(false);
      setAnnounce(keep ? "Permissions kept." : "Permissions turned off.");
      p.onReload();
      await refresh();
    } catch (e) {
      await refresh();
      toast({ tone: "error", title: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const allowFromDialog = async (c: ArtifactCapability) => {
    try {
      await api.artifactSetGrant(conversationId, artifactId, c, true);
      p.onReload();
      await refresh();
      toast({ tone: "success", title: "Allowed for this artifact." });
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  const clear = async () => {
    setBusy(true);
    try {
      await api.artifactClearStorage(conversationId, artifactId);
      setConfirmClear(false);
      await refresh();
      // The open render can't use storage after a clear: show it again.
      p.onReload();
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const addSite = async (typed: string) => {
    setBusy(true);
    try {
      const a = await api.artifactAddSite(conversationId, artifactId, typed, true);
      setSiteError(null);
      setPending(null);
      await loadSites();
      toast({ tone: "success", title: `Allowed ${a.host} for this artifact.` });
      p.onReload();
    } catch (e) {
      setPending(null);
      setSiteError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const removeSite = async (host: string) => {
    try {
      await api.artifactRemoveSite(conversationId, artifactId, host);
      await loadSites();
      p.onReload();
      setDialog(false);
      toast({
        tone: "info",
        title: `Removed ${host}.`,
        duration: UNDO_MS,
        action: {
          label: "Undo",
          onAction: () => {
            void api
              .artifactAddSite(conversationId, artifactId, host, true)
              .then(async () => {
                await loadSites();
                p.onReload();
              })
              .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
          },
        },
      });
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  const unkept = blocked.filter((h) => !kept.has(h) && !sites.some((s) => s.host === h));
  const blockedNotice =
    !netOn || unkept.length === 0 ? null : (
      <BlockedNotice
        hosts={unkept}
        onAdd={(h) => setPending(h)}
        onKeep={() => setKept((k) => new Set([...k, ...blocked]))}
        onReview={() => setDialog(true)}
      />
    );

  // An older version can't be kept (the host refuses it): say where to do it, with no button.
  const olderPausedNotice =
    paused.length === 0 || p.newest ? null : (
      <div className="ap-notice" role="region" aria-label="Permissions are paused" data-testid="artifact-permissions-older">
        <p className="ap-title">Permissions are paused. Open the newest version to keep or turn them off.</p>
      </div>
    );

  const pausedNotice =
    paused.length === 0 || !p.newest ? null : (
      <div className="ap-notice" role="region" aria-label="This artifact changed" data-testid="artifact-permissions-changed">
        <p className="ap-title">This artifact changed. Keep its permissions?</p>
        <ul className="ap-lines">
          {paused.map((c) => (
            <li key={c} className="ap-line">
              <span>
                {text(c).ask}
                {text(c).detail !== "" && <span className="ap-sub">{text(c).detail}</span>}
              </span>
            </li>
          ))}
        </ul>
        <div className="ap-actions">
          <Button size="sm" disabled={busy} onClick={() => void resolvePaused(false)}>
            Turn them off
          </Button>
          <Button variant="primary" size="sm" disabled={busy} data-testid="artifact-permissions-keep" onClick={() => void resolvePaused(true)}>
            Keep
          </Button>
        </div>
      </div>
    );

  const notice =
    unanswered.length === 0 ? null : p.notNow ? (
      <div className="ap-fold" data-testid="artifact-permissions-folded">
        <span>{text(unanswered[0]!).without}</span>
        <button
          ref={foldOpener}
          type="button"
          className="ap-link"
          onClick={() => {
            setReturnTo(foldOpener);
            setDialog(true);
          }}
        >
          Permissions…
        </button>
      </div>
    ) : (
      <div className="ap-notice" role="region" aria-label="What this artifact asks for" data-testid="artifact-permissions-ask">
        {saveFailed && <InlineMessage tone="error">Couldn&apos;t save your answer. Nothing was allowed.</InlineMessage>}
        <p className="ap-title">This artifact asks to:</p>
        <ul className="ap-lines">
          {unanswered.map((c) => (
            <li key={c} className="ap-line" role="group" aria-label={`${text(c).ask} ${text(c).detail}`.trim()}>
              <span>
                {text(c).ask}
                {text(c).detail !== "" && <span className="ap-sub">{text(c).detail}</span>}
              </span>
              <span className="ap-actions">
                <Button size="sm" disabled={busy} aria-label={`Don't allow: ${text(c).name}`} onClick={() => void answer(c, false)}>
                  Don&apos;t allow
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  disabled={busy}
                  aria-label={`Allow: ${text(c).name}`}
                  data-testid={`artifact-permission-allow-${c}`}
                  onClick={() => void answer(c, true)}
                >
                  Allow
                </Button>
              </span>
            </li>
          ))}
        </ul>
        <div className="ap-actions">
          <button type="button" className="ap-link" onClick={p.onNotNow}>
            Not now
          </button>
        </div>
      </div>
    );

  return (
    <>
      {olderPausedNotice !== null && createPortal(olderPausedNotice, p.noticeSlot)}
      {pausedNotice !== null && createPortal(pausedNotice, p.noticeSlot)}
      {pausedNotice === null && notice !== null && createPortal(notice, p.noticeSlot)}
      {pausedNotice === null && notice === null && blockedNotice !== null && createPortal(blockedNotice, p.noticeSlot)}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
      <Dialog
        open={dialog}
        onOpenChange={setDialog}
        title={`Permissions for “${p.title}”`}
        size="medium"
        returnFocusTo={returnTo}
        testId="artifact-permissions-dialog"
      >
        <div className="ap-table">
          {p.asks.map((c) => {
            const allowed = grant(c)?.allowed === true && grant(c)?.paused !== true;
            return (
              <div key={c} className="ap-row">
                <div className="ap-row-main">
                  <strong>{text(c).name}</strong>
                  <span className="dn-help">{allowed ? rowLine(c, perms) : grant(c)?.paused === true ? (p.newest ? "Paused until you keep its permissions." : "Paused. Open the newest version to keep or turn them off.") : "Not allowed."}</span>
                </div>
                <div className="ap-actions">
                  {allowed ? (
                    <>
                      <Button size="sm" onClick={() => void turnOff(c)}>
                        Turn off
                      </Button>
                      {c === "storage" && (
                        <Button size="sm" onClick={() => setConfirmClear(true)}>
                          Clear storage
                        </Button>
                      )}
                    </>
                  ) : (
                    <Button size="sm" onClick={() => void allowFromDialog(c)}>
                      Allow
                    </Button>
                  )}
                </div>
              </div>
            );
          })}
          {asksNetwork && (
            <SitesPanel
              sites={sites}
              active={netOn}
              paused={perms.grants.some((g) => g.capability === "network" && g.paused)}
              blocked={blocked}
              error={siteError}
              onEdit={() => setSiteError(null)}
              onAsk={(typed) => (typed === "" ? setSiteError("Type a site name, such as api.example.com.") : setPending(typed))}
              onAskBlocked={(h) => setPending(h)}
              onRemove={(h) => void removeSite(h)}
            />
          )}
          <div className="dn-dialog-actions">
            <Button onClick={() => setDialog(false)}>Close</Button>
          </div>
        </div>
      </Dialog>
      <ConfirmDialog
        open={pending !== null}
        onOpenChange={(o) => !o && setPending(null)}
        title={`Allow ${pending ?? ""}?`}
        confirmLabel={`Allow ${pending ?? ""}`}
        cancelLabel="Keep it off"
        busy={busy}
        onConfirm={() => pending !== null && void addSite(pending)}
      >
        <p className="dn-help">
          {pending} will receive what this artifact sends, which can include what you type into it. Almend only lets it reach that
          site, and never your computer or your network.
        </p>
      </ConfirmDialog>
      <ConfirmDialog
        open={confirmClear}
        onOpenChange={setConfirmClear}
        title="Clear what this artifact stored?"
        confirmLabel="Clear"
        cancelLabel="Keep"
        busy={busy}
        onConfirm={() => void clear()}
      >
        <p className="dn-help">{formatBytes(perms.storage_used)}. This can&apos;t be undone.</p>
      </ConfirmDialog>
    </>
  );
}
