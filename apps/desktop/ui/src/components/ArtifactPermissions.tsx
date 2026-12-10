// What an artifact may do beyond showing itself, and the person's answer for each item
// (ADR-0024 §4; Design System "ArtifactPermissions", approved 2026-12-01). Drawn by the app in
// the artifact pane, outside the frame: the artifact can't reach it, and no line's text comes
// from the artifact. The first release has one item, storage.

import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Api } from "../ipc/commands";
import { errorMessage, type ArtifactCapability, type ArtifactPermissionsView, type Id } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { Dialog } from "./Dialog";
import { Button, InlineMessage } from "./primitives";
import { useToast } from "./toast";

/** How long "Turn off" can be undone. */
export const UNDO_MS = 10_000;

/** One item, in the person's words. */
const ITEM: Record<ArtifactCapability, { ask: string; detail: string; name: string; without: string }> = {
  storage: {
    ask: "Remember things on this computer",
    detail: "Up to 5 MB, only for this artifact.",
    name: "Remember things",
    without: "This artifact can't remember things.",
  },
};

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

export interface ArtifactPermissionsProps {
  api: Pick<Api, "artifactPermissions" | "artifactSetGrant" | "artifactClearStorage">;
  conversationId: Id;
  artifactId: Id;
  title: string;
  /** What the version on screen asks for (its `capabilities`, from the model's tool call). */
  asks: ArtifactCapability[];
  /** The view's host-drawn parts: in the bar, and under it. */
  barSlot: HTMLElement;
  noticeSlot: HTMLElement;
  /** "Not now" was pressed for this artifact (kept by the pane for this session). */
  notNow: boolean;
  onNotNow: () => void;
  /** Show the artifact again, so it starts with what was allowed or turned off. */
  onReload: () => void;
}

export function ArtifactPermissions(p: ArtifactPermissionsProps) {
  const toast = useToast();
  const [perms, setPerms] = useState<ArtifactPermissionsView | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const [announce, setAnnounce] = useState("");
  const opener = useRef<HTMLButtonElement>(null);
  const { api, conversationId, artifactId } = p;

  const refresh = useCallback(async () => {
    try {
      setPerms(await api.artifactPermissions(conversationId, artifactId));
    } catch (e) {
      setPerms(null);
      toast({ tone: "error", title: errorMessage(e) });
    }
  }, [api, conversationId, artifactId, toast]);

  const asksAnything = p.asks.length > 0;
  useEffect(() => {
    setPerms(null);
    setSaveFailed(false);
    if (asksAnything) void refresh();
  }, [refresh, asksAnything]);

  if (perms === null || perms.incognito || p.asks.length === 0) return null;

  const grant = (c: ArtifactCapability) => perms.grants.find((g) => g.capability === c);
  const unanswered = p.asks.filter((c) => grant(c) === undefined);

  const answer = async (c: ArtifactCapability, allowed: boolean) => {
    setBusy(true);
    try {
      await api.artifactSetGrant(conversationId, artifactId, c, allowed);
      setSaveFailed(false);
      setAnnounce(`${allowed ? "Allowed" : "Not allowed"}: ${ITEM[c].name}`);
      await refresh();
      if (allowed) {
        toast({ tone: "success", title: "Allowed for this artifact." });
        p.onReload();
      }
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
        title: `Turned off “${ITEM[c].name}” for this artifact.`,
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

  const allowFromDialog = async (c: ArtifactCapability) => {
    try {
      await api.artifactSetGrant(conversationId, artifactId, c, true);
      await refresh();
      toast({ tone: "success", title: "Allowed for this artifact." });
      p.onReload();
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

  const openDialog = (
    <Button ref={opener} variant="ghost" size="sm" onClick={() => setDialog(true)} data-testid="artifact-permissions-open">
      Permissions…
    </Button>
  );

  const notice =
    unanswered.length === 0 ? null : p.notNow ? (
      <div className="ap-fold" data-testid="artifact-permissions-folded">
        <span>{ITEM[unanswered[0]!].without}</span>
        <button type="button" className="ap-link" onClick={() => setDialog(true)}>
          Permissions…
        </button>
      </div>
    ) : (
      <div className="ap-notice" role="region" aria-label="What this artifact asks for" data-testid="artifact-permissions-ask">
        {saveFailed && <InlineMessage tone="error">Couldn&apos;t save your answer. Nothing was allowed.</InlineMessage>}
        <p className="ap-title">This artifact asks to:</p>
        <ul className="ap-lines">
          {unanswered.map((c) => (
            <li key={c} className="ap-line" role="group" aria-label={`${ITEM[c].ask}. ${ITEM[c].detail}`}>
              <span>
                {ITEM[c].ask}
                <span className="ap-sub">{ITEM[c].detail}</span>
              </span>
              <span className="ap-actions">
                <Button size="sm" disabled={busy} aria-label={`Don't allow: ${ITEM[c].name}`} onClick={() => void answer(c, false)}>
                  Don&apos;t allow
                </Button>
                <Button
                  variant="primary"
                  size="sm"
                  disabled={busy}
                  aria-label={`Allow: ${ITEM[c].name}`}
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
      {createPortal(openDialog, p.barSlot)}
      {notice !== null && createPortal(notice, p.noticeSlot)}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
      <Dialog
        open={dialog}
        onOpenChange={setDialog}
        title={`Permissions for “${p.title}”`}
        size="medium"
        returnFocusTo={opener}
        testId="artifact-permissions-dialog"
      >
        <div className="ap-table">
          {p.asks.map((c) => {
            const allowed = grant(c)?.allowed === true;
            return (
              <div key={c} className="ap-row">
                <div className="ap-row-main">
                  <strong>{ITEM[c].name}</strong>
                  <span className="dn-help">{allowed ? storageLine(perms) : "Not allowed."}</span>
                </div>
                <div className="ap-actions">
                  {allowed ? (
                    <>
                      <Button size="sm" onClick={() => void turnOff(c)}>
                        Turn off
                      </Button>
                      <Button size="sm" onClick={() => setConfirmClear(true)}>
                        Clear storage
                      </Button>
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
          <div className="dn-dialog-actions">
            <Button onClick={() => setDialog(false)}>Close</Button>
          </div>
        </div>
      </Dialog>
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
