// Files in the chat (ADR-0047): a file the model made with `file_create` is drawn from that stored
// call as a small card: the type's icon, the file name, a version when there is more than one,
// and an icon-only Download button. The window never holds the file: Download asks the engine,
// which builds it again from the stored call and saves it where the person picks.

import { Download, FileX, LoaderCircle, Table2, TriangleAlert } from "lucide-react";
import { useRef, useState } from "react";
import type { DownloadResult, Id, StoredMessage } from "../ipc/types";
import { useT } from "../messages/useT";
import { ConfirmDialog } from "./ConfirmDialog";
import { ICON, IconButton } from "./primitives";
import { useToast } from "./toast";

/** The tool whose calls are files. */
export const FILE_CREATE = "file_create";

type Download = (conversationId: Id, messageId: Id, callId: string, confirmed: boolean) => Promise<DownloadResult>;
let download: Download | null = null;

/** Set once by the app with its IPC (the real one, or the browser mock). */
export function configureFiles(d: Download): void {
  download = d;
}

/** What the card needs of a call's arguments: the file's name and its extension. */
export function fileOf(args: unknown): { name: string } | null {
  if (typeof args !== "object" || args === null) return null;
  const a = args as { type?: unknown; name?: unknown };
  if (a.type !== "csv" || typeof a.name !== "string") return null;
  const stem = a.name.trim();
  return stem === "" ? null : { name: `${stem}.csv` };
}

export interface FileVersion {
  n: number;
  of: number;
}

/**
 * The version of each file call that worked, by call id: the same name (without case) in the
 * same chat is the next version. The first version shows none; later ones show `v2`, `v3`.
 */
export function fileVersions(
  messages: readonly Pick<StoredMessage, "tool_calls">[],
  worked: (callId: string) => boolean,
): Map<string, FileVersion> {
  const groups = new Map<string, string[]>();
  for (const m of messages)
    for (const c of m.tool_calls) {
      if (c.name !== FILE_CREATE || !worked(c.id)) continue;
      const f = fileOf(c.arguments);
      if (f === null) continue;
      const key = f.name.toLowerCase();
      groups.set(key, [...(groups.get(key) ?? []), c.id]);
    }
  const out = new Map<string, FileVersion>();
  for (const ids of groups.values())
    if (ids.length > 1) ids.forEach((id, i) => i > 0 && out.set(id, { n: i + 1, of: ids.length }));
  return out;
}

export type FileState = "generating" | "ready" | "failed" | "missing";

export function FileCard({
  args,
  state,
  conversationId,
  messageId,
  callId,
  version,
}: {
  /** The `file_create` call's arguments, as stored (or as far as they have streamed). */
  args: unknown;
  state: "running" | "done" | "error";
  conversationId: Id;
  messageId: Id;
  callId: string;
  version?: FileVersion | undefined;
}) {
  const t = useT("chat");
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const [asking, setAsking] = useState<string[] | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const file = fileOf(args);
  const shown: FileState =
    state === "running" ? "generating" : state === "error" ? "failed" : file === null ? "missing" : "ready";
  const name = file?.name ?? t("file-card-name-default");

  const save = async (confirmed: boolean) => {
    if (download === null) throw new Error("configureFiles was not called");
    if (busy) return;
    setBusy(true);
    try {
      const r = await download(conversationId, messageId, callId, confirmed);
      if (r.status === "confirm") setAsking(r.services);
    } catch (e) {
      toast({ tone: "error", title: (e as { message?: string }).message ?? t("file-save-failed") });
    } finally {
      setBusy(false);
    }
  };

  return (
    <li className="file-card" data-testid="file-card" data-state={shown} aria-busy={shown === "generating"}>
      <span className={`file-card-icon${shown === "failed" ? " is-warn" : shown === "missing" ? " is-quiet" : ""}`}>
        {shown === "generating" ? (
          <LoaderCircle {...ICON} className="dn-spin" aria-hidden="true" />
        ) : shown === "failed" ? (
          <TriangleAlert {...ICON} aria-hidden="true" />
        ) : shown === "missing" ? (
          <FileX {...ICON} aria-hidden="true" />
        ) : (
          <Table2 {...ICON} aria-hidden="true" />
        )}
      </span>
      <span className="file-card-text">
        <span className="file-card-name" title={name}>
          <span className="file-card-stem">{name.replace(/(\.[^.]+)$/, "")}</span>
          <span className="file-card-ext">{name.match(/(\.[^.]+)$/)?.[1] ?? ""}</span>
          {version !== undefined && <span className="file-card-version">{t("file-card-version", { n: t.num(version.n) })}</span>}
        </span>
        {shown === "failed" && <span className="file-card-line">{t("file-card-failed")}</span>}
        {shown === "missing" && <span className="file-card-line">{t("file-card-missing")}</span>}
      </span>
      {(shown === "ready" || shown === "generating") && (
        <IconButton
          label={t("file-card-download", { name })}
          ref={button}
          disabled={shown === "generating"}
          aria-busy={busy || undefined}
          onClick={() => void save(false)}
          data-testid="file-card-download"
        >
          <Download {...ICON} aria-hidden="true" />
        </IconButton>
      )}
      <ConfirmDialog
        open={asking !== null}
        onOpenChange={(o) => !o && setAsking(null)}
        title={t("file-download-title", { name })}
        confirmLabel={t("file-download-confirm")}
        returnFocusTo={button}
        confirmVariant="primary"
        onConfirm={() => {
          setAsking(null);
          void save(true);
        }}
      >
        <p>{t("file-download-services", { services: t.list(asking ?? []) })}</p>
      </ConfirmDialog>
    </li>
  );
}

/** A group of file cards: a list named "Files". */
export function FileList({ children }: { children: React.ReactNode }) {
  const t = useT("chat");
  return (
    <ul className="file-list" aria-label={t("file-list-label")}>
      {children}
    </ul>
  );
}
