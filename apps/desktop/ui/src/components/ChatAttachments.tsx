import { ArrowUp, FileSpreadsheet, FileText, Image as ImageIcon, TriangleAlert, X } from "lucide-react";
import { useEffect, useMemo, useRef, type FocusEvent, type KeyboardEvent } from "react";
import type { ChatFile } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { FileTip } from "./FileTip";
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

/** What Almend keeps, and with a provider's model what the provider gets (DS ChatAttachments). */
export function attachHelp(provider: string | null, files: ChatFile[], t: T): string {
  const withProvider = provider !== null && files.length > 0;
  return t("attach-help", {
    withProvider: withProvider ? "yes" : "no",
    providerHelp: withProvider ? providerHelp(provider, files, t) : "",
  });
}

/** The most "name: reason" lines a notice lists before "and N more". */
const MAX_LINES = 5;

/** The notice for one attach that turned files away: one sentence, or a lead-in and a line per file (#2053). */
/** The reason a file wasn't attached: the window's own words for a refusal it knows (#2079), else the engine's
 * until its messages are localised (#2075). */
function reasonOf(s: { reason: string; code?: string }, t: T): string {
  return s.code === "picture_too_large" ? t("attach-reason-picture-too-large") : s.reason;
}

export function notAttached(
  skipped: { name: string; reason: string; code?: string }[],
  total: number,
  t: T,
): { title: string; lines?: string[] } {
  const [only] = skipped;
  if (skipped.length === 1 && total === 1 && only !== undefined) {
    return { title: t("attach-skipped-one", { name: only.name, reason: reasonOf(only, t) }) };
  }
  const shown = skipped.slice(0, MAX_LINES).map((s) => t("attach-file-line", { name: s.name, text: reasonOf(s, t) }));
  const more = skipped.length - shown.length;
  return {
    title:
      skipped.length === total
        ? t("attach-skipped-all", { count: skipped.length, shown: t.num(skipped.length) })
        : t("attach-skipped-some", { count: skipped.length, shown: t.num(skipped.length), total: t.num(total) }),
    lines: more > 0 ? [...shown, t("attach-skipped-more", { count: more, shown: t.num(more) })] : shown,
  };
}

/** The text of the notices an attach shows, for the hook that attaches. */
export function useAttachNotices() {
  const t = useT("chat");
  return useMemo(
    () => ({
      notAttached: (skipped: { name: string; reason: string; code?: string }[], total: number) =>
        notAttached(skipped, total, t),
      help: (provider: string | null, files: ChatFile[]) => attachHelp(provider, files, t),
    }),
    [t],
  );
}

/** How far the row's fade reaches (`dn-space-8`): a chip is scrolled this far clear of the edge. */
const FADE_PX = 32;

/** The row's scroll position that shows a chip at `start`…`start + width` whole, moving as little as it can. */
export function scrollToShow(scroll: number, view: number, start: number, width: number, pad: number): number {
  if (start - pad < scroll) return Math.max(0, start - pad);
  if (start + width + pad > scroll + view) return start + width + pad - view;
  return scroll;
}

/** Which ends of the row have chips scrolled out of sight, for the edge fades. */
function markEdges(row: HTMLElement) {
  row.classList.toggle("is-clipped-start", row.scrollLeft > 1);
  row.classList.toggle("is-clipped-end", row.scrollLeft + row.clientWidth < row.scrollWidth - 1);
}

/**
 * "Files in this chat": every chip in one row that scrolls sideways (design: ChatFileDrop, #2053). The label is
 * for screen readers; the copy (and provider) text is behind the ⓘ at the end of the row.
 */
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
  const row = useRef<HTMLUListElement>(null);
  const empty = files.length === 0 && copying.length === 0;

  // The fades follow the scroll position and the row's size; a mouse wheel scrolls the row sideways.
  useEffect(() => {
    const el = row.current;
    if (el === null) return;
    const edges = () => markEdges(el);
    const wheel = (e: WheelEvent) => {
      if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
      const max = el.scrollWidth - el.clientWidth;
      // At an end (or with nothing to scroll) the wheel goes on to the page as usual.
      if ((e.deltaY < 0 && el.scrollLeft <= 0) || (e.deltaY > 0 && el.scrollLeft >= max - 1)) return;
      e.preventDefault();
      el.scrollLeft = Math.min(max, Math.max(0, el.scrollLeft + e.deltaY));
    };
    edges();
    el.addEventListener("scroll", edges, { passive: true });
    el.addEventListener("wheel", wheel, { passive: false });
    const seen = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(edges);
    seen?.observe(el);
    return () => {
      el.removeEventListener("scroll", edges);
      el.removeEventListener("wheel", wheel);
      seen?.disconnect();
    };
  }, [empty, files.length, copying.length]);

  if (empty) return null;

  // ←/→ move between the chips' buttons, Home and End to the first and last.
  const onKeyDown = (e: KeyboardEvent<HTMLUListElement>) => {
    const buttons = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>(".chat-file button"));
    const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (i < 0) return;
    const last = buttons.length - 1;
    const j =
      e.key === "ArrowRight" ? Math.min(i + 1, last) : e.key === "ArrowLeft" ? Math.max(i - 1, 0) : e.key === "Home" ? 0 : e.key === "End" ? last : -1;
    if (j < 0) return;
    e.preventDefault();
    buttons[j]?.focus();
  };
  // A focused chip is scrolled fully into view, past the fade. Only the row scrolls, never the page around it.
  const onFocus = (e: FocusEvent<HTMLUListElement>) => {
    const list = e.currentTarget;
    const chip = (e.target as HTMLElement).closest<HTMLElement>(".chat-file");
    if (chip === null) return;
    const left = scrollToShow(list.scrollLeft, list.clientWidth, chip.offsetLeft, chip.offsetWidth, FADE_PX);
    if (left === list.scrollLeft) return;
    const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? true;
    list.scrollTo({ left, behavior: reduce ? "auto" : "smooth" });
  };

  return (
    <div className="chat-files" data-testid="chat-files">
      <span className="sr-only" id="chat-files-h">
        {t("attach-heading")}
      </span>
      <ul ref={row} className="chat-files-list" aria-labelledby="chat-files-h" onKeyDown={onKeyDown} onFocus={onFocus}>
        {files.map((f, i) => (
          <li key={f.id} className="chat-file">
            {f.missing ? (
              <TriangleAlert {...ICON} className="chat-file-missing" role="img" aria-label={t("attach-missing")} />
            ) : isPicture(f) ? (
              // A picture goes with the next message (#2053): its thumbnail, marked on the corner.
              <span className="chat-file-thumb" aria-hidden="true">
                {f.thumbnail !== null ? <img src={f.thumbnail} alt="" /> : <ImageIcon {...ICON} />}
                <ArrowUp className="chat-file-next" size={12} strokeWidth={2.5} />
              </span>
            ) : isDocument(f.name) ? (
              <FileText {...ICON} aria-hidden="true" />
            ) : (
              <FileSpreadsheet {...ICON} aria-hidden="true" />
            )}
            {isPicture(f) && !f.missing ? (
              <>
                <span className="chat-file-name" title={t("attach-next-message", { name: f.name })} aria-hidden="true">
                  {middleCut(f.name)}
                </span>
                <span className="sr-only">{t("attach-next-message", { name: f.name })}</span>
              </>
            ) : (
              <span className="chat-file-name" title={f.missing ? t("attach-missing") : f.name}>
                {middleCut(f.name)}
              </span>
            )}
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
      <FileTip
        id="chat-files-help"
        kind="button"
        label={t("attach-about")}
        details={{ title: t("attach-about"), lines: [], compare: attachHelp(provider, files, t) }}
      />
    </div>
  );
}

/** A picture the chat keeps for the next message (#2053), by the type of its stored copy. */
export function isPicture(f: ChatFile): boolean {
  return f.media_type.startsWith("image/");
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
