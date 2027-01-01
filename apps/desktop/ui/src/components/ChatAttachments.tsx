import { FileSpreadsheet, FileText, TriangleAlert, X } from "lucide-react";
import type { ChatFile } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { ICON, IconButton, InlineMessage, Skeleton } from "./primitives";

/**
 * Data files and documents (PDF, Word) attached to a chat (#370; design: ChatAttachments).
 * The files belong to the chat, not to one message: sending doesn't clear them.
 */

/** A PDF or Word file: its text is searched for each question, where a table is computed from. */
export const isDocument = (name: string): boolean => /\.(pdf|docx)$/i.test(name);

/** "676 B", "2.4 KB", "2.4 MB". */
export function fileSize(bytes: number, t: T): string {
  const one = { decimals: 1 };
  if (bytes < 1000) return t("attach-size-b", { n: t.num(bytes) });
  if (bytes < 1e6) return t("attach-size-kb", { n: t.num(bytes / 1e3, one) });
  if (bytes < 1e9) return t("attach-size-mb", { n: t.num(bytes / 1e6, one) });
  return t("attach-size-gb", { n: t.num(bytes / 1e9, one) });
}

/** Cuts a long name in the middle, so the extension stays visible. */
export function middleCut(name: string, max = 28): string {
  if (name.length <= max) return name;
  const keep = max - 1;
  const tail = Math.ceil(keep / 2);
  return `${name.slice(0, keep - tail)}…${name.slice(name.length - tail)}`;
}

/** What a provider gets from the chat's files (approved wording, DS ChatAttachments). */
export function providerHelp(provider: string, files: ChatFile[], t: T): string {
  const data = files.some((f) => !isDocument(f.name));
  const documents = files.some((f) => isDocument(f.name));
  if (!data && !documents) return "";
  return t("attach-provider-help", { provider, kinds: data && documents ? "both" : data ? "data" : "documents" });
}

/** "Files in this chat": the chips, with the copy (and provider) help under the label. */
export function FileChips({
  files,
  copying,
  provider,
  onRemove,
  removeRef,
}: {
  files: ChatFile[];
  /** Names still being copied: a chip each, with a Skeleton in place of the size. */
  copying: string[];
  /** The chat model's provider, or `null` when it runs on this device. */
  provider: string | null;
  onRemove: (f: ChatFile, index: number) => void;
  /** Lets the composer move focus to a chip's remove button after a removal. */
  removeRef: (index: number, el: HTMLButtonElement | null) => void;
}) {
  const t = useT("chat");
  if (files.length === 0 && copying.length === 0) return null;
  const withProvider = provider !== null && files.length > 0;
  return (
    <div className="chat-files" data-testid="chat-files">
      <p className="chat-files-label" id="chat-files-h">
        {t("attach-heading")}
      </p>
      <p className="chat-files-help" id="chat-files-help">
        {t("attach-help", {
          withProvider: withProvider ? "yes" : "no",
          providerHelp: withProvider ? providerHelp(provider, files, t) : "",
        })}
      </p>
      <ul className="chat-files-list" aria-labelledby="chat-files-h" aria-describedby="chat-files-help">
        {files.map((f, i) => (
          <li key={f.id} className="chat-file">
            {f.missing ? (
              <TriangleAlert {...ICON} className="chat-file-missing" role="img" aria-label={t("attach-missing")} />
            ) : isDocument(f.name) ? (
              <FileText {...ICON} aria-hidden="true" />
            ) : (
              <FileSpreadsheet {...ICON} aria-hidden="true" />
            )}
            <span className="chat-file-name" title={f.missing ? t("attach-missing") : f.name}>
              {middleCut(f.name)}
            </span>
            <span className="chat-file-size">{fileSize(f.size, t)}</span>
            <IconButton
              ref={(el) => removeRef(i, el)}
              size="sm"
              label={t("attach-remove", { name: f.name })}
              onClick={() => onRemove(f, i)}
            >
              <X {...ICON} aria-hidden="true" />
            </IconButton>
          </li>
        ))}
        {copying.map((name) => (
          <li key={`copying:${name}`} className="chat-file" aria-busy="true">
            <FileSpreadsheet {...ICON} aria-hidden="true" />
            <span className="chat-file-name" title={name}>
              {middleCut(name)}
            </span>
            <Skeleton width="var(--dn-space-8)" />
          </li>
        ))}
      </ul>
    </div>
  );
}

/** What was left out of an attached document's text, in the engine's words. */
export function AttachNotes({
  notes,
  onDismiss,
}: {
  notes: { name: string; note: string }[];
  onDismiss: () => void;
}) {
  const t = useT("chat");
  if (notes.length === 0) return null;
  const dismiss = (
    <IconButton size="sm" label={t("attach-dismiss")} onClick={onDismiss}>
      <X {...ICON} aria-hidden="true" />
    </IconButton>
  );
  return (
    <div className="chat-files-notice" data-testid="attach-notes">
      <InlineMessage tone="info" action={dismiss}>
        <ul className="chat-files-skipped">
          {notes.map((n) => (
            <li key={`${n.name}:${n.note}`}>
              {t("attach-file-line", { name: n.name, text: n.note })}
            </li>
          ))}
        </ul>
      </InlineMessage>
    </div>
  );
}

/** Why files weren't attached, in the engine's words: one sentence, or a list for several. */
export function NotAttached({
  skipped,
  onDismiss,
}: {
  skipped: { name: string; reason: string }[];
  onDismiss: () => void;
}) {
  const t = useT("chat");
  if (skipped.length === 0) return null;
  const dismiss = (
    <IconButton size="sm" label={t("attach-dismiss")} onClick={onDismiss}>
      <X {...ICON} aria-hidden="true" />
    </IconButton>
  );
  const [only] = skipped;
  return (
    <div className="chat-files-notice" data-testid="not-attached">
      <InlineMessage tone="warning" action={dismiss}>
        {skipped.length === 1 && only !== undefined ? (
          t("attach-skipped-one", { name: only.name, reason: only.reason })
        ) : (
          <>
            {t("attach-skipped-many")}
            <ul className="chat-files-skipped">
              {skipped.map((s) => (
                <li key={s.name}>
                  {t("attach-file-line", { name: s.name, text: s.reason })}
                </li>
              ))}
            </ul>
          </>
        )}
      </InlineMessage>
    </div>
  );
}
