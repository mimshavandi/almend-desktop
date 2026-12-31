import { useEffect, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type CacheDeleted, type CacheRemovalPreview, type LocalModelRow, type LocalModelUse } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { Dialog } from "./Dialog";
import { Button, InlineMessage } from "./primitives";

/** What stops working without the search model (#1966); its remove dialogs all say it (#1995). */
export function SearchModelLoss() {
  return (
    <>
      <p>Without the search model:</p>
      <ul>
        <li>Project files are no longer searched, so answers in a project can't use them.</li>
        <li>Search in the sidebar finds only the words you type, not what a chat is about.</li>
        <li>Add-ons that embed text stop working until it is back.</li>
      </ul>
    </>
  );
}

/**
 * The bin on a model in the Hugging Face cache (#1965, ADR-0027). Two choices, the safe one
 * first: "Stop using in Almend" leaves the file where it is; "Delete the file too" deletes the
 * model's own files after a second, clearly worded confirmation. Both say what the model is
 * used for right now, and neither switches a task to another model on its own.
 */
export function CacheModelDialog({
  api,
  row,
  name,
  format,
  onClose,
  onStopped,
  onDeleted,
}: {
  api: Api;
  row: LocalModelRow;
  /** The name the row is shown under. */
  name: string;
  /** Sizes in the app's own wording (`5.0 GB`). */
  format: (bytes: number) => string;
  onClose: () => void;
  /** Stopped: `key` is what "Use again" takes. */
  onStopped: (key: string) => void;
  onDeleted: (done: CacheDeleted) => void;
}) {
  const [use, setUse] = useState<LocalModelUse | null>(null);
  const [useError, setUseError] = useState<string | null>(null);
  const [preview, setPreview] = useState<CacheRemovalPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"stop" | "delete" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => {
    let alive = true;
    api
      .localModelUse(row.id)
      .then((u) => alive && setUse(u))
      .catch((e: unknown) => alive && setUseError(errorMessage(e)));
    api
      .previewCacheRemoval(row.id)
      .then((p) => alive && setPreview(p))
      .catch((e: unknown) => alive && setPreviewError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api, row.id]);

  const inUse = use !== null && (use.loaded || use.tasks.length > 0);
  const tasks = use?.tasks.join(" and ") ?? "";

  const stop = async () => {
    setBusy("stop");
    setError(null);
    try {
      onStopped(await api.stopUsingLocalModel(row.id));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };
  // The confirmation shows a fresh plan: the app deletes exactly what it shows, once.
  const startDelete = async () => {
    setBusy("delete");
    setError(null);
    try {
      setPreview(await api.previewCacheRemoval(row.id));
      setConfirming(true);
    } catch (e) {
      setPreviewError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };
  const remove = async () => {
    setBusy("delete");
    setError(null);
    try {
      if (preview === null) throw new Error("Nothing to delete is shown.");
      onDeleted(await api.deleteCacheLocalModel(row.id, preview.token));
    } catch (e) {
      // Nothing, or only part, was deleted: the message says which.
      setError(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <>
      <Dialog
        open={!confirming}
        onOpenChange={(o) => {
          if (!o && busy === null) onClose();
        }}
        title={`${name} is in your Hugging Face cache`}
        description="Almend uses the file where it is."
        size="medium"
        testId="cache-model-dialog"
      >
        <div className="cache-dialog">
          {row.built_in === true && (
            <div className="dn-help">
              <SearchModelLoss />
            </div>
          )}
          {useError !== null && <InlineMessage tone="warning">Couldn't check where it is used. {useError}</InlineMessage>}
          {use === null && useError === null && <p className="dn-help">Checking where it is used…</p>}
          {inUse && (
            <InlineMessage tone="info">
              {use.loaded && "It is loaded now and will be unloaded. "}
              {use.tasks.length > 0 &&
                `${tasks} ${use.tasks.length === 1 ? "uses" : "use"} it, and will ask you to choose a model. Nothing switches to another model on its own.`}
            </InlineMessage>
          )}
          <section aria-labelledby="cache-stop-h">
            <h3 id="cache-stop-h">Stop using in Almend</h3>
            <p className="dn-help">
              The file stays in your cache, and other programs keep it. Almend stops listing it and offering it for chat,
              and this includes newer versions of the same file. You can use it again from "Stopped using".
            </p>
            <Button variant="primary" loading={busy === "stop"} disabled={busy !== null} onClick={() => void stop()}>
              Stop using in Almend
            </Button>
          </section>
          <section aria-labelledby="cache-delete-h">
            <h3 id="cache-delete-h">Delete the file too</h3>
            <p className="dn-help">
              Deletes this model's files from the cache{preview !== null ? ` (${format(preview.freed)})` : ""}. This can't be undone.
            </p>
            {previewError !== null && (
              <InlineMessage tone="warning">It can't be deleted from here. {previewError}</InlineMessage>
            )}
            <Button
              variant="danger"
              disabled={busy !== null || preview === null}
              onClick={() => void startDelete()}
            >
              Delete the file too…
            </Button>
          </section>
          {error !== null && !confirming && <InlineMessage tone="error">{error}</InlineMessage>}
          <div className="dn-dialog-actions">
            <Button variant="secondary" disabled={busy !== null} onClick={onClose}>
              Cancel
            </Button>
          </div>
        </div>
      </Dialog>
      <ConfirmDialog
        open={confirming}
        onOpenChange={(o) => {
          if (!o && busy === null) setConfirming(false);
        }}
        title={`Delete ${name} from the cache?`}
        confirmLabel="Delete from the cache"
        busy={busy === "delete"}
        ready={preview !== null}
        error={error}
        onConfirm={() => void remove()}
      >
        <p>
          This deletes the model's files{preview !== null ? `, ${format(preview.freed)},` : ""} from your Hugging Face cache:
        </p>
        {preview !== null && (
          <p>
            <code>{preview.folder}</code>
            <br />
            {preview.files.join(", ")}
          </p>
        )}
        {row.built_in === true && <SearchModelLoss />}
        <p>Other programs that use this cache lose the model too. You can download it again later.</p>
        {preview !== null && preview.shared_kept > 0 && (
          <p>
            {preview.shared_kept === 1 ? "One file is" : `${preview.shared_kept} files are`} kept because another model in the cache uses{" "}
            {preview.shared_kept === 1 ? "it" : "them"}.
          </p>
        )}
        {inUse && <p>It is used now: {use.loaded ? "it is unloaded first" : ""}{use.loaded && use.tasks.length > 0 ? "; " : ""}{use.tasks.length > 0 ? `${tasks} will ask you to choose a model` : ""}.</p>}
      </ConfirmDialog>
    </>
  );
}
